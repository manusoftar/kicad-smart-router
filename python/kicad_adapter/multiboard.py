"""Several boards drawn side by side in one file: optimize each on its own, then merge.

The engine knows one board. A component stays on the board it is on, a net is routed within each
board, and a net that reaches two boards is reported: only a cable or a connector joins them."""

from __future__ import annotations

import copy
import dataclasses
from typing import Callable, Dict, List, Optional, Sequence, Tuple

from pcb_optimizer import model as m

from .outline import contains
from .transform import local_to_board


def _on(board: m.Board, point) -> bool:
    return contains([(p.x, p.y) for p in board.outline], point)


def _middle(f: m.Footprint):
    """Where a footprint is: the average of its pads (an origin may sit off the board)."""
    if not f.pads:
        return f.position.x, f.position.y
    points = [local_to_board(p.offset.x, p.offset.y, (f.position.x, f.position.y),
                             f.rotation_mdeg / 1000, f.side == "back") for p in f.pads]
    return sum(x for x, _ in points) // len(points), sum(y for _, y in points) // len(points)


def split(design: m.Design, boards: Sequence[m.Board]):
    """``(one design per board, footprints that are on none)``."""
    members: List[List[m.Footprint]] = [[] for _ in boards]
    outside: List[m.Footprint] = []
    for f in design.footprints:
        at = _middle(f)
        home = next((i for i, b in enumerate(boards) if _on(b, at)), None)
        (outside if home is None else members[home]).append(f)
    copper = design.existing_copper
    designs = [
        dataclasses.replace(
            design, board=board, footprints=footprints,
            existing_copper=m.ExistingCopper(
                [t for t in copper.tracks if _on(board, (t.start.x, t.start.y))],
                [v for v in copper.vias if _on(board, (v.position.x, v.position.y))]))
        for board, footprints in zip(boards, members)
    ]
    return designs, outside


def label(index: int, design: m.Design) -> str:
    """``board 4 (C1, J1, J11, J12...)``: boards are numbered as one reads them on screen (top
    row first, left to right); the parts say which one is meant."""
    refs = sorted(f.reference for f in design.footprints)
    shown = ", ".join(refs[:4]) + ("..." if len(refs) > 4 else "")
    return f"board {index + 1} ({shown})" if refs else f"board {index + 1}"


@dataclasses.dataclass
class Identity:
    """What tells two boards apart from look-alikes: which schematic symbol each footprint is
    (the same in every copy of a repeated sheet) and the number of each pad."""

    symbol_keys: Dict[str, str]
    pad_numbers: Dict[str, str]
    #: Footprint id -> library name. Parts with the same name are the same footprint; when a
    #: name is unknown the pads are compared instead.
    footprint_names: Dict[str, str] = dataclasses.field(default_factory=dict)


def part_keys(design: m.Design, identity: Identity) -> Dict[str, str]:
    """Footprint id -> what makes it the same part on every copy of the board: its schematic
    symbol; or, for a part with no symbol and no net (a mounting hole, a fiducial), its library
    footprint and its turn among the parts of that footprint, taken in order of position. Where a
    hole sits on a copy does not matter: it goes where the master's is. Parts that are neither
    have no entry."""
    ox, oy = _corner(design)
    keys: Dict[str, str] = {}
    lone: Dict[str, List[m.Footprint]] = {}
    for f in design.footprints:
        key = identity.symbol_keys.get(f.id)
        name = identity.footprint_names.get(f.id)
        if key is not None:
            keys[f.id] = key
        elif name and not any(p.net for p in f.pads):
            lone.setdefault(name, []).append(f)
    for name, parts in lone.items():
        parts.sort(key=lambda f: (f.position.x - ox, f.position.y - oy, f.rotation_mdeg))
        for turn, f in enumerate(parts):
            keys[f.id] = f"board-only|{name}|{turn}"
    return keys


def _corner(design: m.Design) -> Tuple[int, int]:
    return (min(p.x for p in design.board.outline), min(p.y for p in design.board.outline))


def _ring(points: List[Tuple[int, int]]) -> tuple:
    """A closed shape starting from its smallest vertex, so equal shapes compare equal."""
    k = min(range(len(points)), key=lambda i: points[i])
    return tuple(points[k:] + points[:k])


