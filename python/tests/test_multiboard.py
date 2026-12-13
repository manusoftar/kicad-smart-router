"""Two boards side by side in one file."""

import pcb_optimizer as po
from kicad_adapter import multiboard
from pcb_optimizer import MM


def _pt(x, y):
    return po.Point(x * MM, y * MM)


def _board(x):
    return po.Board(outline=[_pt(x, 0), _pt(x + 30, 0), _pt(x + 30, 20), _pt(x, 20)],
                    layers=[po.CopperLayer(1, "B.Cu"), po.CopperLayer(0, "F.Cu")],
                    mode=po.BoardMode.single_sided(1))


def _part(ref, x, y, nets):
    pads = [po.Pad(str(i + 1), _pt(4 * i - 2, 0), po.PadShape("circle", diameter=1_600_000), [1],
                   800_000, net) for i, net in enumerate(nets)]
    court = [_pt(-3, -2), _pt(3, -2), _pt(3, 2), _pt(-3, 2)]
    return po.Footprint(ref.lower(), ref, _pt(x, y), 0, "front", False, court, pads)


def test_each_part_stays_on_its_board_and_shared_nets_are_reported():
    boards = [_board(0), _board(40)]
    design = po.Design(
        board=boards[0],
        constraints=po.Constraints(250_000, 200_000, 800_000, 400_000, 150_000, 300_000),
        footprints=[
            _part("R1", 8, 6, ["a", "gnd"]), _part("R2", 20, 14, ["a", "gnd"]),
            _part("R3", 48, 6, ["b", "gnd"]), _part("R4", 60, 14, ["b", "gnd"]),
            _part("R9", 100, 100, ["a", "b"]),
        ],
        nets=[po.Net(n, n) for n in ("a", "b", "gnd")],
    )
    optimizer = po.Optimizer(po.Config(seed=1))
    solution = multiboard.optimize(design, boards, lambda d, _i: optimizer.optimize(d))

    moved = {p.footprint: p.position for p in solution.placements}
    assert set(moved) == {"r1", "r2", "r3", "r4"}, "the part on no board is not touched"
    assert all(0 < moved[r].x < 30 * MM for r in ("r1", "r2"))
    assert all(40 * MM < moved[r].x < 70 * MM for r in ("r3", "r4"))
    assert solution.status == "incomplete"
    reasons = {u.net: u.reason for u in solution.unrouted}
    assert set(reasons) == {"a", "b", "gnd"}
    assert "board 1" in reasons["gnd"] and "board 2" in reasons["gnd"] and "no board" in reasons["a"]
    # What can be routed inside each board is routed.
    assert sorted(r["net"] for r in solution.routes) == ["a", "b", "gnd", "gnd"]
    assert any("R9" in d for d in solution.diagnostics)


def test_each_net_gets_its_netclass_dimensions():
    from kicad_adapter.extract import ExtractionReport, _nets

    class Class:
        def __init__(self, name, width, clearance):
            self.name, self.track_width, self.clearance = name, width, clearance
            self.via_diameter = self.via_drill = None

    class Board:
        def get_nets(self):
            return [type("Net", (), {"name": n})() for n in ("/+12V", "sig")]

        def get_netclass_for_nets(self, nets):
            return {"/+12V": Class("Power", 1_500_000, 100_000), "sig": Class("Default", None, None)}

    constraints = po.Constraints(200_000, 200_000, 800_000, 400_000, 150_000, 300_000)
    power, signal = _nets(Board(), ["/+12V", "sig"], constraints, ExtractionReport(), {})
    assert (power.netclass, power.track_width) == ("Power", 1_500_000)
    assert power.clearance == 200_000, "never below the board minimum"
    assert signal.track_width is None and signal.clearance is None

    class Small(Board):
        def get_netclass_for_nets(self, nets):
            nc = Class("Default", None, None)
            nc.via_diameter, nc.via_drill = 600_000, 300_000
            return {"sig": nc}

    rules = {"min_via_diameter": 1.5, "min_via_annular_width": 0.3}
    _, signal = _nets(Small(), ["/+12V", "sig"], constraints, ExtractionReport(), rules)
    assert (signal.via_diameter, signal.via_drill) == (1_500_000, 300_000), "board minimum wins"


