"""Turn a live KiCad board (via the IPC API) into the engine's neutral ``Design``.

Nothing is dropped silently: anything the data model cannot represent yet is counted in
``ExtractionReport.unsupported`` and explained in ``warnings`` so callers can show it.
"""

from __future__ import annotations

import dataclasses
import json
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from kipy.board_types import BoardLayer, ViaType

from pcb_optimizer import model as m

from .outline import (
    OutlineError,
    arc_points,
    area2,
    contains,
    item_path,
    reading_order,
    split_outline,
    stroke_quad,
)
from .snapshot import BoardSnapshot, is_teardrop
from .transform import board_to_local

COPPER_LAYERS = {int(BoardLayer.BL_F_Cu), int(BoardLayer.BL_B_Cu)} | set(range(4, 34))
F_CU, B_CU = int(BoardLayer.BL_F_Cu), int(BoardLayer.BL_B_Cu)
EDGE_CUTS = int(BoardLayer.BL_Edge_Cuts)
COURTYARD_LAYERS = {int(BoardLayer.BL_F_CrtYd), int(BoardLayer.BL_B_CrtYd)}
FALLBACK_COURTYARD_MARGIN = 250_000  # 0.25 mm around the pads when a footprint has no courtyard


class ExtractionError(RuntimeError):
    """The board cannot be turned into a trustworthy Design."""


@dataclass
class ExtractionReport:
    warnings: List[str] = field(default_factory=list)
    #: item kind -> count of board items the Design does not (yet) represent
    unsupported: Dict[str, int] = field(default_factory=lambda: defaultdict(int))

    @property
    def lossless(self) -> bool:
        return not self.unsupported


@dataclass
class Extraction:
    design: m.Design
    report: ExtractionReport
    snapshot: BoardSnapshot
    #: Design ids -> live kipy items, so a later apply can address them
    footprints: Dict[str, Any]
    copper: Dict[str, Any]  # existing track/via KIID -> kipy item
    #: Every board outline in the file (``design.board`` is the largest of them).
    boards: List[m.Board] = field(default_factory=list)
    #: Footprint id -> the schematic symbol it belongs to (the same in every copy of a repeated
    #: hierarchical sheet), and pad id -> pad number. They tell identical boards apart from
    #: look-alikes. A footprint without a symbol has no entry.
    symbol_keys: Dict[str, str] = field(default_factory=dict)
    pad_numbers: Dict[str, str] = field(default_factory=dict)
    #: Footprint id -> its library name ("Library:Footprint"); what makes two parts the same part.
    footprint_names: Dict[str, str] = field(default_factory=dict)


def _pt(v) -> m.Point:
    return m.Point(int(v.x), int(v.y))


def _shape_items(shapes, report: ExtractionReport, what: str) -> List[tuple]:
    """Convert kipy board shapes to the tuple form ``outline.py`` understands."""
    items: List[tuple] = []
    for s in shapes:
        kind = type(s).__name__
        try:
            if kind == "BoardSegment":
                items.append(("line", (s.start.x, s.start.y), (s.end.x, s.end.y)))
            elif kind == "BoardArc":
                items.append(("arc", (s.start.x, s.start.y), (s.mid.x, s.mid.y), (s.end.x, s.end.y)))
            elif kind == "BoardRectangle":
                items.append(("rect", (s.top_left.x, s.top_left.y),
                              (s.bottom_right.x, s.bottom_right.y)))
            elif kind == "BoardCircle":
                items.append(("circle", (s.center.x, s.center.y),
                              (s.radius_point.x, s.radius_point.y)))
            elif kind == "BoardBezier":
                items.append(("bezier", *((p.x, p.y) for p in (s.start, s.control1, s.control2, s.end))))
            elif kind == "BoardPolygon":
                for pwh in s.polygons:
                    items.append(("poly", _poly_points(pwh.outline)))
            else:
                report.unsupported[f"{what}:{kind}"] += 1
        except AttributeError as e:  # API shape differs from what we expect: say so, don't guess
            report.unsupported[f"{what}:{kind}"] += 1
            report.warnings.append(f"cannot read {what} item of type {kind}: {e}")
    return items