TOLERANCE = 10_000  # nm: rotating a footprint rounds its pads by a few nm, which is not a difference


def _q(v: Optional[int]) -> Optional[int]:
    return None if v is None else round(v / TOLERANCE)


def _pad_shape(p: m.Pad) -> tuple:
    s = p.shape
    pts = None
    if s.points:  # the same outline can repeat a vertex in another place
        seen = [(_q(q.x), _q(q.y)) for q in s.points]
        pts = _ring([q for i, q in enumerate(seen) if q != seen[i - 1]])
    return (s.kind, _q(s.diameter), _q(s.width), _q(s.height), pts)


def _pad_key(identity: Identity, p: m.Pad) -> tuple:
    return (identity.pad_numbers.get(p.id), _q(p.offset.x), _q(p.offset.y), _pad_shape(p),
            tuple(p.layers), _q(p.drill))


def _same_size(a: m.Design, b: m.Design) -> bool:
    def size(d):
        xs, ys = [p.x for p in d.board.outline], [p.y for p in d.board.outline]
        return (max(xs) - min(xs), max(ys) - min(ys))

    return size(a) == size(b)


def _description(design: m.Design, identity: Identity) -> Optional[tuple]:
    """Everything that decides what a run on this board produces, relative to the board's corner;
    ``None`` when the board cannot be compared (a footprint with no symbol)."""
    ox, oy = _corner(design)
    keys = part_keys(design, identity)
    outline = _ring([(p.x - ox, p.y - oy) for p in design.board.outline])
    xs, ys = [x for x, _ in outline], [y for _, y in outline]
    frozen = any(t.locked for t in design.existing_copper.tracks) or any(
        v.locked for v in design.existing_copper.vias)
    keepouts = []
    for k in design.board.keepouts:
        poly = [(p.x - ox, p.y - oy) for p in k.polygon]
        if (max(x for x, _ in poly) < min(xs) or min(x for x, _ in poly) > max(xs)
                or max(y for _, y in poly) < min(ys) or min(y for _, y in poly) > max(ys)):
            continue  # far from this board: cannot matter
        keepouts.append((k.no_components, k.no_copper, k.no_tracks,
                         tuple(k.layers) if k.layers else None, _ring(poly)))
    parts: Dict[str, tuple] = {}
    locks: Dict[str, tuple] = {}
    for f in design.footprints:
        key = keys.get(f.id)
        if key is None or key in parts:
            return None
        name = identity.footprint_names.get(f.id)
        pads = (("footprint", name),) if name else tuple(
            sorted((_pad_key(identity, p) for p in f.pads), key=repr))
        parts[key] = (pads, tuple(f.allowed_rotations_mdeg or ()),
                      tuple(f.allowed_sides or ()))
        if f.locked:
            locks[key] = (f.position.x - ox, f.position.y - oy, f.rotation_mdeg, f.side)
    return (outline, tuple(sorted(keepouts, key=repr)), tuple(sorted(parts.items())),
            tuple(sorted(locks.items())), frozen)


def _follows(leader: tuple, other: tuple) -> bool:
    """``other`` can be a copy of ``leader``: everything but the locks is equal, and every part
    locked on ``other`` is locked in the very same place on ``leader`` (a part that is free on
    ``other`` simply goes where the leader's is). The leader's locked tracks and vias are copied
    too, so ``other`` must not have locked copper of its own."""
    if other[4] or leader[:3] != other[:3]:
        return False
    master = dict(leader[3])
    return all(master.get(key) == pose for key, pose in other[3])


def _pad_difference(a: tuple, b: tuple) -> str:
    """What differs between two parts' ``(pads, rotations, sides)``, in words."""
    if a[1] != b[1] or a[2] != b[2]:
        return "different rotation or side limits"
    pads_a, pads_b = a[0], b[0]
    named = [p[0][1] for p in (pads_a, pads_b) if p and p[0][0] == "footprint"]
    if len(named) == 2:
        return f"footprint {named[0]} against {named[1]}"
    if len(pads_a) != len(pads_b):
        return f"{len(pads_a)} pads against {len(pads_b)}"
    for x, y in zip(pads_a, pads_b):
        for name, u, v in zip(("number", "x", "y", "shape", "layers", "drill"), x, y):
            if u != v:
                where = f"pad {x[0]}"
                if name in ("x", "y"):
                    return f"{where} sits at a different {name} ({u * TOLERANCE / 1e6:.2f} mm "\
                           f"against {v * TOLERANCE / 1e6:.2f} mm)"
                return f"{where} has a different {name}: {u} against {v}"
    return "pads differ"


