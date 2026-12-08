"""Apply an engine ``Solution`` to the live KiCad board, safely.

Guarantees (each covered by tests in ``tests_kicad``):

* Nothing is applied unless the solution is ``complete`` or ``incomplete`` (never ``invalid`` or
  ``not_implemented``) and passes independent checks here (defence in depth beside the engine's own).
* The board must be unchanged since extraction; otherwise the apply is refused.
* The caller must confirm a summary of what will change. Show :data:`DISCLAIMER` with it.
* A backup of the in-memory board is written before the first change.
* All changes go into ONE KiCad commit, so a single Ctrl+Z reverts everything.
* After the commit the result is verified item by item; locked items must be bit-identical.
  Any mismatch, or (optionally) a DRC regression, rolls the commit back and raises.
"""

from __future__ import annotations

import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Tuple

from kipy.board_types import Track, Via
from kipy.geometry import Angle, Vector2

from pcb_optimizer import model as m

from .backup import write_backup
from .drc import DrcReport, run_drc
from .extract import Extraction
from .snapshot import BoardSnapshot

DISCLAIMER = (
    "KiCad Smart Router will CHANGE this board: every UNLOCKED footprint may be moved or rotated, "
    "and every UNLOCKED track and via may be removed and re-routed, including hand-routed copper. "
    "Items that are locked in KiCad are never touched. The whole change is one undo step "
    "(Ctrl+Z), and a backup of the current board is written first. Lock anything you want to keep "
    "BEFORE running."
)


class ApplyRefused(RuntimeError):
    """The apply was refused before anything changed."""


class ApplyVerificationError(RuntimeError):
    """The board did not end up as planned. The commit was rolled back if possible."""


class ApplyDrcRegression(ApplyVerificationError):
    """KiCad's DRC found new problems after the change; the commit was rolled back."""

    def __init__(self, message: str, regressions: Dict[str, int]):
        super().__init__(message)
        self.regressions = regressions


@dataclass
class ApplySummary:
    footprints_changed: int
    footprints_locked: int
    tracks_removed: int
    vias_removed: int
    tracks_added: int
    vias_added: int
    copper_locked: int
    #: Copper pours whose fill no longer matches the moved footprints.
    stale_zones: int = 0

    @property
    def is_noop(self) -> bool:
        return not any((self.footprints_changed, self.tracks_removed, self.vias_removed,
                        self.tracks_added, self.vias_added))

    def text(self) -> str:
        return (
            f"will move/rotate {self.footprints_changed} footprint(s); "
            f"remove {self.tracks_removed} track(s) and {self.vias_removed} via(s); "
            f"add {self.tracks_added} track(s) and {self.vias_added} via(s). "
            f"Untouched because locked: {self.footprints_locked} footprint(s), "
            f"{self.copper_locked} track/via item(s)."
        ) + (f" Refill zones (B) afterwards: {self.stale_zones} copper zone(s) will be stale."
             if self.stale_zones else "")


@dataclass
class ApplyResult:
    summary: ApplySummary
    backup_path: Optional[Path]
    drc_before: Optional[DrcReport] = None
    drc_after: Optional[DrcReport] = None


def _changed_placements(ex: Extraction, sol: m.Solution) -> List[Tuple[m.Footprint, m.Placement]]:
    by_id = {f.id: f for f in ex.design.footprints}
    out = []
    for p in sol.placements:
        f = by_id.get(p.footprint)
        if f is None:
            raise ApplyRefused(f"solution places unknown footprint '{p.footprint}'")
        if (p.position.x, p.position.y) != (f.position.x, f.position.y) or \
                p.rotation_mdeg % 360_000 != f.rotation_mdeg % 360_000 or p.side != f.side:
            out.append((f, p))
    return out


def summarize(ex: Extraction, sol: m.Solution) -> ApplySummary:
    d = ex.design
    removed = set(sol.removed_copper)
    tracks_removed = sum(1 for t in d.existing_copper.tracks if t.id in removed)
    vias_removed = sum(1 for v in d.existing_copper.vias if v.id in removed)
    changed = len(_changed_placements(ex, sol))
    return ApplySummary(
        footprints_changed=changed,
        stale_zones=ex.report.unsupported.get("zone", 0) if changed else 0,
        footprints_locked=sum(1 for f in d.footprints if f.locked),
        tracks_removed=tracks_removed,
        vias_removed=vias_removed,
        tracks_added=sum(len(r["tracks"]) for r in sol.routes),
        vias_added=sum(len(r["vias"]) for r in sol.routes),
        copper_locked=sum(1 for t in d.existing_copper.tracks if t.locked)
        + sum(1 for v in d.existing_copper.vias if v.locked),
    )


