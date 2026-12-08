"""The coordinate convention in kicad_adapter.transform must match what KiCad really does."""

import time

import pytest
from kipy.geometry import Angle

from kicad_adapter.transform import board_to_local, local_to_board

pytestmark = pytest.mark.kicad
TOL = 5  # nm


def _pad_positions(board, fp_id):
    fp = next(f for f in board.get_footprints() if f.id.value == fp_id)
    return {p.id.value: (int(p.position.x), int(p.position.y)) for p in fp.definition.pads}, fp


def _check(board, fp_id, local, origin, deg, back):
    now, _ = _pad_positions(board, fp_id)
    worst = 0
    for pid, (lx, ly) in local.items():
        bx, by = local_to_board(lx, ly, origin, deg, back)
        worst = max(worst, abs(bx - now[pid][0]), abs(by - now[pid][1]))
    return worst


def test_rotation_and_flip_match_kicad(session):
    board = session.board
    fp = next(f for f in board.get_footprints() if len(f.definition.pads) >= 4 and not f.locked)
    fp_id = fp.id.value
    origin = (int(fp.position.x), int(fp.position.y))
    back = int(fp.layer) == 34
    local = {}
    for p in fp.definition.pads:
        local[p.id.value] = board_to_local(int(p.position.x), int(p.position.y), origin,
                                           fp.orientation.degrees, back)
    # identity: reconstructing the current state must reproduce KiCad's positions
    assert _check(board, fp_id, local, origin, fp.orientation.degrees, back) <= TOL

    for new_deg in (0.0, 90.0, 180.0, 270.0, 45.0):
        fp = next(f for f in board.get_footprints() if f.id.value == fp_id)
        fp.orientation = Angle.from_degrees(new_deg)
        board.update_items(fp)
        time.sleep(0.2)
        assert _check(board, fp_id, local, origin, new_deg, back) <= TOL, f"rotation {new_deg}"

    # flipping to the back side: KiCad mirrors the footprint about its own origin
    fp = next(f for f in board.get_footprints() if f.id.value == fp_id)
    board.flip_items([fp])
    time.sleep(0.5)
    fp = next(f for f in board.get_footprints() if f.id.value == fp_id)
    assert int(fp.layer) == 34, "flip did not move the footprint to the back"
    pos_now = (int(fp.position.x), int(fp.position.y))
    # The origin must be unchanged by a flip; the orientation KiCad reports is what we feed back.
    assert pos_now == origin
    worst = _check(board, fp_id, local, origin, fp.orientation.degrees, True)
    assert worst <= TOL, f"back-side transform off by {worst} nm"

    # rotating a footprint that is already on the back side must follow the same formula
    for new_deg in (0.0, 90.0, 180.0, 30.0):
        fp = next(f for f in board.get_footprints() if f.id.value == fp_id)
        fp.orientation = Angle.from_degrees(new_deg)
        board.update_items(fp)
        time.sleep(0.2)
        assert _check(board, fp_id, local, origin, new_deg, True) <= TOL, f"back rotation {new_deg}"
