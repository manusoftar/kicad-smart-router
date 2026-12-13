#!/usr/bin/env python3
"""Build the engine and install the KiCad plugin for the current user.

Usage:  python3 scripts/install_plugin.py [--dest DIR] [--engine FILE]

--dest    KiCad's plugin directory (default: the standard one for this system)
--engine  use an already built engine instead of running cargo
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAME = "kicad_smart_router"
EXE = "pcb-engine-cli.exe" if sys.platform == "win32" else "pcb-engine-cli"


def default_dest() -> Path:
    """Where KiCad looks: <documents>/KiCad/10.0/plugins (Linux: the XDG data directory)."""
    override = os.environ.get("KICAD_DOCUMENTS_HOME")
    if sys.platform == "win32":
        return Path(override or windows_documents()) / "KiCad" / "10.0" / "plugins"
    data = override or os.environ.get("XDG_DATA_HOME") or Path.home() / ".local" / "share"
    return Path(data) / "kicad" / "10.0" / "plugins"


def windows_documents() -> str:
    """The real Documents folder, which OneDrive and group policies often move."""
    import ctypes

    buffer = ctypes.create_unicode_buffer(32768)
    if ctypes.windll.shell32.SHGetFolderPathW(None, 5, None, 0, buffer) != 0:
        return str(Path.home() / "Documents")
    return buffer.value


def build_engine() -> Path:
    subprocess.run(["cargo", "build", "--release", "-p", "pcb-cli"], cwd=ROOT, check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    return target / "release" / EXE


def install(dest: Path, engine: Path) -> Path:
    plugin = dest / NAME
    if plugin.exists():
        ours = any((plugin / n).exists()
                   for n in ("plugin.json", "run.py", "pcb_optimizer", "kicad_adapter"))
        if not ours and any(plugin.iterdir()):
            raise SystemExit(f"{plugin} exists and does not look like this plugin; not touching it"
                             f" (it contains: {', '.join(sorted(p.name for p in plugin.iterdir())[:8])})")
        try:
            shutil.rmtree(plugin)
        except PermissionError as e:
            raise SystemExit(f"cannot replace {plugin}: close KiCad and try again ({e})") from e
    copy_plugin(plugin, engine, EXE)
    return plugin


def build_stamp(ui_build: str = "dev", engine_build: str = "dev") -> str:
    """Contents of ``kicad_adapter/_build.py``: what :mod:`kicad_adapter.version` shows."""
    import datetime
    import re

    version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.MULTILINE)[1]
    try:
        commit = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, text=True,
                                capture_output=True, check=True).stdout.strip()
        dirty = subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, text=True,
                               capture_output=True, check=True).stdout.strip()
        commit += "+changes" if dirty else ""
    except (OSError, subprocess.CalledProcessError):
        commit = ""
    built = datetime.datetime.now().strftime("%Y-%m-%d %H:%M")
    return (f"VERSION = {version!r}\nUI_BUILD = {ui_build!r}\nENGINE_BUILD = {engine_build!r}\n"
            f"BUILT = {built!r}\nCOMMIT = {commit!r}\n")


def copy_plugin(folder: Path, engine: Path, exe: str, ui_build: str = "dev",
                engine_build: str = "dev") -> None:
    """Assemble a complete plugin folder around ``engine``."""
    ignore = shutil.ignore_patterns("__pycache__", "*.pyc", "bin")
    shutil.copytree(ROOT / "plugin", folder, ignore=ignore)
    for package in ("pcb_optimizer", "kicad_adapter"):
        shutil.copytree(ROOT / "python" / package, folder / package, ignore=ignore)
    (folder / "pcb_optimizer" / "bin").mkdir()
    shutil.copy2(engine, folder / "pcb_optimizer" / "bin" / exe)
    (folder / "kicad_adapter" / "_build.py").write_text(build_stamp(ui_build, engine_build), encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dest", type=Path, default=default_dest())
    parser.add_argument("--engine", type=Path)
    args = parser.parse_args()
    engine = args.engine or build_engine()
    if not engine.is_file():
        raise SystemExit(f"engine not found: {engine}")
    plugin = install(args.dest, engine)
    print(f"""Installed in {plugin}

In KiCad 10:
  1. Preferences > Plugins: tick "Enable KiCad API" and check the Python interpreter path.
  2. Restart KiCad and open your board in the PCB editor.
     The first time, KiCad prepares the plugin environment (needs internet) and the button
     may only appear after restarting KiCad once more.""")
    return 0


if __name__ == "__main__":
    sys.exit(main())