def _poly_points(polyline) -> List[Tuple[int, int]]:
    pts: List[Tuple[int, int]] = []
    for n in polyline.nodes:
        if n.has_point:
            pts.append((int(n.point.x), int(n.point.y)))
        elif n.has_arc:
            a = n.arc
            pts.extend(arc_points((a.start.x, a.start.y), (a.mid.x, a.mid.y), (a.end.x, a.end.y))[:-1])
    return pts


def _nets(board, names: List[str], constraints: m.Constraints, report: ExtractionReport,
          rules: Dict[str, Any]) -> List[m.Net]:
    """Each net with the dimensions of the netclass KiCad gives it."""
    wanted = set(names)
    classes: Dict[str, Any] = {}
    known = [n for n in board.get_nets() if n.name in wanted]
    try:
        classes = board.get_netclass_for_nets(known) if known else {}
    except Exception as e:  # noqa: BLE001  (without them every net gets the Default dimensions)
        report.warnings.append(f"netclasses could not be read ({e}); Default applies to every net")

    out = []
    for name in names:
        net = m.Net(id=name, name=name)
        nc = classes.get(name)
        if nc is not None:
            net.netclass = nc.name
            if nc.track_width:
                net.track_width = max(int(nc.track_width), constraints.min_track_width)
            if nc.clearance:
                net.clearance = max(int(nc.clearance), constraints.min_clearance)
            if nc.via_drill:
                net.via_drill = max(int(nc.via_drill), _minimum(rules, "min_through_hole_diameter"))
            if nc.via_diameter:
                drill = net.via_drill or constraints.via_drill
                net.via_diameter = max(
                    int(nc.via_diameter), _minimum(rules, "min_via_diameter"),
                    drill + 2 * _minimum(rules, "min_via_annular_width"))
        out.append(net)
    return out


def _outline_problem(error: OutlineError, edge, report: ExtractionReport) -> str:
    """Say what was found on Edge.Cuts and what to do about it."""
    kinds = Counter(type(s).__name__.replace("Board", "").lower() for s in edge)
    if not kinds:
        return ("the board has no outline: nothing is drawn on the Edge.Cuts layer. Draw the board "
                "edge there as a closed shape (for example Place > Draw Rectangle on Edge.Cuts).")
    found = ", ".join(f"{n} {kind}(s)" for kind, n in sorted(kinds.items()))
    skipped = [k.split(":", 1)[1] for k in report.unsupported if k.startswith("edge:")]
    extra = f" Not supported: {', '.join(skipped)}." if skipped else ""
    return (f"board outline is unusable: {error}. Edge.Cuts contains {found}.{extra} "
            "The outline must be one closed shape.")


def _board_rules(project, report: ExtractionReport) -> Dict[str, Any]:
    """The board's minimum rules (millimetres), which the IPC API does not expose."""
    rules: Dict[str, Any] = {}
    pro = Path(project.path) / f"{project.name}.kicad_pro"
    try:
        rules = json.loads(pro.read_text(encoding="utf-8"))["board"]["design_settings"]["rules"]
    except (OSError, KeyError, ValueError) as e:
        report.warnings.append(
            f"board minimum rules not readable from {pro.name} ({e}); using netclass/defaults"
        )
    return rules


def _minimum(rules: Dict[str, Any], key: str) -> int:
    return round(float(rules.get(key, 0)) * 1_000_000)


