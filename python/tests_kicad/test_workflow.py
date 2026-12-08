"""What the toolbar button does, minus the window, against a real KiCad."""

import time

import pytest

pytestmark = pytest.mark.kicad


def test_plan_describe_apply_and_undo(session, tmp_path):
    from kicad_adapter.apply import apply_solution
    from kicad_adapter.snapshot import BoardSnapshot
    from kicad_adapter.workflow import Options, describe, find_kicad_cli, make_plan

    before = BoardSnapshot.take(session.board).digest()
    stages = []
    plan = make_plan(session.board, Options(placement=False),
                     on_progress=lambda stage, *_: stages.append(stage))
    assert BoardSnapshot.take(session.board).digest() == before, "planning changes nothing"
    assert plan.can_apply and "route" in stages
    text = describe(plan)
    assert "If applied:" in text and "track(s)" in text
    assert find_kicad_cli(session.kicad)

    apply_solution(session.kicad, session.board, plan.extraction, plan.solution,
                   confirm=lambda _s: True, backup_dir=tmp_path)
    assert BoardSnapshot.take(session.board).digest() != before
    session.kicad.run_action("common.Interactive.undo")
    time.sleep(0.5)
    assert BoardSnapshot.take(session.board).digest() == before


def test_nothing_to_do_is_refused(session):
    from kicad_adapter.workflow import Options, make_plan

    with pytest.raises(ValueError, match="placement, routing"):
        make_plan(session.board, Options(placement=False, routing=False))
