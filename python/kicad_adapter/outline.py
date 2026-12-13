"""Assemble closed polygons from board-edge (or courtyard) graphics. KiCad-independent.

Input items are plain tuples so this module is unit-testable without KiCad:

    ("line",   (x1, y1), (x2, y2))
    ("arc",    (sx, sy), (mx, my), (ex, ey))     start, a point on the arc, end
    ("rect",   (x1, y1), (x2, y2))
    ("circle", (cx, cy), (px, py))               centre, a point on the circle
    ("poly",   [(x, y), ...])
    ("bezier", start, control1, control2, end)   cubic curve

Arcs and circles are replaced by chords no more than ``MAX_SAGITTA`` nm from the true curve.
"""

from __future__ import annotations

import math
from typing import List, Sequence, Tuple

Pt = Tuple[int, int]
MAX_SAGITTA = 10_000  # 10 um chord error
JOIN_TOL = 10_000  # endpoints closer than 10 um count as joined: such gaps are invisible in KiCad


class OutlineError(ValueError):
    """The graphics do not form a usable closed outline."""


def area2(poly: Sequence[Pt]) -> int:
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(poly, list(poly[1:]) + [poly[0]]))


def arc_points(start: Pt, mid: Pt, end: Pt) -> List[Pt]:
    """Polyline from start to end through mid, including both endpoints."""
    ax, ay = start
    bx, by = mid
    cx, cy = end
    d = 2 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by))
    if d == 0:  # collinear: a straight segment
        return [start, end]
    ux = ((ax**2 + ay**2) * (by - cy) + (bx**2 + by**2) * (cy - ay) + (cx**2 + cy**2) * (ay - by)) / d
    uy = ((ax**2 + ay**2) * (cx - bx) + (bx**2 + by**2) * (ax - cx) + (cx**2 + cy**2) * (bx - ax)) / d
    r = math.hypot(ax - ux, ay - uy)
    a0 = math.atan2(ay - uy, ax - ux)
    am = math.atan2(by - uy, bx - ux)
    a1 = math.atan2(cy - uy, cx - ux)
    tau = 2 * math.pi

    def ccw(x: float, y: float) -> float:
        return (y - x) % tau

    # Sweep direction is the one that passes through the mid point.
    sweep = ccw(a0, a1) if ccw(a0, am) <= ccw(a0, a1) else -ccw(a1, a0)
    step = 2 * math.acos(max(0.0, 1 - MAX_SAGITTA / r)) if r > MAX_SAGITTA else math.pi / 2
    n = max(2, math.ceil(abs(sweep) / step))
    pts = [start]
    for i in range(1, n):
        a = a0 + sweep * i / n
        pts.append((round(ux + r * math.cos(a)), round(uy + r * math.sin(a))))
    pts.append(end)
    return pts


def circle_points(center: Pt, on_circle: Pt) -> List[Pt]:
    r = math.hypot(on_circle[0] - center[0], on_circle[1] - center[1])
    step = 2 * math.acos(max(0.0, 1 - MAX_SAGITTA / r)) if r > MAX_SAGITTA else math.pi / 4
    n = max(8, math.ceil(2 * math.pi / step))
    return [
        (round(center[0] + r * math.cos(2 * math.pi * i / n)),
         round(center[1] + r * math.sin(2 * math.pi * i / n)))
        for i in range(n)
    ]


def bezier_points(p0: Pt, p1: Pt, p2: Pt, p3: Pt) -> List[Pt]:
    """Polyline along a cubic Bezier curve, including both endpoints."""
    # Enough pieces for MAX_SAGITTA, from the bound on the curve's second derivative.
    bend = max(math.hypot(a[0] - 2 * b[0] + c[0], a[1] - 2 * b[1] + c[1])
               for a, b, c in ((p0, p1, p2), (p1, p2, p3)))
    n = max(1, math.ceil(math.sqrt(0.75 * bend / MAX_SAGITTA)))
    pts = [p0]
    for i in range(1, n):
        t = i / n
        w = ((1 - t) ** 3, 3 * t * (1 - t) ** 2, 3 * t * t * (1 - t), t**3)
        pts.append((round(sum(k * p[0] for k, p in zip(w, (p0, p1, p2, p3)))),
                    round(sum(k * p[1] for k, p in zip(w, (p0, p1, p2, p3))))))
    pts.append(p3)
    return pts


def item_path(item: tuple) -> List[Pt]:
    """The line one item draws, as a polyline (closed shapes repeat their first point)."""
    kind = item[0]
    if kind == "line":
        return [item[1], item[2]]
    if kind == "arc":
        return arc_points(item[1], item[2], item[3])
    if kind == "bezier":
        return bezier_points(*item[1:5])
    if kind == "rect":
        (x1, y1), (x2, y2) = item[1], item[2]
        return [(x1, y1), (x2, y1), (x2, y2), (x1, y2), (x1, y1)]
    pts = circle_points(item[1], item[2]) if kind == "circle" else list(item[1])
    return pts + pts[:1]