def _constraints(board, report: ExtractionReport, allow_vias: bool) -> m.Constraints:
    project = board.get_project()
    classes = {c.name: c for c in project.get_net_classes()}
    default = classes.get("Default") or next(iter(classes.values()), None)
    rules = _board_rules(project, report)

    def mm(key: str, fallback_nm: int) -> int:
        return round(float(rules[key]) * 1_000_000) if key in rules else fallback_nm

    nc_clear = int(default.clearance) if default and default.clearance else 200_000
    nc_track = int(default.track_width) if default and default.track_width else 200_000
    nc_via = int(default.via_diameter) if default and default.via_diameter else 600_000
    nc_drill = int(default.via_drill) if default and default.via_drill else 300_000
    return m.Constraints(
        min_track_width=mm("min_track_width", nc_track),
        min_clearance=max(mm("min_clearance", 0), nc_clear),
        via_diameter=max(nc_via, mm("min_via_diameter", 0)),
        via_drill=max(nc_drill, mm("min_through_hole_diameter", 0)),
        min_annular_ring=mm("min_via_annular_width", 100_000),
        edge_clearance=mm("min_copper_edge_clearance", 300_000),
        allow_vias=allow_vias,
        allow_jumpers=False,
        track_width=max(nc_track, mm("min_track_width", 0)),
    )


