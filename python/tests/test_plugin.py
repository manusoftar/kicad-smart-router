"""The plugin's non-GUI parts: the installed folder must be complete and importable on its own."""

import json
import subprocess
import sys
from pathlib import Path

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
    code = "import pcb_optimizer as p; print(p.find_engine()); print(p.engine_version()['schema_version'])"
    out = subprocess.run([sys.executable, "-S", "-c", code], cwd=plugin, check=True,
                         capture_output=True, text=True, env={"PATH": ""}).stdout.splitlines()
    assert Path(out[0]) == plugin / "pcb_optimizer" / "bin" / EXE
    assert out[1] == str(po.SCHEMA_VERSION)
    # Installing again replaces the old copy.
    assert install(tmp_path, po.find_engine()) == plugin
