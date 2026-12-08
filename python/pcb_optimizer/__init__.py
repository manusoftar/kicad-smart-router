"""High-level Python API for the KiCad smart placement and routing engine.

    import pcb_optimizer as po

    optimizer = po.Optimizer(po.Config(seed=1, budget=po.Budget(max_seconds=120)))
    solution = optimizer.optimize(design, on_progress=print)
    if not solution.is_complete:
        print(solution.status, solution.unrouted)

The heavy work happens in a native sidecar executable; this package only builds the request,
streams progress and turns the response (or any failure) into explicit Python objects.
"""

from __future__ import annotations

import threading
from typing import Optional

from . import errors
from ._engine import ProgressCallback, engine_version, find_engine, run_optimize
from .errors import (
    BadRequestError,
    Cancelled,
    EngineCrashed,
    EngineNotFound,
    EngineTimeout,
    InvalidDesignError,
    PcbOptimizerError,
    ProtocolMismatch,
)
from .model import (
    MM,
    PROTOCOL_VERSION,
    SCHEMA_VERSION,
    Board,
    BoardMode,
    Budget,
    Config,
    Constraints,
    CopperLayer,
    Design,
    ExistingCopper,
    Footprint,
    Keepout,
    Net,
    Pad,
    PadShape,
    Placement,
    Point,
    Solution,
    Track,
    Unrouted,
    Via,
)

__version__ = "0.1.0"


class Optimizer:
    """Runs the native engine on a :class:`Design`."""

    def __init__(self, config: Optional[Config] = None, engine_path: Optional[str] = None):
        self.config = config or Config()
        self.engine_path = engine_path

    def optimize(
        self,
        design: Design,
        on_progress: Optional[ProgressCallback] = None,
        cancel: Optional[threading.Event] = None,
        timeout: Optional[float] = None,
    ) -> Solution:
        """Optimise ``design``. Never returns a "successful" object for a failed run: errors raise,
        and ``Solution.is_complete`` is true only for a verified, fully connected result.

        ``on_progress(stage, fraction_or_None, message)`` is called from the calling thread.
        Set ``cancel`` to abort; ``timeout`` (seconds) kills the engine and raises."""
        from .model import to_dict

        request = {
            "protocol_version": PROTOCOL_VERSION,
            "design": design.to_dict(),
            "config": to_dict(self.config),
        }
        raw = run_optimize(
            request,
            explicit_path=self.engine_path,
            on_progress=on_progress,
            cancel=cancel,
            timeout=timeout,
        )
        return Solution.from_dict(raw)


__all__ = [
    "Optimizer", "Design", "Config", "Budget", "Solution", "errors", "engine_version",
    "find_engine", "MM", "SCHEMA_VERSION", "PROTOCOL_VERSION", "Board", "BoardMode",
    "Constraints", "CopperLayer", "ExistingCopper", "Footprint", "Keepout", "Net", "Pad",
    "PadShape", "Placement", "Point", "Track", "Unrouted", "Via", "PcbOptimizerError",
    "EngineNotFound", "ProtocolMismatch", "InvalidDesignError", "BadRequestError",
    "Cancelled", "EngineTimeout", "EngineCrashed",
]
