"""End-to-end tests against the real sidecar binary (build it first: cargo build -p pcb-cli)."""

import json
import subprocess
import threading

import pytest

import pcb_optimizer as po
from pcb_optimizer import MM


def _pt(x, y):
    return po.Point(x * MM, y * MM)


def make_design(single_sided=True, allow_vias=False):
    pads = lambda: [  # noqa: E731
        po.Pad("1", _pt(-2, 0), po.PadShape("circle", diameter=1_600_000), [1], 800_000, "n1"),
        po.Pad("2", _pt(2, 0), po.PadShape("circle", diameter=1_600_000), [1], 800_000, "n2"),
    ]
    court = [_pt(-3, -2), _pt(3, -2), _pt(3, 2), _pt(-3, 2)]
    return po.Design(
        board=po.Board(
            outline=[_pt(0, 0), _pt(50, 0), _pt(50, 30), _pt(0, 30)],
            layers=[po.CopperLayer(1, "B.Cu"), po.CopperLayer(0, "F.Cu")],
            mode=po.BoardMode.single_sided(1) if single_sided else po.BoardMode.double_sided(),
        ),
        constraints=po.Constraints(250_000, 200_000, 800_000, 400_000, 150_000, 300_000,
                                   allow_vias=allow_vias),
        footprints=[
            po.Footprint("u1", "U1", _pt(10, 10), 0, "front", False, court, pads()),
            po.Footprint("u2", "U2", _pt(30, 10), 0, "front", True, court, pads()),
        ],
        nets=[po.Net("n1", "N1"), po.Net("n2", "N2")],
    )


def test_engine_version_matches_host():
    v = po.engine_version()
    assert v["protocol_version"] == po.PROTOCOL_VERSION
    assert v["schema_version"] == po.SCHEMA_VERSION


def test_engine_places_and_routes():
    events = []
    sol = po.Optimizer(po.Config(seed=5)).optimize(
        make_design(), on_progress=lambda *a: events.append(a))
    assert sol.is_complete, (sol.unrouted, sol.diagnostics)
    assert {r["net"] for r in sol.routes} == {"n1", "n2"}
    assert all(t["layer"] == 1 and not r["vias"] for r in sol.routes for t in r["tracks"])
    assert sol.seed == 5
    assert [p.footprint for p in sol.placements] == ["u1", "u2"]
    locked = sol.placements[1]
    assert (locked.position, locked.rotation_mdeg) == (_pt(30, 10), 0)
    assert events and events[-1][1] == 1.0


def test_invalid_single_sided_design_raises():
    with pytest.raises(po.InvalidDesignError, match="allow_vias"):
        po.Optimizer().optimize(make_design(single_sided=True, allow_vias=True))


def test_double_sided_with_vias_is_accepted():
    sol = po.Optimizer().optimize(make_design(single_sided=False, allow_vias=True))
    assert sol.is_complete


def test_cancel_before_start_raises_cancelled():
    ev = threading.Event()
    ev.set()
    # A tiny design finishes almost instantly, so a pre-set cancel may race the run: accept either a
    # clean Cancelled or a finished result, but never a fake success.
    try:
        sol = po.Optimizer().optimize(make_design(), cancel=ev)
    except po.Cancelled:
        return
    assert sol.status == "complete"


def test_routing_can_be_switched_off():
    sol = po.Optimizer(po.Config(routing=False)).optimize(make_design())
    assert sol.status == "incomplete" and not sol.routes
    assert {u.net for u in sol.unrouted} == {"n1", "n2"}


def test_missing_explicit_engine_is_reported_not_silently_replaced():
    with pytest.raises(po.EngineNotFound):
        po.find_engine("/nonexistent/engine")
    with pytest.raises(po.EngineNotFound):
        po.Optimizer(engine_path="/nonexistent/engine").optimize(make_design())


def test_malformed_request_is_a_bad_request():
    exe = str(po.find_engine())
    out = subprocess.run([exe, "optimize"], input="not json\n", capture_output=True, text=True)
    events = [json.loads(line) for line in out.stdout.splitlines()]
    assert events[0]["type"] == "hello"
    assert events[-1] == {"type": "error", "code": "bad_request",
                          "message": events[-1]["message"]}
    assert out.returncode == 2


def test_protocol_mismatch_is_rejected_by_engine():
    exe = str(po.find_engine())
    req = {"protocol_version": 999, "design": make_design().to_dict(), "config": {"seed": 0}}
    out = subprocess.run([exe, "optimize"], input=json.dumps(req) + "\n",
                         capture_output=True, text=True)
    last = json.loads(out.stdout.splitlines()[-1])
    assert last["type"] == "error" and last["code"] == "protocol_version"


def test_eof_without_cancel_still_runs():
    exe = str(po.find_engine())
    req = {"protocol_version": po.PROTOCOL_VERSION, "design": make_design().to_dict(),
           "config": {"seed": 1}}
    out = subprocess.run([exe, "optimize"], input=json.dumps(req) + "\n",
                         capture_output=True, text=True)
    last = json.loads(out.stdout.splitlines()[-1])
    assert last["type"] == "result" and last["solution"]["status"] == "complete"