def test_unlocked_copper_outside_every_board_is_removed_when_routing_only():
    boards = [_board(0), _board(40)]
    far = _pt(300, 300)
    stray = po.Track("a", 1, far, _pt(305, 300), 250_000, locked=False, id="old")
    kept = po.Track("a", 1, far, _pt(305, 300), 250_000, locked=True, id="mine")
    design = po.Design(
        board=boards[0],
        constraints=po.Constraints(250_000, 200_000, 800_000, 400_000, 150_000, 300_000),
        footprints=[_part("R1", 8, 6, ["a", "gnd"]), _part("R2", 20, 14, ["a", "gnd"]),
                    _part("R3", 48, 6, ["b", "gnd"]), _part("R4", 60, 14, ["b", "gnd"])],
        nets=[po.Net(n, n) for n in ("a", "b", "gnd")],
        existing_copper=po.ExistingCopper([stray, kept], []),
    )
    optimizer = po.Optimizer(po.Config(seed=1))

    def run(d, _i):
        return optimizer.optimize(d)

    with_it = multiboard.optimize(design, boards, run, remove_stray=True)
    assert "old" in with_it.removed_copper and "mine" not in with_it.removed_copper
    assert any("outside every board outline" in d for d in with_it.diagnostics)
    without = multiboard.optimize(design, boards, run, remove_stray=False)
    assert "old" not in without.removed_copper


def _copies(count, locked_at=None):
    locked_at = locked_at or {}
    """``count`` boards 40 mm apart with the same two parts, each wired with its own net names."""
    boards, parts, nets, keys, numbers = [], [], [], {}, {}
    for b in range(count):
        ox = 40 * b
        boards.append(_board(ox))
        for role, (x, y) in (("A", (ox + 8, 6)), ("B", (ox + 20, 14))):
            ref = f"R{2 * b + (1 if role == 'A' else 2)}"
            fp = _part(ref, x, y, [f"sig{b}", f"gnd{b}"])
            fp.id = f"fp-{ref}"
            for i, pad in enumerate(fp.pads):
                pad.id = f"{ref}.{i}"
                numbers[pad.id] = str(i + 1)
            if b in locked_at and role == "A":
                fp.locked, fp.position = True, _pt(ox + locked_at[b], 6)
            keys[fp.id] = f"symbol-{role}"
            parts.append(fp)
        nets += [po.Net(f"sig{b}", f"sig{b}"), po.Net(f"gnd{b}", f"gnd{b}")]
    design = po.Design(
        board=boards[0],
        constraints=po.Constraints(250_000, 200_000, 800_000, 400_000, 150_000, 300_000),
        footprints=parts, nets=nets)
    return design, boards, multiboard.Identity(keys, numbers)


def test_identical_boards_are_calculated_once_and_copied():
    design, boards, identity = _copies(3)
    optimizer = po.Optimizer(po.Config(seed=1))
    calls = []

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    solution = multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [0], "only the first board is calculated"
    assert any("exact copy" in d for d in solution.diagnostics)

    at = {p.footprint: p for p in solution.placements}
    for b in (1, 2):
        for role in (1, 2):
            first, copy_ = at[f"fp-R{role}"], at[f"fp-R{2 * b + role}"]
            assert copy_.position.x - first.position.x == 40 * b * MM
            assert copy_.position.y == first.position.y
            assert copy_.rotation_mdeg == first.rotation_mdeg
    nets = {r["net"]: r for r in solution.routes}
    assert set(nets) == {"sig0", "gnd0", "sig1", "gnd1", "sig2", "gnd2"}
    for t0, t1 in zip(nets["sig0"]["tracks"], nets["sig1"]["tracks"]):
        assert t1["net"] == "sig1" and t1["start"]["x"] - t0["start"]["x"] == 40 * MM
        assert t1["start"]["y"] == t0["start"]["y"] and t1["width"] == t0["width"]
    assert solution.status == "complete" and not solution.unrouted


