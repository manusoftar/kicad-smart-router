"""What the KiCad button does, without any user interface: read the board, run the engine,
describe the result, apply it. The window in :mod:`kicad_adapter.ui` is a thin layer over this."""

from __future__ import annotations

import shutil
import threading
from collections import Counter
from dataclasses import dataclass
from typing import Callable, List, Optional

import pcb_optimizer as po

from . import multiboard
from .apply import ApplyResult, ApplySummary, apply_solution, summarize
from .extract import Extraction, extract_design

MAX_LISTED = 12


@dataclass
class Options:
    placement: bool = True
    routing: bool = True
    #: Copper layer id of a single-sided board; ``None`` = use all copper layers.
    single_sided_layer: Optional[int] = None
    #: Least distance between component courtyards, in mm (room for silkscreen and hands).
    component_gap_mm: float = 1.0
    #: Boards that are exact copies of each other are calculated once and copied.
    reuse_identical: bool = True


@dataclass
class Plan:
    extraction: Extraction
    solution: po.Solution
    summary: ApplySummary

    @property
    def can_apply(self) -> bool:
        return self.solution.status in ("complete", "incomplete") and not self.summary.is_noop


def board_parts(extraction: Extraction):
    """``[(board label, [KiCad footprints on it])]``, in the numbering the report uses."""
    designs, _outside = multiboard.split(extraction.design, extraction.boards)
    return [(multiboard.label(i, d), [extraction.footprints[f.id] for f in d.footprints])
            for i, d in enumerate(designs)]


def make_plan(board, options: Options,
              on_progress: Optional[Callable[[str, Optional[float], str], None]] = None,
              cancel: Optional[threading.Event] = None) -> Plan:
    """Read ``board`` and optimize it. Changes nothing in KiCad."""
    if not (options.placement or options.routing):
        raise ValueError("choose placement, routing or both")
    mode = None
    if options.single_sided_layer is not None:
        # Components sit on the side opposite to the copper.
        back_copper = board.get_layer_name(options.single_sided_layer).startswith("B.")
        mode = po.BoardMode.single_sided(options.single_sided_layer,
                                         "front" if back_copper else "back")
    extraction = extract_design(board, mode=mode)
    extraction.design.constraints.courtyard_gap = round(options.component_gap_mm * 1_000_000)
    config = po.Config(seed=1, placement=options.placement, routing=options.routing)
    optimizer = po.Optimizer(config)
    boards = extraction.boards
    if len(boards) <= 1:
        solution = optimizer.optimize(extraction.design, on_progress=on_progress, cancel=cancel)
    else:
        def one(design, index):
            def progress(stage, fraction, message):
                if on_progress:
                    on_progress(stage, fraction, f"board {index + 1} of {len(boards)}, {message}")

            return optimizer.optimize(design, on_progress=progress, cancel=cancel)

        identity = (multiboard.Identity(extraction.symbol_keys, extraction.pad_numbers,
                                        extraction.footprint_names)
                    if options.reuse_identical else None)
        solution = multiboard.optimize(extraction.design, boards, one,
                                       remove_stray=options.routing, identity=identity)
    return Plan(extraction, solution, summarize(extraction, solution))


def describe(plan: Plan) -> str:
    """Plain-text report of a plan, shown before anything is applied."""
    sol = plan.solution
    headline = {
        "complete": "Complete: every connection is routed.",
        "incomplete": "INCOMPLETE: some nets are not routed.",
        "invalid": "INVALID result: it breaks a design rule and will not be applied.",
    }.get(sol.status, f"Status: {sol.status}")
    lines: List[str] = [headline, "", "If applied: " + plan.summary.text()]
    s = plan.summary
    if s.tracks_removed or s.vias_removed:
        lines += ["", "Every track and via that is NOT locked is removed and routed again, so old "
                  "routing never gets in the way. To keep some, lock them in KiCad (select, press "
                  "L) and press Run again."]
    if sol.unrouted:
        lines += ["", f"Not routed ({len(sol.unrouted)} net(s)):"]
        lines += [f"  {u.net}: {u.reason}" for u in sol.unrouted[:MAX_LISTED]]
        if len(sol.unrouted) > MAX_LISTED:
            lines.append(f"  ... and {len(sol.unrouted) - MAX_LISTED} more")
    warnings = Counter(plan.extraction.report.warnings)
    if warnings:
        lines += ["", "Board features the engine does not fully understand:"]
        lines += [f"  {w}" for w in list(warnings)[:MAX_LISTED]]
        if len(warnings) > MAX_LISTED:
            lines.append(f"  ... and {len(warnings) - MAX_LISTED} more")
    if sol.diagnostics:
        lines += ["", "Engine notes:"] + [f"  {d}" for d in sol.diagnostics]
    return "\n".join(lines)


def find_kicad_cli(kicad) -> Optional[str]:
    """KiCad tells where its own kicad-cli is; PATH is the fallback."""
    try:
        path = kicad.get_kicad_binary_path("kicad-cli")
        if path and shutil.which(path):
            return path
    except Exception:  # noqa: BLE001  (older server: fall back to PATH)
        pass
    return shutil.which("kicad-cli")


def apply_plan(kicad, board, plan: Plan, confirm: Callable[[ApplySummary], bool],
               check_drc: bool) -> ApplyResult:
    """Apply in one undo step, after a backup. See :func:`kicad_adapter.apply.apply_solution`."""
    return apply_solution(kicad, board, plan.extraction, plan.solution, confirm=confirm,
                          check_drc=check_drc,
                          kicad_cli=find_kicad_cli(kicad) if check_drc else None)
