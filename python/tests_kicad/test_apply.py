"""Apply-side guarantees against a real KiCad: no-op round trip, one-undo, locks, refusals,
backup, and DRC rollback."""

import time
from pathlib import Path

import pytest

import pcb_optimizer as po
from kicad_adapter.apply import (
    DISCLAIMER,
    ApplyDrcRegression,
    ApplyRefused,
    ApplyVerificationError,
    apply_solution,
)
from kicad_adapter.extract import extract_design
from kicad_adapter.snapshot import BoardSnapshot

pytestmark = pytest.mark.kicad


def yes(_summary):
    return True


def base_solution(ex, status="incomplete", *, moves=None, removed=(), routes=()):
    moves = moves or {}
    placements = []
    for f in ex.design.footprints:
        pos, rot = moves.get(f.id, (f.position, f.rotation_mdeg))
        placements.append(po.Placement(f.id, pos, rot, f.side))
    return po.Solution(status, placements, list(routes), [], [], "test", 0,
                       removed_copper=list(removed))


def route(net, layer, x0, y0, x1, y1, width=250_000, via_at=None):
    r = {"net": net, "vias": [],
         "tracks": [{"net": net, "layer": layer, "start": {"x": x0, "y": y0},
                     "end": {"x": x1, "y": y1}, "width": width}]}
    if via_at:
        r["vias"].append({"position": {"x": via_at[0], "y": via_at[1]},
                          "diameter": 600_000, "drill": 300_000})
    return r


def test_noop_roundtrip_changes_nothing_and_writes_a_backup(session, tmp_path):
    ex = extract_design(session.board)
    before = BoardSnapshot.take(session.board).digest()
    seen = []
    res = apply_solution(session.kicad, session.board, ex, base_solution(ex),
                         confirm=lambda s: seen.append(s) or True, backup_dir=tmp_path)
    assert res.summary.is_noop and seen and seen[0].is_noop
    assert BoardSnapshot.take(session.board).digest() == before
    assert res.backup_path.read_text().lstrip().startswith("(kicad_pcb")


def test_not_implemented_result_is_refused(session, tmp_path):
    ex = extract_design(session.board)
    sol = base_solution(ex, status="not_implemented")
    with pytest.raises(ApplyRefused, match="not_implemented"):
        apply_solution(session.kicad, session.board, ex, sol, confirm=yes, backup_dir=tmp_path)


def test_controlled_change_is_one_undo_and_never_touches_locked_items(session, tmp_path):
    from kipy.geometry import Vector2

    b = session.board
    # lock one footprint and one track in KiCad, then read the board
    fps = [f for f in b.get_footprints() if not f.locked]
    fps[0].locked = True
    b.update_items(fps[0])
    tracks = b.get_tracks()
    tracks[0].locked = True
    b.update_items(tracks[0])
    time.sleep(0.3)
    ex = extract_design(b)
    original = BoardSnapshot.take(b)
    locked_before = original.locked_digest()

    free = [f for f in ex.design.footprints if not f.locked]
    mover, rotator = free[0], free[1]
    unlocked_tracks = [t for t in ex.design.existing_copper.tracks if not t.locked]
    unlocked_via = next(v for v in ex.design.existing_copper.vias if not v.locked)
    removed = [unlocked_tracks[0].id, unlocked_tracks[1].id, unlocked_via.id]
    net = unlocked_tracks[0].net
    sol = base_solution(
        ex,
        moves={mover.id: (po.Point(mover.position.x + 1_000_000, mover.position.y),
                          mover.rotation_mdeg),
               rotator.id: (rotator.position, (rotator.rotation_mdeg + 90_000) % 360_000)},
        removed=removed,
        routes=[route(net, 3, 100_000_000, 100_000_000, 110_000_000, 100_000_000,
                      via_at=(110_000_000, 100_000_000))],
    )
    res = apply_solution(session.kicad, b, ex, sol, confirm=yes, backup_dir=tmp_path)
    s = res.summary
    assert (s.footprints_changed, s.tracks_removed, s.vias_removed,
            s.tracks_added, s.vias_added) == (2, 2, 1, 1, 1)
    assert s.footprints_locked == 1 and s.copper_locked == 1

    after = BoardSnapshot.take(b)
    assert after.locked_digest() == locked_before          # locked items bit-identical
    assert len(after.tracks) == len(original.tracks) - 2 + 1
    assert len(after.vias) == len(original.vias) - 1 + 1

    session.kicad.run_action("common.Interactive.undo")    # ONE undo reverts everything
    time.sleep(0.5)
    assert BoardSnapshot.take(b).digest() == original.digest()
    assert Vector2  # (import used for clarity of the units above)


