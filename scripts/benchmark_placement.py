#!/usr/bin/env python3
"""Compare the engine's placement with the designer's on finished KiCad demo boards.

The metric is HPWL (half-perimeter wirelength), the same estimate the engine minimises. It says
nothing about routability or about the engineering rules a designer follows, so a ratio below 1.0
does NOT mean a better board.

Three scenarios per board:
  tune       start from the designer's layout
  scratch    every movable part piled off the board with a random orientation
  scratch+c  same, but connectors, pots and switches stay locked where the designer put them

With ``--route`` it instead routes, with the engine's own router, the designer's placement and the
engine's placements (one seed), and reports unrouted nets and vias.

Usage:  cargo build --release -p pcb-cli && .venv/bin/python scripts/benchmark_placement.py [--route]
Needs KiCad 10 and Xvfb (scripts/setup-kicad-test-env.sh).
"""

from __future__ import annotations

import copy
import os
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(ROOT / "python"), str(ROOT / "python" / "tests_kicad")]

import pcb_optimizer as po
from conftest import DEMO, _seed_config
from kicad_adapter.extract import extract_design
from kicad_adapter.transform import local_to_board
from kipy import KiCad

BOARDS = [
    "sonde xilinx/sonde xilinx",
    "pic_programmer/pic_programmer",
    "complex_hierarchy/complex_hierarchy",
    "stickhub/StickHub",
    "multichannel/multichannel_mixer",
    "interf_u/interf_u",
]
MECHANICAL = re.compile(r"^(J|P|CN|CON|RV|SW|BUS|USB)\d")
SEEDS = (1, 2, 3)
DISPLAY = ":98"