def _check_solution(ex: Extraction, sol: m.Solution) -> None:
    """Refuse anything unsafe. Mirrors (does not replace) the engine-side verifier."""
    d = ex.design
    if sol.status not in ("complete", "incomplete"):
        raise ApplyRefused(f"solution status is '{sol.status}'; only complete/incomplete results "
                           "can be applied")
    layers = {lyr.id for lyr in d.board.layers}
    nets = {n.id for n in d.nets}
    single = d.board.mode.kind == "single_sided"
    copper_layer = d.board.mode.copper_layer
    for f, p in _changed_placements(ex, sol):
        if f.locked:
            raise ApplyRefused(f"solution moves locked footprint {f.reference}")
        if p.side != f.side:
            raise ApplyRefused(f"{f.reference}: changing side is not supported yet")
    locked_copper = {t.id for t in d.existing_copper.tracks if t.locked} | \
                    {v.id for v in d.existing_copper.vias if v.locked}
    known_copper = set(ex.copper)
    for cid in sol.removed_copper:
        if cid in locked_copper:
            raise ApplyRefused(f"solution removes locked copper item {cid}")
        if cid not in known_copper:
            raise ApplyRefused(f"solution removes unknown copper item {cid}")
    for r in sol.routes:
        if r["net"] not in nets:
            raise ApplyRefused(f"route for unknown net '{r['net']}'")
        if single and r["vias"]:
            raise ApplyRefused("single-sided board: solution contains vias")
        for t in r["tracks"]:
            if t["layer"] not in layers:
                raise ApplyRefused(f"track on unknown layer {t['layer']}")
            if single and t["layer"] != copper_layer:
                raise ApplyRefused("single-sided board: track on a non-copper layer")
        if r["vias"] and not d.constraints.allow_vias:
            raise ApplyRefused("solution contains vias but vias are not allowed")


def _diff(before: Dict[str, tuple], after: Dict[str, tuple]) -> Tuple[set, set, set]:
    added = set(after) - set(before)
    removed = set(before) - set(after)
    changed = {k for k in set(before) & set(after) if before[k] != after[k]}
    return added, removed, changed