def test_stale_extraction_is_refused(session, tmp_path):
    from kipy.geometry import Vector2

    ex = extract_design(session.board)
    fp = next(f for f in session.board.get_footprints() if not f.locked)
    fp.position = Vector2.from_xy(fp.position.x + 2_000_000, fp.position.y)
    session.board.update_items(fp)
    with pytest.raises(ApplyRefused, match="changed since"):
        apply_solution(session.kicad, session.board, ex, base_solution(ex), confirm=yes,
                       backup_dir=tmp_path)


def test_locked_items_cannot_be_moved_or_removed(session, tmp_path):
    b = session.board
    fp = next(f for f in b.get_footprints() if not f.locked)
    fp.locked = True
    b.update_items(fp)
    t = b.get_tracks()[0]
    t.locked = True
    b.update_items(t)
    time.sleep(0.3)
    ex = extract_design(b)
    locked_fp = next(f for f in ex.design.footprints if f.locked)
    locked_track = next(t for t in ex.design.existing_copper.tracks if t.locked)
    moved = base_solution(ex, moves={locked_fp.id: (po.Point(locked_fp.position.x + 1, locked_fp.position.y),
                                                    locked_fp.rotation_mdeg)})
    with pytest.raises(ApplyRefused, match="locked footprint"):
        apply_solution(session.kicad, b, ex, moved, confirm=yes, backup_dir=tmp_path)
    with pytest.raises(ApplyRefused, match="locked copper"):
        apply_solution(session.kicad, b, ex, base_solution(ex, removed=[locked_track.id]),
                       confirm=yes, backup_dir=tmp_path)


def test_declining_changes_nothing_and_writes_no_backup(session, tmp_path):
    ex = extract_design(session.board)
    before = BoardSnapshot.take(session.board).digest()
    with pytest.raises(ApplyRefused, match="not confirmed"):
        apply_solution(session.kicad, session.board, ex, base_solution(ex),
                       confirm=lambda s: False, backup_dir=tmp_path / "bk")
    assert not (tmp_path / "bk").exists()
    assert BoardSnapshot.take(session.board).digest() == before


def test_backup_is_a_loadable_board(session, tmp_path):
    ex = extract_design(session.board)
    res = apply_solution(session.kicad, session.board, ex, base_solution(ex), confirm=yes,
                         backup_dir=tmp_path)
    import shutil
    import subprocess
    out = tmp_path / "bk.json"
    shutil.copy(res.backup_path, tmp_path / "copy.kicad_pcb")
    subprocess.run(["kicad-cli", "pcb", "drc", "--format", "json", "-o", str(out),
                    str(tmp_path / "copy.kicad_pcb")], check=False, capture_output=True)
    assert out.exists(), "kicad-cli could not load the backup"


def test_track_touching_a_foreign_pad_is_caught_not_silently_renetted(session, tmp_path):
    """KiCad re-assigns a new track's net to whatever pad it starts on, which would hide a short
    from DRC. Our post-apply verification must notice and roll back."""
    ex = extract_design(session.board)
    before = BoardSnapshot.take(session.board).digest()
    pad = next(p for f in session.board.get_footprints() for p in f.definition.pads
               if p.net and p.net.name)
    other = next(n.name for n in session.board.get_nets() if n.name and n.name != pad.net.name)
    px, py = int(pad.position.x), int(pad.position.y)
    sol = base_solution(ex, routes=[route(other, 3, px, py, px + 3_000_000, py)])
    with pytest.raises(ApplyVerificationError, match="differ from the plan"):
        apply_solution(session.kicad, session.board, ex, sol, confirm=yes, backup_dir=tmp_path)
    assert BoardSnapshot.take(session.board).digest() == before