def _why_not_copies(a: m.Design, b: m.Design, da, db, identity: Identity) -> Optional[str]:
    """Why ``b`` is not a copy of ``a``, for boards that look alike (same outline size)."""
    if da is None or db is None:
        lone = [f.reference for d, x in ((a, da), (b, db)) if x is None
                for f in d.footprints if f.id not in part_keys(d, identity)]
        return ("these have no schematic symbol and are not holes (they carry a net), so the "
                f"boards cannot be compared: {', '.join(sorted(set(lone))[:4])}")
    if db[4]:
        return "it has locked tracks or vias of its own; unlock them so it can copy the master"
    if da[0] != db[0]:
        return "the outlines differ"
    if da[1] != db[1]:
        return "keep-outs or cut-outs differ"
    ref = {k: (f.reference if not k.startswith("board-only|") else
               f"{f.reference} (hole or fiducial {k.split('|')[1]})")
           for d in (a, b) for f in d.footprints
           for k in [part_keys(d, identity).get(f.id)] if k}
    pa, pb = dict(da[2]), dict(db[2])
    if pa.keys() != pb.keys():
        extra = sorted(ref[k] for k in pa.keys() ^ pb.keys())
        return "they do not have the same components (" + ", ".join(extra[:4]) + ")"
    for key in sorted(pa, key=lambda k: ref[k]):
        if pa[key] != pb[key]:
            return f"{ref[key]} has a different footprint ({_pad_difference(pa[key], pb[key])})"
    master = dict(da[3])
    for key, pose in sorted(db[3], key=lambda kv: ref[kv[0]]):
        if master.get(key) != pose:
            if key in master:
                return (f"{ref[key]} is locked in a different place on each board; a locked part "
                        "never moves, so unlock it on one of them")
            return (f"{ref[key]} is locked on this board but free on the other; lock it on both "
                    "(in the same place) or unlock it here")
    return "the wiring or net rules differ"


def _pair_pads(identity: Identity, f: m.Footprint, g: m.Footprint, by_number: bool):
    """``[(pad of f, pad of g)]``, or ``None`` when some pad has no partner."""
    def order(pads):
        return sorted(pads, key=lambda q: (identity.pad_numbers.get(q.id) or "", q.offset.x,
                                           q.offset.y))

    if by_number:
        a, b = order(f.pads), order(g.pads)
        ok = len(a) == len(b) and all(identity.pad_numbers.get(p.id) == identity.pad_numbers.get(q.id)
                                      for p, q in zip(a, b))
        return list(zip(a, b)) if ok else None
    slots = {(identity.pad_numbers.get(q.id), _q(q.offset.x), _q(q.offset.y)): q for q in g.pads}
    pairs = []
    for p in f.pads:
        q = slots.get((identity.pad_numbers.get(p.id), _q(p.offset.x), _q(p.offset.y)))
        if q is None:
            return None
        pairs.append((p, q))
    return pairs


def _correspondence(rep: m.Design, other: m.Design, identity: Identity):
    """``(footprint id map, net id map)`` taking ``rep`` onto ``other``, or ``None``."""
    keys_rep, keys_other = part_keys(rep, identity), part_keys(other, identity)
    by_key = {keys_other[f.id]: f for f in other.footprints if f.id in keys_other}
    nets_rep = {n.id: n for n in rep.nets}
    nets_other = {n.id: n for n in other.nets}
    fmap: Dict[str, str] = {}
    nmap: Dict[str, str] = {}
    back: Dict[str, str] = {}
    for f in rep.footprints:
        g = by_key.get(keys_rep.get(f.id))
        if g is None:
            return None
        fmap[f.id] = g.id
        # The same library footprint: pads pair up by number (and by position when a number
        # repeats), however each one happens to read.
        same_name = (identity.footprint_names.get(f.id) is not None
                     and identity.footprint_names.get(f.id) == identity.footprint_names.get(g.id))
        pairs = _pair_pads(identity, f, g, same_name)
        if pairs is None:
            return None
        for p, q in pairs:
            if q is None or (p.net is None) != (q.net is None):
                return None
            if p.net and (nmap.setdefault(p.net, q.net) != q.net
                          or back.setdefault(q.net, p.net) != p.net):
                return None
    for a, b in nmap.items():
        na, nb = nets_rep.get(a), nets_other.get(b)
        if na is None or nb is None or (na.netclass, na.track_width, na.clearance, na.via_diameter,
                                        na.via_drill) != (nb.netclass, nb.track_width,
                                                          nb.clearance, nb.via_diameter,
                                                          nb.via_drill):
            return None
    return fmap, nmap


