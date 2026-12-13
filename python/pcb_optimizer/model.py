"""Plain-data mirror of the engine's Design / Solution JSON schema (schema_version 0).

All lengths are integer nanometres, matching KiCad's internal unit. Rotations are integer
thousandths of a degree. Keeping everything integral means the Python side never introduces
rounding between KiCad and the engine.
"""

from __future__ import annotations

from dataclasses import dataclass, field, fields, is_dataclass
from typing import Any, Dict, List, Optional

SCHEMA_VERSION = 0
PROTOCOL_VERSION = 0
MM = 1_000_000  # nanometres per millimetre


def to_dict(obj: Any) -> Any:
    """Recursively convert dataclasses to JSON-ready dicts, dropping ``None`` fields
    (every optional field on the engine side has a default)."""
    if is_dataclass(obj) and not isinstance(obj, type):
        return {f.name: to_dict(getattr(obj, f.name)) for f in fields(obj)
                if getattr(obj, f.name) is not None}
    if isinstance(obj, (list, tuple)):
        return [to_dict(x) for x in obj]
    return obj


@dataclass
class Point:
    x: int
    y: int


@dataclass
class CopperLayer:
    id: int
    name: str


@dataclass
class BoardMode:
    kind: str  # "single_sided" | "double_sided" | "multilayer"
    copper_layer: Optional[int] = None
    component_side: Optional[str] = None  # "front" | "back"

    @classmethod
    def single_sided(cls, copper_layer: int, component_side: str = "front") -> BoardMode:
        return cls("single_sided", copper_layer, component_side)

    @classmethod
    def double_sided(cls) -> BoardMode:
        return cls("double_sided")

    @classmethod
    def multilayer(cls) -> BoardMode:
        return cls("multilayer")


@dataclass
class Keepout:
    polygon: List[Point]
    no_components: bool = True
    no_copper: bool = False
    no_tracks: bool = False
    layers: Optional[List[int]] = None  # copper layers it applies to; None = all


@dataclass
class Board:
    outline: List[Point]
    layers: List[CopperLayer]
    mode: BoardMode
    keepouts: List[Keepout] = field(default_factory=list)


@dataclass
class Constraints:
    min_track_width: int
    min_clearance: int
    via_diameter: int
    via_drill: int
    min_annular_ring: int
    edge_clearance: int
    allow_vias: bool = False
    allow_jumpers: bool = False
    track_width: Optional[int] = None  # width to route with; None = min_track_width
    courtyard_gap: int = 0  # least distance between component courtyards


@dataclass
class PadShape:
    kind: str  # "circle" | "rect" | "oval" | "polygon"
    diameter: Optional[int] = None
    width: Optional[int] = None
    height: Optional[int] = None
    points: Optional[List[Point]] = None


@dataclass
class Pad:
    id: str
    offset: Point
    shape: PadShape
    layers: List[int]
    drill: Optional[int] = None
    net: Optional[str] = None


@dataclass
class Footprint:
    id: str
    reference: str
    position: Point
    rotation_mdeg: int
    side: str
    locked: bool
    courtyard: List[Point]
    pads: List[Pad]
    allowed_rotations_mdeg: Optional[List[int]] = None
    allowed_sides: Optional[List[str]] = None


@dataclass
class Net:
    id: str
    name: str
    netclass: Optional[str] = None
    # This net's own rules (its KiCad netclass); None = the board-wide value.
    track_width: Optional[int] = None
    clearance: Optional[int] = None
    via_diameter: Optional[int] = None
    via_drill: Optional[int] = None


@dataclass
class Track:
    net: str
    layer: int
    start: Point
    end: Point
    width: int
    locked: bool = False
    id: Optional[str] = None  # KiCad item id of an existing track; None for new tracks


@dataclass
class Via:
    net: str
    position: Point
    diameter: int
    drill: int
    locked: bool = False
    id: Optional[str] = None


@dataclass
class ExistingCopper:
    tracks: List[Track] = field(default_factory=list)
    vias: List[Via] = field(default_factory=list)


@dataclass
class Design:
    board: Board
    constraints: Constraints
    footprints: List[Footprint]
    nets: List[Net]
    existing_copper: ExistingCopper = field(default_factory=ExistingCopper)
    schema_version: int = SCHEMA_VERSION

    def to_dict(self) -> Dict[str, Any]:
        return to_dict(self)


@dataclass
class Budget:
    max_seconds: Optional[float] = None
    max_iterations: Optional[int] = None


@dataclass
class Config:
    seed: int = 0
    deterministic: bool = False
    budget: Budget = field(default_factory=Budget)
    threads: Optional[int] = None
    placement: bool = True  # False = route the layout exactly as it is
    routing: bool = True  # False = placement only


# ---- results -------------------------------------------------------------------------------

@dataclass
class Placement:
    footprint: str
    position: Point
    rotation_mdeg: int
    side: str


@dataclass
class Unrouted:
    net: str
    reason: str


@dataclass
class Solution:
    status: str  # "complete" | "incomplete" | "invalid" | "not_implemented"
    placements: List[Placement]
    routes: List[Dict[str, Any]]  # kept as plain dicts until the apply phase needs types
    unrouted: List[Unrouted]
    diagnostics: List[str]
    engine_version: str
    seed: int
    removed_copper: List[str] = field(default_factory=list)

    @property
    def is_complete(self) -> bool:
        """True only for a fully connected solution that passed the engine's hard checks."""
        return self.status == "complete" and not self.unrouted

    @classmethod
    def from_dict(cls, d: Dict[str, Any]) -> Solution:
        return cls(
            status=d["status"],
            placements=[Placement(p["footprint"], Point(**p["position"]), p["rotation_mdeg"],
                                  p["side"]) for p in d["placements"]],
            routes=list(d["routes"]),
            unrouted=[Unrouted(u["net"], u["reason"]) for u in d["unrouted"]],
            diagnostics=list(d["diagnostics"]),
            engine_version=d["engine_version"],
            seed=d["seed"],
            removed_copper=list(d.get("removed_copper", [])),
        )
