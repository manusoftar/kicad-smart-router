import pytest

import pcb_optimizer as po

pytestmark = pytest.mark.kicad


def test_extracts_a_real_board_and_engine_accepts_it(session):
    from kicad_adapter.extract import extract_design

    ex = extract_design(session.board)
    d = ex.design
    assert len(d.footprints) == 114
    assert len(d.board.layers) == 2 and d.board.layers[0].name == "F.Cu"
    assert len(d.board.outline) >= 4
    assert d.constraints.min_clearance >= 200_000
    # The real engine validates the extracted design (a structural check on real data).
    assert d.constraints.track_width >= d.constraints.min_track_width
    sol = po.Optimizer(po.Config(routing=False)).optimize(d)
    assert sol.status == "incomplete"
    assert len(sol.placements) == 114


def test_report_lists_what_is_not_modelled(session):
    from kicad_adapter.extract import extract_design

    ex = extract_design(session.board)
    # The demo board has 4 rule areas (multichannel placement areas) and one GND copper pour.
    assert ex.report.unsupported.get("rule_area", 0) == 4
    assert ex.report.unsupported.get("zone", 0) == 1
    assert not ex.report.lossless
    assert any("rule area" in w for w in ex.report.warnings)
    assert any("copper zone" in w for w in ex.report.warnings)


def test_every_pad_has_a_local_position_and_polygon(session):
    from kicad_adapter.extract import extract_design

    d = extract_design(session.board).design
    pads = [p for f in d.footprints for p in f.pads]
    assert len(pads) >= 300
    assert all(p.shape.kind in ("polygon", "circle") for p in pads)
    assert any(p.net for p in pads) and any(p.drill for p in pads)


def test_every_footprint_has_its_library_name(session):
    from kicad_adapter.extract import extract_design

    ex = extract_design(session.board)
    assert len(ex.footprint_names) == len(ex.design.footprints)
    assert ex.footprint_names[ex.design.footprints[0].id].count(":") == 1