def _copy_result(rep: m.Design, solution: m.Solution, other: m.Design, fmap, nmap,
                 routing: bool) -> m.Solution:
    """The result for ``rep`` carried over to an identical board: shifted by the distance between
    the boards, with the nets and footprints renamed."""
    (rx, ry), (ox, oy) = _corner(rep), _corner(other)
    dx, dy = ox - rx, oy - ry

    def shift(point):
        return {"x": point["x"] + dx, "y": point["y"] + dy}

    routes = []
    for r in solution.routes:
        r = copy.deepcopy(r)
        r["net"] = nmap.get(r["net"], r["net"])
        for t in r["tracks"]:
            t["net"] = r["net"]
            t["start"], t["end"] = shift(t["start"]), shift(t["end"])
        for v in r["vias"]:
            v["net"] = r["net"]
            v["position"] = shift(v["position"])
        routes.append(r)
    # A run that rips up routing removes every unlocked track and via of its board.
    for t in rep.existing_copper.tracks:
        if t.locked and t.net in nmap:
            routes.append({"net": nmap[t.net], "vias": [], "tracks": [{
                "net": nmap[t.net], "layer": t.layer, "width": t.width,
                "start": shift({"x": t.start.x, "y": t.start.y}),
                "end": shift({"x": t.end.x, "y": t.end.y})}]})
    for v in rep.existing_copper.vias:
        if v.locked and v.net in nmap:
            routes.append({"net": nmap[v.net], "tracks": [], "vias": [{
                "net": nmap[v.net], "diameter": v.diameter, "drill": v.drill,
                "position": shift({"x": v.position.x, "y": v.position.y})}]})
    removed = ([x.id for x in [*other.existing_copper.tracks, *other.existing_copper.vias]
                if x.id and not x.locked] if routing else [])
    return dataclasses.replace(
        solution,
        placements=[m.Placement(fmap[p.footprint], m.Point(p.position.x + dx, p.position.y + dy),
                                p.rotation_mdeg, p.side)
                    for p in solution.placements if p.footprint in fmap],
        routes=routes,
        unrouted=[m.Unrouted(nmap.get(u.net, u.net), u.reason) for u in solution.unrouted],
        removed_copper=removed,
        diagnostics=[])


def spanning_nets(designs: Sequence[m.Design], outside: Sequence[m.Footprint]) -> Dict[str, str]:
    """Nets with pads on more than one board (or off every board), with the reason."""
    places: Dict[str, set] = {}
    groups = [(label(i, d), d.footprints) for i, d in enumerate(designs)]
    for where, footprints in [*groups, ("no board", outside)]:
        for f in footprints:
            for p in f.pads:
                if p.net:
                    places.setdefault(p.net, set()).add(where)
    return {net: f"has pads on {' and '.join(sorted(where))}: copper cannot join them (cable or "
                 "connector needed)"
            for net, where in places.items() if len(where) > 1}