def extract_design(board, mode: Optional[m.BoardMode] = None) -> Extraction:
    """Read ``board`` (a ``kipy`` Board) into a Design.

    ``mode``: KiCad cannot express a single-sided board (it requires >= 2 copper layers), so the
    caller states it, e.g. ``BoardMode.single_sided(copper_layer=34)``. Default: double-sided for
    two copper layers, multilayer otherwise.
    """
    report = ExtractionReport()
    snapshot = BoardSnapshot.take(board)

    enabled = {int(layer) for layer in board.get_enabled_layers()}
    copper = sorted((lyr for lyr in enabled if lyr in COPPER_LAYERS),
                    key=lambda x: (x != F_CU, x == B_CU, x))
    if len(copper) < 2:
        raise ExtractionError(f"expected at least 2 copper layers, found {len(copper)}")
    layers = [m.CopperLayer(lyr, board.get_layer_name(lyr)) for lyr in copper]
    if mode is None:
        mode = m.BoardMode.double_sided() if len(copper) == 2 else m.BoardMode.multilayer()
    single = mode.kind == "single_sided"

    # --- outline -------------------------------------------------------------------------
    fps = board.get_footprints()
    edge = [s for s in board.get_shapes() if int(s.layer) == EDGE_CUTS]
    # Part of the outline may be drawn inside footprints (module templates, edge connectors).
    outline_owners: Dict[str, str] = {}
    for fp in fps:
        drawn = [s for s in fp.definition.shapes if int(s.layer) == EDGE_CUTS]
        if drawn:
            edge += drawn
            outline_owners[fp.id.value] = fp.reference_field.text.value
    try:
        outer, inner = split_outline(_shape_items(edge, report, "edge"))
    except OutlineError as e:
        raise ExtractionError(_outline_problem(e, edge, report)) from e
    # A loop beside the outline is another board in the same file; one inside it is a cut-out.
    outlines, cutouts = [outer], []
    for lp in inner:
        (cutouts if any(contains(o, lp[0]) for o in outlines) else outlines).append(lp)
    if outline_owners:
        report.warnings.append(
            "kept in place because they draw part of the board edge: "
            + ", ".join(sorted(outline_owners.values())))
    keepouts = [m.Keepout([m.Point(*p) for p in lp], no_components=True, no_copper=True,
                          no_tracks=True)
                for lp in cutouts]
    if cutouts:
        report.warnings.append(f"{len(cutouts)} inner board cut-out(s) imported as keep-outs")
    board_model = m.Board(outline=[m.Point(*p) for p in outer], layers=layers, mode=mode,
                          keepouts=keepouts)

    # --- footprints and pads ---------------------------------------------------------------
    pad_objs = []  # (footprint index, pad, copper layer used for the polygon)
    for fi, fp in enumerate(fps):
        for pad in fp.definition.pads:
            lyrs = [int(x) for x in pad.padstack.layers if int(x) in copper]
            pad_objs.append((fi, pad, lyrs[0] if lyrs else None))
    polys: Dict[Tuple[int, str], Any] = {}
    by_layer: Dict[int, List[int]] = defaultdict(list)
    for i, (_, _, lyr) in enumerate(pad_objs):
        if lyr is not None:
            by_layer[lyr].append(i)
    for lyr, idxs in by_layer.items():
        result = board.get_pad_shapes_as_polygons([pad_objs[i][1] for i in idxs], lyr)
        for i, poly in zip(idxs, result):
            polys[(i, "poly")] = poly

    footprints: Dict[str, Any] = {}
    symbol_keys: Dict[str, str] = {}
    pad_numbers: Dict[str, str] = {}
    footprint_names: Dict[str, str] = {}
    out_fps: List[m.Footprint] = []
    nets_seen: Dict[str, None] = {}
    pad_cursor = 0
    for fp in fps:
        origin = (int(fp.position.x), int(fp.position.y))
        deg = fp.orientation.degrees
        back = int(fp.layer) == B_CU
        pads: List[m.Pad] = []
        for pad in fp.definition.pads:
            idx = pad_cursor
            pad_cursor += 1
            lyr = pad_objs[idx][2]
            net = pad.net.name if pad.net and pad.net.name else None
            if net:
                nets_seen[net] = None
            px, py = int(pad.position.x), int(pad.position.y)
            offset = board_to_local(px, py, origin, deg, back)
            poly = polys.get((idx, "poly"))
            if poly is not None:
                # The polygon (board coords) becomes footprint-local, then pad-relative, because
                # the Design stores pad shapes relative to the pad's own offset.
                pts = [board_to_local(x, y, origin, deg, back) for x, y in _poly_points(poly.outline)]
                shape = m.PadShape(
                    "polygon", points=[m.Point(q[0] - offset[0], q[1] - offset[1]) for q in pts])
            else:
                drill = pad.padstack.drill.diameter
                d = max(int(drill.x), int(drill.y)) if drill else 0
                if d <= 0:
                    report.warnings.append(f"pad {fp.reference_field.text.value}/{pad.number} "
                                           "has no copper shape and no drill; skipped")
                    continue
                shape = m.PadShape("circle", diameter=d)
            drill_d = pad.padstack.drill.diameter if pad.padstack.drill else None
            drill_nm = max(int(drill_d.x), int(drill_d.y)) if drill_d else 0
            pad_numbers[pad.id.value] = str(pad.number)
            pads.append(m.Pad(
                id=pad.id.value, offset=m.Point(*offset), shape=shape,
                layers=lyrs_for(pad, copper), drill=drill_nm or None, net=net))

        cy_items = _shape_items(
            [s for s in fp.definition.shapes if int(s.layer) in COURTYARD_LAYERS], report, "courtyard")
        courtyard = _courtyard(cy_items, pads, origin, deg, back, report, fp)
        draws_edge = fp.id.value in outline_owners
        # A board template's courtyard spans the whole board; it must not block every other part.
        if draws_edge and abs(area2([(p.x, p.y) for p in courtyard] or [(0, 0)])) > abs(area2(outer)) / 2:
            courtyard = [m.Point(0, 0)] * 3
        out_fps.append(m.Footprint(
            id=fp.id.value, reference=fp.reference_field.text.value, position=m.Point(*origin),
            rotation_mdeg=round(deg * 1000) % 360_000, side="back" if back else "front",
            locked=bool(fp.locked) or draws_edge, courtyard=courtyard, pads=pads,
        ))
        footprints[fp.id.value] = fp
        try:
            lib = fp.definition.id
            if lib.name:
                footprint_names[fp.id.value] = f"{lib.library}:{lib.name}"
        except Exception:  # noqa: BLE001  (no name: the pads are compared instead)
            pass
        try:
            path = fp.sheet_path.path
            if path:
                symbol_keys[fp.id.value] = f"{path[-1].value}|{fp.value_field.text.value}"
        except Exception:  # noqa: BLE001  (older KiCad: no symbol path; such a board is never reused)
            pass

    # --- existing copper ---------------------------------------------------------------------
    tracks: List[m.Track] = []
    vias: List[m.Via] = []
    copper_items: Dict[str, Any] = {}
    for t in board.get_tracks():
        kind = type(t).__name__
        if kind not in ("Track", "ArcTrack"):
            report.unsupported[f"copper:{kind}"] += 1
            continue
        if t.net.name:
            nets_seen.setdefault(t.net.name, None)
        points = [_pt(t.start), _pt(t.end)]
        # A locked arc stays on the board, so its shape matters. An unlocked one is only ever
        # removed as a whole, and its chord stands for it.
        if kind == "ArcTrack" and t.locked:
            points = [m.Point(*p) for p in arc_points(
                (t.start.x, t.start.y), (t.mid.x, t.mid.y), (t.end.x, t.end.y))]
        for start, end in zip(points, points[1:]):
            tracks.append(m.Track(net=t.net.name, layer=int(t.layer), start=start, end=end,
                                  width=int(t.width), locked=bool(t.locked), id=t.id.value))
        copper_items[t.id.value] = t
    for v in board.get_vias():
        if v.type != ViaType.VT_THROUGH:
            # Modelled as a through via: conservative while it stays, and removable if unlocked.
            report.unsupported["copper:non_through_via"] += 1
        if v.net.name:
            nets_seen.setdefault(v.net.name, None)
        vias.append(m.Via(net=v.net.name, position=_pt(v.position), diameter=int(v.diameter),
                          drill=int(v.drill_diameter), locked=bool(v.locked), id=v.id.value))
        copper_items[v.id.value] = v
    constraints = _constraints(board, report, allow_vias=not single)
    # A netclass may ask for less than the board minimums; the minimums win.
    rules = _board_rules(board.get_project(), ExtractionReport())
    nets = _nets(board, list(nets_seen), constraints, report, rules)
    widest = max([constraints.min_clearance, *(n.clearance or 0 for n in nets)])
    board_model.keepouts.extend(_copper_drawings(board, set(copper), widest, report))
    for z in board.get_zones():
        if is_teardrop(z):
            continue
        if not z.is_rule_area():
            report.unsupported["zone"] += 1
            continue
        report.unsupported["rule_area"] += 1
        # kipy 0.8.0 has no public accessor for the keep-out flags.
        rules = z._proto.rule_area_settings
        no_tracks = rules.keepout_tracks or rules.keepout_vias
        if rules.keepout_footprints or rules.keepout_pads or no_tracks:
            polygon = [m.Point(*p) for p in _poly_points(z.outline.outline)]
            if len(polygon) >= 3:
                board_model.keepouts.append(m.Keepout(
                    polygon, no_components=rules.keepout_footprints, no_copper=rules.keepout_pads,
                    no_tracks=no_tracks))
            else:
                report.warnings.append(f"rule area '{z.name}' has no usable outline")
    if report.unsupported.get("zone"):
        report.warnings.append(
            f"{report.unsupported['zone']} copper zone(s) are not modelled: the engine ignores "
            "their copper, and their fills must be refilled in KiCad (B) after applying")
    if report.unsupported.get("rule_area"):
        report.warnings.append(
            f"{report.unsupported['rule_area']} rule area(s): footprint, pad, track and via "
            "keep-outs are honoured; copper-pour and placement rules are ignored")

    design = m.Design(
        board=board_model,
        constraints=constraints,
        footprints=out_fps, nets=nets, existing_copper=m.ExistingCopper(tracks, vias),
    )
    # Boards are numbered as one reads them on screen (top row first, left to right).
    boards = [dataclasses.replace(board_model, outline=[m.Point(*p) for p in outlines[i]])
              for i in reading_order(outlines)]
    return Extraction(design, report, snapshot, footprints, copper_items, boards,
                      symbol_keys, pad_numbers, footprint_names)