def load(name: str, work: Path):
    """Open a throw-away copy of the board in a hermetic KiCad and extract it."""
    src = DEMO / f"{name}.kicad_pcb"
    proj = work / src.stem
    shutil.copytree(src.parent, proj)
    sock = Path("/tmp/kicad")
    for f in ("api.sock", "api.lock"):
        (sock / f).unlink(missing_ok=True)
    env = dict(os.environ, DISPLAY=DISPLAY, XDG_CONFIG_HOME=str(work / "cfg"),
               XDG_DATA_HOME=str(work / "data"))
    kicad = subprocess.Popen(["pcbnew", str(proj / src.name)], env=env,
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        last = None
        for _ in range(60):
            time.sleep(1)
            try:
                board = KiCad().get_board()
                if board.get_footprints():
                    return extract_design(board).design
            except Exception as e:  # noqa: BLE001  (not ready yet, or a real extraction error)
                last = e
        raise RuntimeError(f"could not read the board: {last}")
    finally:
        kicad.terminate()
        try:
            kicad.wait(10)
        except subprocess.TimeoutExpired:
            kicad.kill()
            kicad.wait()


def hpwl(design, poses) -> float:
    """Total HPWL in mm for ``poses``: footprint id -> (position, rotation_mdeg)."""
    nets: dict = {}
    for f in design.footprints:
        pos, rot = poses[f.id]
        for p in f.pads:
            if p.net:
                nets.setdefault(p.net, []).append(local_to_board(
                    p.offset.x, p.offset.y, (pos.x, pos.y), rot / 1000, f.side == "back"))
    return sum(max(x for x, _ in v) - min(x for x, _ in v)
               + max(y for _, y in v) - min(y for _, y in v)
               for v in nets.values() if len(v) > 1) / 1e6


def scramble(design, seed: int, lock_mechanical: bool):
    d = copy.deepcopy(design)
    rng = random.Random(seed)
    far = po.Point(min(p.x for p in d.board.outline) - 500 * po.MM,
                   min(p.y for p in d.board.outline) - 500 * po.MM)
    for f in d.footprints:
        if f.locked or all(p.net is None for p in f.pads):
            continue  # the engine never moves these; piling them would only block nothing
        if lock_mechanical and MECHANICAL.match(f.reference):
            f.locked = True
            continue
        f.position = far
        f.rotation_mdeg = (f.rotation_mdeg + rng.choice((0, 90_000, 180_000, 270_000))) % 360_000
    return d


def run(design, human_mm: float, seed: int):
    config = po.Config(seed=seed, deterministic=True, routing=False)
    sol = po.Optimizer(config).optimize(design)
    notes = " ".join(sol.diagnostics)
    if sol.status == "invalid" or "no legal position" in notes:
        return None, notes
    poses = {p.footprint: (p.position, p.rotation_mdeg) for p in sol.placements}
    return hpwl(design, poses) / human_mm, notes


def cell(results) -> str:
    ok = [r for r, _ in results if r is not None]
    if not ok:
        return "FAILED"
    failed = len(results) - len(ok)
    return f"{statistics.mean(ok):.2f}" + (f" ({failed} fail)" if failed else "")


def routed(design, placement: bool) -> str:
    """``unrouted/total nets, vias, seconds`` after (optionally placing and) routing."""
    pins: dict = {}
    for f in design.footprints:
        for p in f.pads:
            if p.net:
                pins[p.net] = pins.get(p.net, 0) + 1
    total = sum(1 for n in pins.values() if n > 1)
    started = time.time()
    sol = po.Optimizer(po.Config(seed=1, deterministic=True, placement=placement)).optimize(design)
    if sol.status == "invalid":
        return "INVALID"
    if placement and "no legal position" in " ".join(sol.diagnostics):
        return "no place"
    vias = sum(len(r["vias"]) for r in sol.routes)
    return f"{len(sol.unrouted)}/{total} {vias}v {time.time() - started:.0f}s"


def main() -> int:
    engine = ROOT / "target" / "release" / "pcb-engine-cli"
    if not engine.exists():
        print("build the engine first: cargo build --release -p pcb-cli", file=sys.stderr)
        return 2
    os.environ.setdefault("PCB_ENGINE_PATH", str(engine))
    route = "--route" in sys.argv[1:]
    if route:
        print(f"{'board':20} {'designer':>18} {'tune':>18} {'scratch+c':>18}"
              "   (unrouted/nets, vias, time)")
    else:
        print(f"{'board':20} {'parts':>5} {'human mm':>9} {'moved*':>6} {'tune':>13} "
              f"{'scratch':>13} {'scratch+c':>13}   (ratio engine/human, mean of {len(SEEDS)} seeds)")
    with tempfile.TemporaryDirectory(prefix="ksr-bench-") as tmp:
        work = Path(tmp)
        _seed_config(work / "cfg")
        xvfb = subprocess.Popen(["Xvfb", DISPLAY, "-screen", "0", "1600x1000x24"],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(1.5)
        try:
            for name in BOARDS:
                short = name.split("/")[-1][:20]
                try:
                    d = load(name, work)
                    if route:
                        print(f"{short:20} {routed(d, False):>18} {routed(d, True):>18} "
                              f"{routed(scramble(d, 1, True), True):>18}", flush=True)
                        continue
                    human = hpwl(d, {f.id: (f.position, f.rotation_mdeg) for f in d.footprints})
                    tune = [run(d, human, s) for s in SEEDS]
                    free = [run(scramble(d, s, False), human, s) for s in SEEDS]
                    held = [run(scramble(d, s, True), human, s) for s in SEEDS]
                except Exception as e:  # noqa: BLE001  (report and carry on with the other boards)
                    print(f"{short:20} ERROR: {type(e).__name__}: {e}"[:200])
                    continue
                m = re.search(r"(\d+) footprint\(s\) were in an illegal", tune[0][1])
                print(f"{short:20} {len(d.footprints):5} {human:9.0f} {m.group(1) if m else 0:>6} "
                      f"{cell(tune):>13} {cell(free):>13} {cell(held):>13}", flush=True)
        finally:
            xvfb.terminate()
    if not route:
        print("* footprints of the designer's own layout that the engine's rules call illegal")
    return 0


if __name__ == "__main__":
    sys.exit(main())
