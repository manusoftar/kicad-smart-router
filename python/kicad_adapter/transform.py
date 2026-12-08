"""Footprint-local <-> board coordinate transforms, using KiCad's conventions.

Convention (also the one the engine must use): KiCad's Y axis points down and a positive
orientation is counter-clockwise on screen. A footprint's pads are stored relative to the
footprint origin "at rotation 0 on the front side". For a footprint on the back side the local
Y axis is mirrored first (KiCad flips top-to-bottom), then the orientation rotation is applied::

    board = pos + Rot(Mirror_y_if_back(local), orientation)

Verified against KiCad 10.0.8 in ``tests_kicad`` (rotate and flip a real footprint and compare
KiCad's pad positions with the prediction, to within 5 nm). An early version of this module
mirrored X instead; that was wrong by ~20 mm and was caught by exactly that test.
Quarter-turn rotations use exact integer maths.
"""

from __future__ import annotations

import math
from typing import Tuple

Pt = Tuple[int, int]


def rotate(dx: int, dy: int, deg: float) -> Pt:
    """KiCad's RotatePoint: positive angle = counter-clockwise on screen (Y down)."""
    q = deg % 360.0
    if q == 0.0:
        return dx, dy
    if q == 90.0:
        return dy, -dx
    if q == 180.0:
        return -dx, -dy
    if q == 270.0:
        return -dy, dx
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return round(dx * c + dy * s), round(-dx * s + dy * c)


def local_to_board(lx: int, ly: int, origin: Pt, deg: float, back: bool) -> Pt:
    if back:
        ly = -ly
    x, y = rotate(lx, ly, deg)
    return origin[0] + x, origin[1] + y


def board_to_local(bx: int, by: int, origin: Pt, deg: float, back: bool) -> Pt:
    x, y = rotate(bx - origin[0], by - origin[1], -deg)
    return x, (-y if back else y)