F_MASK = int(BoardLayer.BL_F_Mask)
B_MASK = int(BoardLayer.BL_B_Mask)


def _copper_drawings(board, copper, clearance: int, report: ExtractionReport) -> List[m.Keepout]:
    """Areas tracks must avoid because of drawings: text and graphics on copper are copper, and
    openings drawn on the solder mask would expose whatever runs underneath."""
    layer_for = {layer: layer for layer in copper}
    layer_for.update({F_MASK: F_CU, B_MASK: B_CU})
    items = list(board.get_text()) + list(board.get_shapes())
    for fp in board.get_footprints():
        drawn = [s for s in fp.definition.shapes if int(s.layer) in layer_for]
        # Footprint drawings move with their footprint; only those that never move are fixed areas.
        if drawn and (fp.locked or not any(p.net.name for p in fp.definition.pads)):
            items += drawn
        elif drawn:
            report.warnings.append(
                f"{fp.reference_field.text.value}: copper or mask drawings are not modelled")
    items = [i for i in items if int(i.layer) in layer_for]
    if not items:
        return []
    out = []

    def keep_out(item, points) -> None:
        out.append(m.Keepout(
            [m.Point(*p) for p in points], no_components=False,
            no_copper=int(item.layer) in copper, no_tracks=True,
            layers=[layer_for[int(item.layer)]]))

    solid = []
    for item in items:
        shape = getattr(item, "attributes", None)
        outline_only = hasattr(shape, "fill") and not shape.fill.filled
        drawn = _shape_items([item], report, "copper drawing") if outline_only else []
        if not drawn:
            solid.append(item)
            continue
        # An unfilled shape is only its line: what it surrounds stays usable.
        half = shape.stroke.width // 2 + clearance
        for primitive in drawn:
            path = item_path(primitive)
            for a, b in zip(path, path[1:]):
                keep_out(item, stroke_quad(a, b, half))
    for item, box in zip(solid, board.get_item_bounding_box(solid) if solid else []):
        if box is None:
            report.warnings.append("a drawing on a copper or mask layer has no size: ignored")
            continue
        x0, y0 = int(box.pos.x) - clearance, int(box.pos.y) - clearance
        x1 = int(box.pos.x + box.size.x) + clearance
        y1 = int(box.pos.y + box.size.y) + clearance
        keep_out(item, [(x0, y0), (x1, y0), (x1, y1), (x0, y1)])
    return out