def test_a_locked_part_on_one_board_makes_it_the_master_the_others_follow():
    design, boards, identity = _copies(3, locked_at={2: 14})
    optimizer = po.Optimizer(po.Config(seed=1))
    calls = []

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    solution = multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [2], "the board with the locked part is calculated, the others follow"
    at = {p.footprint: p for p in solution.placements}
    # R1 is free, yet it ends up exactly where the master's locked R5 is, shifted by the distance.
    assert at["fp-R1"].position.x == 14 * MM and at["fp-R3"].position.x == 54 * MM
    assert at["fp-R5"].position.x == 94 * MM


def test_parts_locked_in_different_places_make_boards_calculated_separately():
    design, boards, identity = _copies(3, locked_at={1: 14, 2: 16})
    optimizer = po.Optimizer(po.Config(seed=1))
    calls = []

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    solution = multiboard.optimize(design, boards, run, identity=identity)
    # Board 1 (locked at 14) leads the free board 0; board 2 (locked at 16) cannot follow it.
    assert sorted(calls) == [1, 2]
    notes = [d for d in solution.diagnostics if "not a copy" in d]
    assert len(notes) == 1 and "locked in a different place" in notes[0], notes

    # Without the symbol information nothing is assumed to be a copy.
    calls.clear()
    multiboard.optimize(design, boards, run, identity=None)
    assert calls == [0, 1, 2]


def test_the_report_says_why_alike_boards_are_not_copies():
    design, boards, identity = _copies(2, locked_at={1: 14})
    # Lock the same part on board 0 too, but in another place.
    for f in design.footprints:
        if f.id == "fp-R1":
            f.locked = True
    optimizer = po.Optimizer(po.Config(seed=1))
    solution = multiboard.optimize(design, boards, lambda d, _i: optimizer.optimize(d),
                                   identity=identity)
    notes = [d for d in solution.diagnostics if "not a copy" in d]
    assert len(notes) == 1 and "locked in a different place" in notes[0] and "R" in notes[0]


def test_a_board_that_cannot_be_compared_does_not_break_the_others():
    # Board 0 has parts without a schematic symbol (no description); boards 1 and 2 are copies.
    design, boards, identity = _copies(3)
    for f in design.footprints[:2]:
        identity.symbol_keys.pop(f.id)
    optimizer = po.Optimizer(po.Config(seed=1))
    calls = []

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    multiboard.optimize(design, boards, run, identity=identity)
    assert sorted(calls) == [0, 1]


def test_a_fully_locked_master_with_locked_tracks_is_copied_to_free_boards():
    design, boards, identity = _copies(3, locked_at={2: 14})
    master = [f for f in design.footprints if f.reference in ("R5", "R6")]
    for f in master:
        f.locked = True
    master[1].position = _pt(80 + 20, 14)
    design.existing_copper.tracks.append(
        po.Track("sig2", 1, _pt(88, 6), _pt(100, 14), 250_000, locked=True, id="t-master"))
    optimizer = po.Optimizer(po.Config(seed=1))
    calls = []

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    solution = multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [2]
    assert sum("exact copy" in d for d in solution.diagnostics) == 2
    shifted = [t for r in solution.routes if r["net"] == "sig0" for t in r["tracks"]]
    assert any(t["start"]["x"] == 8 * MM and t["end"]["x"] == 20 * MM for t in shifted)


def test_a_few_nanometres_of_rounding_do_not_stop_boards_being_copies():
    design, boards, identity = _copies(2)
    design.footprints[2].pads[0].offset.x += 3  # a rotated footprint rounds like this
    calls = []
    optimizer = po.Optimizer(po.Config(seed=1))

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [0]


def test_a_really_different_footprint_is_named_with_what_differs():
    design, boards, identity = _copies(2)
    design.footprints[2].pads[0].offset.x += 500_000
    solution = multiboard.optimize(design, boards, lambda d, i: po.Optimizer(
        po.Config(seed=1)).optimize(d), identity=identity)
    note = [d for d in solution.diagnostics if "not a copy" in d]
    assert note and "pad 1 sits at a different x" in note[0], note


