"""KiCad-independent unit tests for the adapter's geometry helpers."""

import math

import pytest

from kicad_adapter.outline import OutlineError, arc_points, assemble_loops, split_outline
from kicad_adapter.transform import board_to_local, local_to_board


def test_quarter_rotations_are_exact_and_follow_kicad_convention():
    # +90 deg is counter-clockwise on screen with Y down: local +x maps to board -y.
    assert local_to_board(10, 0, (100, 100), 90, back=False) == (100, 90)
    assert local_to_board(10, 0, (100, 100), 180, back=False) == (90, 100)
    assert local_to_board(10, 0, (100, 100), 270, back=False) == (100, 110)
    assert local_to_board(10, 4, (0, 0), 0, back=True) == (10, -4)  # back side mirrors Y


@pytest.mark.parametrize("deg", [0, 90, 180, 270, 45, 33.5, -90, 725])
@pytest.mark.parametrize("back", [False, True])
def test_transform_roundtrip(deg, back):
    for lx, ly in [(0, 0), (1_234_567, -765_432), (-3_000_000, 2_000_000)]:
        b = local_to_board(lx, ly, (50_000_000, 20_000_000), deg, back)
        lx2, ly2 = board_to_local(*b, (50_000_000, 20_000_000), deg, back)
        assert abs(lx2 - lx) <= 2 and abs(ly2 - ly) <= 2


MM = 1_000_000


def test_rectangle_from_four_unordered_segments():
    s = [("line", (10 * MM, 0), (10 * MM, 10 * MM)), ("line", (0, 0), (10 * MM, 0)),
         ("line", (0, 10 * MM), (0, 0)), ("line", (10 * MM, 10 * MM), (0, 10 * MM))]
    (loop,) = assemble_loops(s)
    assert sorted(loop) == [(0, 0), (0, 10 * MM), (10 * MM, 0), (10 * MM, 10 * MM)]


def test_reversed_segment_directions_still_join():
    s = [("line", (0, 0), (10 * MM, 0)), ("line", (10 * MM, 10 * MM), (10 * MM, 0)),
         ("line", (10 * MM, 10 * MM), (0, 10 * MM)), ("line", (0, 0), (0, 10 * MM))]
    assert len(assemble_loops(s)[0]) == 4


def test_open_outline_is_an_error_not_a_guess():
    with pytest.raises(OutlineError, match="open outline"):
        assemble_loops([("line", (0, 0), (10 * MM, 0)), ("line", (10 * MM, 0), (10 * MM, 10 * MM))])


def test_gap_larger_than_tolerance_does_not_join():
    gap = 50_000  # 50 um, beyond the 10 um tolerance
    s = [("line", (0, 0), (10 * MM, 0)), ("line", (10 * MM + gap, 0), (10 * MM, 10 * MM)),
         ("line", (10 * MM, 10 * MM), (0, 0))]
    with pytest.raises(OutlineError):
        assemble_loops(s)


def test_outer_is_largest_and_inner_loops_are_returned_separately():
    big = ("rect", (0, 0), (100_000_000, 100_000_000))
    hole = ("rect", (10_000_000, 10_000_000), (20_000_000, 20_000_000))
    outer, inner = split_outline([hole, big])
    assert max(p[0] for p in outer) == 100_000_000
    assert len(inner) == 1


def test_arc_chord_error_is_bounded_and_endpoints_exact():
    r = 5_000_000
    start, mid, end = (r, 0), (0, r), (-r, 0)  # half circle through the top
    pts = arc_points(start, mid, end)
    assert pts[0] == start and pts[-1] == end
    for p in pts:
        assert abs(math.hypot(*p) - r) <= 10_000
    # every chord midpoint stays within the sagitta budget of the true circle
    for a, b in zip(pts, pts[1:]):
        m = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2)
        assert r - math.hypot(*m) <= 10_001


def test_arc_sweeps_the_side_that_contains_the_mid_point():
    r = 1_000_000
    pts = arc_points((r, 0), (0, -r), (-r, 0))  # the other half
    assert all(p[1] <= 1 for p in pts)
    assert min(p[1] for p in pts) < -r * 0.99