def lyrs_for(pad, copper: List[int]) -> List[int]:
    return [int(x) for x in pad.padstack.layers if int(x) in copper]


def _courtyard(items, pads, origin, deg, back, report, fp) -> List[m.Point]:
    ref = fp.reference_field.text.value
    if items:
        try:
            outer, _ = split_outline(items)
            return [m.Point(*board_to_local(x, y, origin, deg, back)) for x, y in outer]
        except OutlineError as e:
            report.warnings.append(f"{ref}: courtyard unusable ({e}); using padded pad bounds")
    else:
        report.warnings.append(f"{ref}: no courtyard; using padded pad bounds")
    xs: List[int] = []
    ys: List[int] = []
    for p in pads:
        for q in p.shape.points or []:
            xs.append(p.offset.x + q.x)
            ys.append(p.offset.y + q.y)
        if not p.shape.points:
            xs.append(p.offset.x)
            ys.append(p.offset.y)
    if not xs:
        # Logos and drawings: nothing electrical or mechanical to collide with.
        report.warnings.append(f"{ref}: no courtyard and no pads; it occupies no space")
        return []
    c = FALLBACK_COURTYARD_MARGIN
    x0, x1, y0, y1 = min(xs) - c, max(xs) + c, min(ys) - c, max(ys) + c
    return [m.Point(x0, y0), m.Point(x1, y0), m.Point(x1, y1), m.Point(x0, y1)]