def stroke_quad(a: Pt, b: Pt, half: int) -> List[Pt]:
    """Rectangle covering everything within ``half`` of the segment (square ends)."""
    dx, dy = b[0] - a[0], b[1] - a[1]
    length = math.hypot(dx, dy)
    ux, uy = (dx / length, dy / length) if length else (1.0, 0.0)
    corners = ((a, -ux - uy, -uy + ux), (b, ux - uy, uy + ux),
               (b, ux + uy, uy - ux), (a, -ux + uy, -uy - ux))
    return [(round(p[0] + half * x), round(p[1] + half * y)) for p, x, y in corners]


def contains(polygon: Sequence[Pt], point: Pt) -> bool:
    """``point`` lies inside ``polygon`` (even-odd rule; the boundary may count either way)."""
    x, y = point
    inside = False
    for (ax, ay), (bx, by) in zip(polygon, list(polygon[1:]) + [polygon[0]]):
        if (ay > y) != (by > y) and x < ax + (y - ay) * (bx - ax) / (by - ay):
            inside = not inside
    return inside


def _mm(p: Pt) -> str:
    return f"({p[0] / 1e6:.3f}, {p[1] / 1e6:.3f}) mm"


def _near(a: Pt, b: Pt) -> bool:
    return abs(a[0] - b[0]) <= JOIN_TOL and abs(a[1] - b[1]) <= JOIN_TOL


def assemble_loops(items: Sequence[tuple]) -> List[List[Pt]]:
    """Return every closed loop that the items form. Raises ``OutlineError`` if any item chain
    is left open (an open outline is a real defect, so it is never silently dropped)."""
    loops: List[List[Pt]] = []
    chains: List[List[Pt]] = []
    for it in items:
        kind = it[0]
        if kind == "line":
            chains.append([it[1], it[2]])
        elif kind == "arc":
            chains.append(arc_points(it[1], it[2], it[3]))
        elif kind == "bezier":
            chains.append(bezier_points(*it[1:5]))
        elif kind == "rect":
            (x1, y1), (x2, y2) = it[1], it[2]
            loops.append([(x1, y1), (x2, y1), (x2, y2), (x1, y2)])
        elif kind == "circle":
            loops.append(circle_points(it[1], it[2]))
        elif kind == "poly":
            loops.append(list(it[1]))
        else:
            raise OutlineError(f"unsupported outline item '{kind}'")

    while chains:
        chain = chains.pop()
        progress = True
        while progress and not _near(chain[0], chain[-1]):
            progress = False
            for i, other in enumerate(chains):
                if _near(chain[-1], other[0]):
                    chain.extend(other[1:])
                elif _near(chain[-1], other[-1]):
                    chain.extend(reversed(other[:-1]))
                elif _near(chain[0], other[-1]):
                    chain[:0] = other[:-1]
                elif _near(chain[0], other[0]):
                    chain[:0] = list(reversed(other[1:]))
                else:
                    continue
                chains.pop(i)
                progress = True
                break
        if not _near(chain[0], chain[-1]):
            raise OutlineError("open outline: there is a gap between "
                               f"{_mm(chain[0])} and {_mm(chain[-1])}")
        loops.append(chain[:-1])
    return [lp for lp in loops if len(lp) >= 3]


def split_outline(items: Sequence[tuple]) -> Tuple[List[Pt], List[List[Pt]]]:
    """(outer boundary, inner cut-outs). The outer boundary is the largest loop by area."""
    loops = assemble_loops(items)
    if not loops:
        raise OutlineError("no closed loop found")
    loops.sort(key=lambda lp: abs(area2(lp)), reverse=True)
    return loops[0], loops[1:]


def reading_order(outlines: Sequence[Sequence[Pt]]) -> List[int]:
    """Indices of ``outlines`` as one reads them on screen: row by row from the top, each row
    from left to right. Boards whose tops are within half a board height share a row."""
    boxes = [(min(x for x, _ in o), min(y for _, y in o), max(y for _, y in o)) for o in outlines]
    rows: List[List[int]] = []
    for i in sorted(range(len(boxes)), key=lambda i: boxes[i][1]):
        for row in rows:
            top, height = boxes[row[0]][1], boxes[row[0]][2] - boxes[row[0]][1]
            if boxes[i][1] - top < height / 2:
                row.append(i)
                break
        else:
            rows.append([i])
    return [i for row in rows for i in sorted(row, key=lambda i: boxes[i][0])]
