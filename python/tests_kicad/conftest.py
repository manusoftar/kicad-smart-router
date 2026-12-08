"""Fixtures that start a hermetic KiCad 10 (Xvfb + pcbnew) with a copy of a demo board.

Everything is isolated: XDG config/data point at a temp dir seeded so that KiCad's first-run
wizard never appears (see docs/research/05-spike-results.md), the API server is enabled, and the
board is a throw-away copy. Tests are skipped when KiCad tooling is not installed.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import time
from pathlib import Path

import pytest

DEMO = Path("/usr/share/kicad/demos")
SEED_COMMON = {
    "api": {"enable_server": True},
    # Suppresses the first-run privacy/update pages. It does NOT opt anyone in to anything.
    "do_not_show_again": {"data_collection_prompt": True, "update_check_prompt": True},
}
TABLES = {
    "fp-lib-table": "fp_lib_table",
    "sym-lib-table": "sym_lib_table",
    "design-block-lib-table": "design_block_lib_table",
}


def _need(tool: str) -> str:
    path = shutil.which(tool)
    if not path:
        pytest.skip(f"{tool} not installed (see scripts/setup-kicad-test-env.sh)")
    return path


def _seed_config(cfg: Path) -> None:
    import json

    d = cfg / "kicad" / "10.0"
    d.mkdir(parents=True)
    (d / "kicad_common.json").write_text(json.dumps(SEED_COMMON))
    for name, tag in TABLES.items():
        (d / name).write_text(
            f'({tag}\n\t(version 7)\n\t(lib (name "KiCad") (type "Table") '
            f'(uri "/usr/share/kicad/template/{name}") (options "") '
            '(descr "KiCad Default Libraries"))\n)\n'
        )


class KiCadSession:
    def __init__(self, kicad, board, project_dir: Path, board_file: Path):
        self.kicad, self.board, self.project_dir, self.board_file = kicad, board, project_dir, board_file


@pytest.fixture(scope="session")
def kicad_session(tmp_path_factory):
    _need("pcbnew")
    _need("kicad-cli")
    xvfb = _need("Xvfb")
    pytest.importorskip("kipy")
    from kipy import KiCad

    root = tmp_path_factory.mktemp("kicad")
    _seed_config(root / "cfg")
    proj = root / "project"
    shutil.copytree(DEMO / "multichannel", proj)
    pcb = proj / "mixer.kicad_pcb"
    shutil.copy(proj / "multichannel_mixer-unrouted.kicad_pcb", pcb)
    shutil.copy(proj / "multichannel_mixer.kicad_pro", proj / "mixer.kicad_pro")

    display = ":97"
    xp = subprocess.Popen([xvfb, display, "-screen", "0", "1600x1000x24"],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1.5)
    sock_dir = Path("/tmp/kicad")
    for f in ("api.sock", "api.lock"):
        (sock_dir / f).unlink(missing_ok=True)
    env = dict(os.environ, DISPLAY=display, XDG_CONFIG_HOME=str(root / "cfg"),
               XDG_DATA_HOME=str(root / "data"))
    kp = subprocess.Popen(["pcbnew", str(pcb)], env=env, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL)
    try:
        kc = board = None
        for _ in range(60):
            time.sleep(1)
            try:
                kc = KiCad()
                board = kc.get_board()
                if board.get_footprints():
                    break
            except Exception:  # noqa: BLE001  (not ready yet: connection refused / not ready)
                continue
        else:
            pytest.fail("KiCad did not become ready within 60 s (first-run wizard back?)")
        yield KiCadSession(kc, board, proj, pcb)
    finally:
        kp.terminate()
        try:
            kp.wait(10)
        except subprocess.TimeoutExpired:
            kp.kill()
        xp.terminate()


@pytest.fixture
def session(kicad_session):
    """Per-test isolation: the on-disk board is never saved, so revert() restores it."""
    yield kicad_session
    kicad_session.board.revert()
    time.sleep(0.5)