def optimize(design: m.Design, boards: Sequence[m.Board],
             run: Callable[[m.Design, int], m.Solution], remove_stray: bool = False,
             identity: Optional[Identity] = None) -> m.Solution:
    """Run ``run(design, board_index)`` for every board and merge the results.

    ``identity``: lets boards that are exact copies of each other (same outline, same symbols,
    same wiring, locked parts in the same places) be calculated once, the rest being copies.

    ``remove_stray``: when routing, also remove the unlocked tracks and vias that lie outside
    every board outline. They belong to no board, so no board's run would ever remove them."""
    designs, outside = split(design, boards)
    crossing = spanning_nets(designs, outside)
    # A board identical to an earlier one reuses that board's result.
    descriptions = [_description(d, identity) if identity else None for d in designs]
    leader = list(range(len(designs)))
    matches: Dict[int, tuple] = {}
    # The board with the most locked parts leads: the others can only follow it.
    order = sorted(range(len(designs)),
                   key=lambda i: (-(len(descriptions[i][3]) if descriptions[i] else 0), i))
    leaders: List[int] = []
    for i in order:
        d = designs[i]
        if descriptions[i] is not None and d.footprints:
            for j in leaders:
                if descriptions[j] is not None and _follows(descriptions[j], descriptions[i]):
                    found = _correspondence(designs[j], d, identity)
                    if found:
                        leader[i], matches[i] = j, found
                        break
        if leader[i] == i:
            leaders.append(i)
    not_copies: List[str] = []
    if identity:
        for i in order:
            d = designs[i]
            if leader[i] != i or not d.footprints:
                continue
            for j in order[:order.index(i)]:  # the boards that lead before it
                if leader[j] == j and designs[j].footprints and _same_size(designs[j], d):
                    why = _why_not_copies(designs[j], d, descriptions[j], descriptions[i],
                                          identity)
                    not_copies.append(f"{label(i, d)} looks like {label(j, designs[j])} but is "
                                      f"not a copy: {why}")
                    break
    results: List[Optional[m.Solution]] = [
        run(d, i) if d.footprints and leader[i] == i else None for i, d in enumerate(designs)]
    for i, (fmap, nmap) in matches.items():
        results[i] = _copy_result(designs[leader[i]], results[leader[i]], designs[i], fmap, nmap,
                                remove_stray)
    done = [(i, r) for i, r in enumerate(results) if r is not None]
    if not done:
        raise ValueError("no component is inside any board outline")

    unrouted: Dict[str, str] = dict(crossing)
    diagnostics = [f"{len(boards)} separate boards in this file, optimized one by one"]
    if outside:
        diagnostics.append("not on any board, left untouched: "
                           + ", ".join(sorted(f.reference for f in outside)))
    stray = [x for x in [*design.existing_copper.tracks, *design.existing_copper.vias]
             if not any(_on(b, (x.start.x, x.start.y) if hasattr(x, "start")
                            else (x.position.x, x.position.y)) for b in boards)]
    stray_unlocked = [x.id for x in stray if x.id and not x.locked]
    if stray:
        diagnostics.append(
            f"{len(stray)} track/via item(s) lie outside every board outline (left over from an "
            + (f"older layout?): {len(stray_unlocked)} unlocked one(s) will be removed too"
               if remove_stray else "older layout?): not touched"))
    diagnostics += not_copies
    for i in matches:
        diagnostics.append(
            f"{label(i, designs[i])} is an exact copy of {label(leader[i], designs[leader[i]])}: "
            "calculated once and copied, so both come out the same")
    for i, r in done:
        name = label(i, designs[i])
        xs = [p.x for p in designs[i].board.outline]
        ys = [p.y for p in designs[i].board.outline]
        diagnostics.append(
            f"{name}: outline {(max(xs) - min(xs)) / 1e6:.1f} x {(max(ys) - min(ys)) / 1e6:.1f}"
            f" mm at ({min(xs) / 1e6:.1f}, {min(ys) / 1e6:.1f}), {len(designs[i].footprints)} parts")
        diagnostics += [f"{name}: {d}" for d in r.diagnostics]
        for u in r.unrouted:
            text = f"{name}: {u.reason}"
            unrouted[u.net] = f"{unrouted[u.net]}; {text}" if u.net in unrouted else text
    statuses = {r.status for _, r in done}
    if "invalid" in statuses:
        status = "invalid"
    else:
        status = "incomplete" if unrouted or statuses != {"complete"} else "complete"
    first = done[0][1]
    return dataclasses.replace(
        first, status=status,
        placements=[p for _, r in done for p in r.placements],
        routes=[x for _, r in done for x in r.routes],
        removed_copper=[x for _, r in done for x in r.removed_copper]
        + (stray_unlocked if remove_stray else []),
        unrouted=[m.Unrouted(net, reason) for net, reason in sorted(unrouted.items())],
        diagnostics=diagnostics)
