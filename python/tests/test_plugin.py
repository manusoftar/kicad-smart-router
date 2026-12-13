"""The plugin's non-GUI parts: the installed folder must be complete and importable on its own."""

import json
import os
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

import pytest

import pcb_optimizer as po

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

from install_plugin import EXE, NAME, install  # noqa: E402


def test_manifest_points_at_existing_files():
    manifest = json.loads((ROOT / "plugin" / "plugin.json").read_text())
    assert manifest["runtime"]["type"] == "python"
    (action,) = manifest["actions"]
    assert action["scopes"] == ["pcb"] and action["show-button"]
    for name in [action["entrypoint"], *action["icons-light"], *action["icons-dark"]]:
        assert (ROOT / "plugin" / name).is_file(), name


def test_installed_plugin_is_self_contained(tmp_path):
    plugin = install(tmp_path, po.find_engine())
    assert plugin == tmp_path / NAME
    assert (plugin / "requirements.txt").read_text().startswith("kicad-python")
    # With only the plugin folder on the path, the package finds its own bundled engine.
    code = ("import sys; sys.path.insert(0, sys.argv[1]); import pcb_optimizer as p; "
            "print(p.find_engine()); print(p.engine_version()['schema_version'])")
    # Nothing from this environment except what Windows itself needs to start a process.
    env = {k: v for k, v in os.environ.items() if k.upper() in ("SYSTEMROOT", "TEMP", "TMP")}
    out = subprocess.run([sys.executable, "-S", "-c", code, str(plugin)], cwd=tmp_path, check=True,
                         capture_output=True, text=True, env=env).stdout.splitlines()
    assert Path(out[0]) == plugin / "pcb_optimizer" / "bin" / EXE
    assert out[1] == str(po.SCHEMA_VERSION)
    # Installing again replaces the old copy.
    assert install(tmp_path, po.find_engine()) == plugin


def test_packages_contain_everything_and_use_windows_line_endings(tmp_path):
    from package import package

    BUILDS = {"interface": "7", "engine": "3"}

    out = package("windows", po.find_engine(), tmp_path, BUILDS)
    with zipfile.ZipFile(out) as z:
        names = {n.split("/", 1)[1] for n in z.namelist()}
        top = z.namelist()[0].split("/")[0]
        assert b"\r\n" in z.read(f"{top}/install.cmd")
    assert {"install.cmd", "install.ps1", "README.txt", "kicad_smart_router/plugin.json",
            "kicad_smart_router/run.py", "kicad_smart_router/requirements.txt",
            "kicad_smart_router/pcb_optimizer/bin/pcb-engine-cli.exe",
            "kicad_smart_router/kicad_adapter/_build.py"} <= names
    assert "ui7-eng3" in out.name
    with zipfile.ZipFile(out) as z:
        stamp = z.read(f"{top}/kicad_smart_router/kicad_adapter/_build.py").decode()
    assert "UI_BUILD = '7'" in stamp and "ENGINE_BUILD = '3'" in stamp
    assert out.with_name(out.name + ".sha256").read_text().split()[1] == out.name

    out = package("linux", po.find_engine(), tmp_path, BUILDS)
    with tarfile.open(out) as t:
        by_name = {m.name.split("/", 1)[-1]: m for m in t.getmembers()}
    assert by_name["install.sh"].mode & 0o111
    assert by_name["kicad_smart_router/pcb_optimizer/bin/pcb-engine-cli"].mode & 0o111


def test_a_half_removed_old_install_is_replaced_but_a_foreign_folder_is_not(tmp_path):
    # A failed earlier install leaves our files but no plugin.json: it must not block the next one.
    leftover = tmp_path / NAME
    (leftover / "pcb_optimizer").mkdir(parents=True)
    (leftover / "pcb_optimizer" / "junk.txt").write_text("x")
    assert (install(tmp_path, po.find_engine()) / "plugin.json").is_file()

    foreign = tmp_path / "other" / NAME
    foreign.mkdir(parents=True)
    (foreign / "mine.txt").write_text("not yours")
    with pytest.raises(SystemExit, match="does not look like this plugin"):
        install(tmp_path / "other", po.find_engine())
    assert (foreign / "mine.txt").read_text() == "not yours"
