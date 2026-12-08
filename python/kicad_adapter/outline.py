"""Assemble closed polygons from board-edge (or courtyard) graphics. KiCad-independent.

Input items are plain tuples so this module is unit-testable without KiCad:

    ("line",   (x1, y1), (x2, y2))
    ("arc",    (sx, sy), (mx, my), (ex, ey))     start, a point on the arc, end
    ("rect",   (x1, y1), (x2, y2))
    ("circle", (cx, cy), (px, py))               centre, a point on the circle
    ("poly",   [(x, y), ...])

Arcs and circles are replaced by chords no more than ``MAX_SAGITTA`` nm from the true curve.
"""

from __future__ import annotations

import math
from typing import List, Sequence, Tuple

Pt = Tuple[int, int]
MAX_SAGITTA = 10_000  # 10 um chord error
JOIN_TOL = 1_000  # endpoints closer than 1 um count as joined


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
            raise OutlineError(f"open outline chain starting at {chain[0]} ending at {chain[-1]}")
        loops.append(chain[:-1])
    return [lp for lp in loops if len(lp) >= 3]


def split_outline(items: Sequence[tuple]) -> Tuple[List[Pt], List[List[Pt]]]:
    """(outer boundary, inner cut-outs). The outer boundary is the largest loop by area."""
    loops = assemble_loops(items)
    if not loops:
        raise OutlineError("no closed loop found")
    loops.sort(key=lambda lp: abs(area2(lp)), reverse=True)
    return loops[0], loops[1:]