def test_drc_regression_rolls_back_automatically(session, tmp_path):
    """A clearance violation that touches no copper: only DRC can see it."""
    ex = extract_design(session.board)
    before = BoardSnapshot.take(session.board).digest()
    victim = next(t for t in ex.design.existing_copper.tracks
                  if t.layer == 3 and t.start.y == t.end.y
                  and abs(t.end.x - t.start.x) >= 4_000_000)
    other = next(n.id for n in ex.design.nets if n.id != victim.net)
    lo, hi = sorted((victim.start.x, victim.end.x))
    third = (hi - lo) // 3
    # parallel to the victim, edge-to-edge gap 50 um (< the 200 um clearance)
    y = victim.start.y + victim.width // 2 + 125_000 + 50_000
    sol = base_solution(ex, routes=[route(other, 3, lo + third, y, hi - third, y)])
    with pytest.raises(ApplyDrcRegression) as e:
        apply_solution(session.kicad, session.board, ex, sol, confirm=yes, backup_dir=tmp_path,
                       check_drc=True)
    assert "clearance" in e.value.regressions
    assert BoardSnapshot.take(session.board).digest() == before


def test_good_change_passes_the_drc_gate(session, tmp_path):
    """Replace an existing track by an identical one: nothing real changed, so DRC must agree."""
    ex = extract_design(session.board)
    t = next(t for t in ex.design.existing_copper.tracks if not t.locked)
    sol = base_solution(ex, removed=[t.id],
                        routes=[route(t.net, t.layer, t.start.x, t.start.y, t.end.x, t.end.y, t.width)])
    res = apply_solution(session.kicad, session.board, ex, sol, confirm=yes,
                         backup_dir=tmp_path, check_drc=True)
    assert res.drc_before is not None and res.drc_after is not None
    assert not res.drc_after.regressions_vs(res.drc_before)
    assert res.summary.tracks_removed == 1 and res.summary.tracks_added == 1


def test_single_sided_mode_is_enforced_end_to_end(session):
    # The demo board has copper on both layers and vias, which a single-sided board cannot have:
    # the engine must reject it rather than quietly optimise something invalid.
    ex = extract_design(session.board, mode=po.BoardMode.single_sided(34, "front"))
    with pytest.raises(po.InvalidDesignError, match="single-sided"):
        po.Optimizer().optimize(ex.design)


def test_real_placement_applies_through_the_drc_gate_and_undoes(session, tmp_path):
    ex = extract_design(session.board)
    before = BoardSnapshot.take(session.board).digest()
    sol = po.Optimizer(po.Config(seed=1, routing=False)).optimize(ex.design)
    assert sol.status == "incomplete" and not sol.routes
    res = apply_solution(session.kicad, session.board, ex, sol, confirm=yes,
                         backup_dir=tmp_path, check_drc=True)
    assert res.summary.footprints_changed > 0 and res.summary.stale_zones == 1
    # Moving parts must not create shorts or overlaps.
    for kind in ("clearance", "shorting_items", "courtyards_overlap", "hole_clearance",
                 "pth_inside_courtyard", "npth_inside_courtyard",
                 "copper_edge_clearance", "solder_mask_bridge"):
        assert res.drc_after.errors_by_type.get(kind, 0) <= \
            res.drc_before.errors_by_type.get(kind, 0), kind
    session.kicad.run_action("common.Interactive.undo")
    time.sleep(0.5)
    assert BoardSnapshot.take(session.board).digest() == before


def test_real_placement_and_routing_passes_kicad_drc(session, tmp_path):
    ex = extract_design(session.board)
    before = BoardSnapshot.take(session.board).digest()
    sol = po.Optimizer(po.Config(seed=1)).optimize(ex.design)
    assert sol.status in ("complete", "incomplete"), sol.diagnostics
    assert len(sol.unrouted) <= 4, sol.unrouted  # 81 nets
    res = apply_solution(session.kicad, session.board, ex, sol, confirm=yes,
                         backup_dir=tmp_path, check_drc=True)
    assert res.summary.tracks_added > 0
    # KiCad's own checker agrees: no shorts, no clearance problems.
    for kind in ("clearance", "shorting_items", "tracks_crossing", "hole_clearance",
                 "copper_edge_clearance", "track_width", "annular_width", "hole_to_hole",
                 "courtyards_overlap", "pth_inside_courtyard", "solder_mask_bridge"):
        assert res.drc_after.errors_by_type.get(kind, 0) <= \
            res.drc_before.errors_by_type.get(kind, 0), kind
    assert res.drc_after.unconnected < res.drc_before.unconnected // 10
    session.kicad.run_action("common.Interactive.undo")
    time.sleep(0.5)
    assert BoardSnapshot.take(session.board).digest() == before


def test_disclaimer_says_what_will_happen():
    for phrase in ("UNLOCKED", "hand-routed", "locked", "Ctrl+Z", "backup"):
        assert phrase in DISCLAIMER
    assert isinstance(Path, type)