def test_rounded_rectangle_closes_with_arcs():
    r = 2_000_000
    s = [
        ("line", (r, 0), (20_000_000 - r, 0)),
        ("arc", (20_000_000 - r, 0), (20_000_000 - r + 1_414_213, r - 1_414_213), (20_000_000, r)),
        ("line", (20_000_000, r), (20_000_000, 10_000_000 - r)),
        ("arc", (20_000_000, 10_000_000 - r), (20_000_000 - r + 1_414_213, 10_000_000 - r + 1_414_213),
         (20_000_000 - r, 10_000_000)),
        ("line", (20_000_000 - r, 10_000_000), (r, 10_000_000)),
        ("arc", (r, 10_000_000), (r - 1_414_213, 10_000_000 - r + 1_414_213), (0, 10_000_000 - r)),
        ("line", (0, 10_000_000 - r), (0, r)),
        ("arc", (0, r), (r - 1_414_213, r - 1_414_213), (r, 0)),
    ]
    outer, inner = split_outline(s)
    assert inner == [] and len(outer) > 8


def test_drc_gate_depends_on_what_the_result_declares():
    from kicad_adapter.drc import DrcReport

    before = DrcReport({"clearance": 1}, 10, {"clearance": 1})
    after = DrcReport({"clearance": 1, "silk_overlap": 5, "starved_thermal": 2}, 30,
                      {"clearance": 1, "starved_thermal": 2})
    assert after.regressions_vs(before, errors_only=True, unrouted_expected=True) == {}
    assert after.regressions_vs(before, errors_only=True) == {
        "starved_thermal": 2, "unconnected": 20}
    assert after.regressions_vs(before) == {
        "silk_overlap": 5, "starved_thermal": 2, "unconnected": 20}
    shorted = DrcReport({"clearance": 3}, 10, {"clearance": 3})
    assert shorted.regressions_vs(before, errors_only=True, unrouted_expected=True) == {
        "clearance": 2}


def test_outline_accepts_bezier_curves_and_invisible_gaps():
    from kicad_adapter.outline import split_outline

    mm = 1_000_000
    items = [
        ("line", (0, 0), (20 * mm, 0)),
        # Starts 5 um away from where the previous edge ends.
        ("line", (20 * mm + 5_000, 0), (20 * mm, 10 * mm)),
        ("bezier", (20 * mm, 10 * mm), (15 * mm, 15 * mm), (5 * mm, 15 * mm), (0, 10 * mm)),
        ("line", (0, 10 * mm), (0, 0)),
    ]
    outer, inner = split_outline(items)
    assert inner == []
    assert max(y for _, y in outer) == pytest.approx(13.75 * mm, abs=20_000)


def test_outline_gap_is_reported_in_millimetres():
    from kicad_adapter.outline import OutlineError, split_outline

    mm = 1_000_000
    with pytest.raises(OutlineError, match=r"gap between .*mm"):
        split_outline([("line", (0, 0), (10 * mm, 0)), ("line", (10 * mm, 0), (10 * mm, 10 * mm))])


def test_unfilled_drawing_blocks_its_line_not_its_inside():
    from kicad_adapter.outline import item_path, stroke_quad

    mm = 1_000_000
    path = item_path(("rect", (0, 0), (20 * mm, 10 * mm)))
    assert len(path) == 5 and path[0] == path[-1]
    quads = [stroke_quad(a, b, mm // 2) for a, b in zip(path, path[1:])]
    assert set(quads[0]) == {(-mm // 2, -mm // 2), (20 * mm + mm // 2, -mm // 2),
                             (20 * mm + mm // 2, mm // 2), (-mm // 2, mm // 2)}
    # The middle of the rectangle is in none of the strips.
    assert not any(min(x for x, _ in q) < 10 * mm < max(x for x, _ in q)
                   and min(y for _, y in q) < 5 * mm < max(y for _, y in q) for q in quads)


def test_contains_tells_a_hole_from_a_second_board():
    from kicad_adapter.outline import contains

    square = [(0, 0), (100, 0), (100, 100), (0, 100)]
    assert contains(square, (50, 50))
    assert not contains(square, (150, 50))


def test_boards_are_numbered_as_they_are_read_on_screen():
    from kicad_adapter.outline import reading_order

    def box(x, y, size=100):
        return [(x, y), (x + size, y), (x + size, y + size), (x, y + size)]

    # file order: bottom-right, top-left, top-right, bottom-left (tops differ a little in a row)
    outlines = [box(200, 150), box(0, 0), box(200, 10), box(0, 160)]
    assert reading_order(outlines) == [1, 2, 3, 0]