def test_same_footprint_name_means_same_part_whatever_the_pad_geometry_reads():
    design, boards, identity = _copies(2)
    for f in design.footprints:
        identity.footprint_names[f.id] = "Lib:Part" if f.reference in ("R1", "R3") else "Lib:Other"
    design.footprints[2].pads[0].offset.x += 500_000  # R3 reads differently, but is R1's footprint
    calls = []
    optimizer = po.Optimizer(po.Config(seed=1))

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [0]


def test_different_footprint_names_are_named_in_the_report():
    design, boards, identity = _copies(2)
    for f in design.footprints:
        identity.footprint_names[f.id] = "Lib:Disc" if f.reference == "R3" else "Lib:Radial"
    solution = multiboard.optimize(design, boards, lambda d, i: po.Optimizer(
        po.Config(seed=1)).optimize(d), identity=identity)
    note = [d for d in solution.diagnostics if "not a copy" in d]
    assert note and "Lib:Radial against Lib:Disc" in note[0] or "Lib:Disc against Lib:Radial" in note[0]


def test_the_reason_is_given_from_the_master_to_the_board_that_cannot_follow_it():
    design, boards, identity = _copies(2, locked_at={1: 14})
    design.existing_copper.tracks.append(
        po.Track("sig0", 1, _pt(8, 6), _pt(20, 14), 250_000, locked=True, id="own"))
    solution = multiboard.optimize(design, boards, lambda d, i: po.Optimizer(
        po.Config(seed=1)).optimize(d), identity=identity)
    note = [d for d in solution.diagnostics if "not a copy" in d]
    assert len(note) == 1 and note[0].startswith("board 1") and "locked tracks" in note[0], note


def test_old_unlocked_tracks_of_a_copy_are_removed_even_if_the_master_had_none():
    design, boards, identity = _copies(2, locked_at={0: 14})
    for f in design.footprints[:2]:
        f.locked = True
    design.existing_copper.tracks.append(
        po.Track("sig1", 1, _pt(48, 6), _pt(60, 14), 250_000, locked=False, id="old-on-copy"))
    solution = multiboard.optimize(design, boards, lambda d, i: po.Optimizer(
        po.Config(seed=1)).optimize(d), remove_stray=True, identity=identity)
    assert any("exact copy" in d for d in solution.diagnostics)
    assert "old-on-copy" in solution.removed_copper


def _with_holes(at):
    """Three copies, each with a mounting hole (no symbol, no net) at ``at[board]`` from its corner."""
    design, boards, identity = _copies(3)
    for b in range(3):
        hole = _part(f"H{b}", 40 * b + at[b][0], at[b][1], [])
        hole.pads = [po.Pad("1", _pt(0, 0), po.PadShape("circle", diameter=3_000_000), [1, 0],
                            2_000_000, None)]
        hole.id = f"fp-H{b}"
        design.footprints.append(hole)
        identity.footprint_names[hole.id] = "MountingHole:MountingHole_2.2mm_M2"
    return design, boards, identity


def test_mounting_holes_without_a_symbol_do_not_stop_boards_being_copies():
    design, boards, identity = _with_holes([(25, 15)] * 3)
    calls = []
    optimizer = po.Optimizer(po.Config(seed=1))

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [0]


def test_holes_on_a_copy_go_where_the_masters_are():
    design, boards, identity = _with_holes([(25, 15), (22, 12), (25, 15)])
    for f in design.footprints:  # board 0 is the master: it is the one with a locked hole
        if f.id == "fp-H0":
            f.locked = True
    calls = []
    optimizer = po.Optimizer(po.Config(seed=1))

    def run(d, i):
        calls.append(i)
        return optimizer.optimize(d)

    solution = multiboard.optimize(design, boards, run, identity=identity)
    assert calls == [0]
    at = {p.footprint: p.position for p in solution.placements}
    assert at["fp-H1"].x == (40 + 25) * MM and at["fp-H1"].y == 15 * MM
    assert at["fp-H2"].x == (80 + 25) * MM