def apply_solution(
    kicad,
    board,
    extraction: Extraction,
    solution: m.Solution,
    *,
    confirm: Callable[[ApplySummary], bool],
    backup_dir: Optional[Path] = None,
    message: str = "KiCad Smart Router",
    check_drc: bool = False,
    kicad_cli: Optional[str] = None,
) -> ApplyResult:
    """Apply ``solution`` (computed from ``extraction``) to ``board``. See the module docstring.

    ``confirm`` is mandatory by design: show :data:`DISCLAIMER` and the summary to the user and
    return True to proceed."""
    _check_solution(extraction, solution)
    before = BoardSnapshot.take(board)
    if before.digest() != extraction.snapshot.digest():
        raise ApplyRefused("the board changed since it was read; extract it again and re-run")

    summary = summarize(extraction, solution)
    if not confirm(summary):
        raise ApplyRefused("not confirmed by the user")

    backup = write_backup(board, backup_dir)
    # DRC runs on a copy with zones refilled; stale fills would read as shorts.
    drc_before = run_drc(board, kicad_cli, refill_zones=True) if check_drc else None

    changed = _changed_placements(extraction, solution)
    nets = {n.name: n for n in board.get_nets()}
    to_remove = [extraction.copper[i] for i in solution.removed_copper]
    new_items: List[Any] = []
    planned_tracks: List[tuple] = []
    planned_vias: List[tuple] = []
    for r in solution.routes:
        for t in r["tracks"]:
            tr = Track()
            tr.start = Vector2.from_xy(t["start"]["x"], t["start"]["y"])
            tr.end = Vector2.from_xy(t["end"]["x"], t["end"]["y"])
            tr.layer = t["layer"]
            tr.net = nets[r["net"]]
            tr.width = t["width"]
            new_items.append(tr)
            planned_tracks.append((r["net"], t["layer"], (t["start"]["x"], t["start"]["y"]),
                                   (t["end"]["x"], t["end"]["y"]), t["width"], False))
        for v in r["vias"]:
            via = Via()
            via.position = Vector2.from_xy(v["position"]["x"], v["position"]["y"])
            via.net = nets[r["net"]]
            via.diameter = v["diameter"]
            via.drill_diameter = v["drill"]
            new_items.append(via)
            planned_vias.append((r["net"], (v["position"]["x"], v["position"]["y"]),
                                 v["diameter"], v["drill"], False))

    commit = board.begin_commit()
    try:
        moved = []
        for f, p in changed:
            item = extraction.footprints[f.id]
            item.position = Vector2.from_xy(p.position.x, p.position.y)
            item.orientation = Angle.from_degrees(p.rotation_mdeg / 1000.0)
            moved.append(item)
        if moved:
            board.update_items(moved)
        if to_remove:
            board.remove_items(to_remove)
        if new_items:
            board.create_items(new_items)
        board.push_commit(commit, message)
    except Exception:
        board.drop_commit(commit)
        raise

    def rollback(reason: str) -> None:
        kicad.run_action("common.Interactive.undo")
        time.sleep(0.5)
        if BoardSnapshot.take(board).digest() != before.digest():
            raise ApplyVerificationError(
                f"{reason}; rolling back did not restore the original board. "
                f"Use Edit > Undo in KiCad, or open the backup: {backup}")
        raise ApplyVerificationError(f"{reason}; the change was rolled back")

    after = BoardSnapshot.take(board)
    problems = _verify(before, after, changed, solution, planned_tracks, planned_vias)
    if problems:
        rollback("; ".join(problems))

    drc_after = None
    if check_drc:
        drc_after = run_drc(board, kicad_cli, refill_zones=True)
        worse = drc_after.regressions_vs(drc_before, errors_only=bool(changed),
                                         unrouted_expected=solution.status == "incomplete")
        if worse:
            try:
                rollback(f"DRC regressed after applying ({worse})")
            except ApplyVerificationError as e:
                raise ApplyDrcRegression(str(e), worse) from None
    return ApplyResult(summary, backup, drc_before, drc_after)


def _verify(before: BoardSnapshot, after: BoardSnapshot, changed, sol: m.Solution,
            planned_tracks: List[tuple], planned_vias: List[tuple]) -> List[str]:
    problems: List[str] = []
    if before.locked_digest() != _locked_after(before, after):
        problems.append("a locked item changed")
    if set(before.footprints) != set(after.footprints):
        problems.append("footprint set changed")
    moved_ids = {f.id for f, _ in changed}
    for fid, old in before.footprints.items():
        new = after.footprints.get(fid)
        if new is None:
            continue
        if fid in moved_ids:
            p = next(p for f, p in changed if f.id == fid)
            if new[0] != (p.position.x, p.position.y) or \
                    abs(new[1] - p.rotation_mdeg % 360_000) > 1:
                problems.append(f"footprint {fid} not at the requested pose")
        elif new != old:
            problems.append(f"footprint {fid} changed unexpectedly")
    for kind, planned in (("tracks", planned_tracks), ("vias", planned_vias)):
        b, a = getattr(before, kind), getattr(after, kind)
        added, removed, changed_ids = _diff(b, a)
        want_removed = {i for i in sol.removed_copper if i in b}
        if removed != want_removed:
            problems.append(f"{kind}: removed set differs from the plan")
        if changed_ids:
            problems.append(f"{kind}: {len(changed_ids)} existing item(s) changed unexpectedly")
        if sorted(a[i] for i in added) != sorted(planned):
            problems.append(f"{kind}: created items differ from the plan")
    if before.zones != after.zones:
        problems.append("zones changed unexpectedly")
    return problems


def _locked_after(before: BoardSnapshot, after: BoardSnapshot) -> str:
    """Locked-item digest of ``after`` restricted to items that were locked before and still exist
    (a locked item that vanished is itself a problem: it changes this digest)."""
    h = BoardSnapshot(
        footprints={k: v for k, v in after.footprints.items() if k in before.footprints},
        tracks={k: v for k, v in after.tracks.items() if k in before.tracks},
        vias={k: v for k, v in after.vias.items() if k in before.vias},
        zones={k: v for k, v in after.zones.items() if k in before.zones},
    )
    return h.locked_digest()
