#!/usr/bin/env python3
"""Build downloadable plugin packages in dist/, with the engine already compiled.

Usage:  python3 scripts/package.py [windows] [linux]      (default: both)
        python3 scripts/package.py windows --engine PATH  (use an engine built elsewhere)

From Linux, Windows needs the mingw cross-compiler (package gcc-mingw-w64-x86-64) and
``rustup target add x86_64-pc-windows-gnu``; Linux uses the static musl target
(``rustup target add x86_64-unknown-linux-musl``).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from install_plugin import NAME, copy_plugin

PLATFORMS = {
    "windows": ("x86_64-pc-windows-gnu", "pcb-engine-cli.exe", ["install.cmd", "install.ps1"]),
    "linux": ("x86_64-unknown-linux-musl", "pcb-engine-cli", ["install.sh"]),
}


def version() -> str:
    return re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.MULTILINE)[1]


VERSIONS_FILE = ROOT / "packaging" / "versions.json"
#: What each build number covers. A number rises only when the files it covers change.
COVERS = {
    "engine": ["crates", "Cargo.toml", "Cargo.lock"],
    "interface": ["python/pcb_optimizer", "python/kicad_adapter", "plugin"],
}
SKIPPED = {"__pycache__", "bin", "target", "_build.py"}


def digest(paths: list[str]) -> str:
    h = hashlib.sha256()
    for name in paths:
        root = ROOT / name
        files = [root] if root.is_file() else sorted(root.rglob("*"))
        for f in files:
            if f.is_file() and not SKIPPED & set(f.relative_to(ROOT).parts) \
                    and f.suffix != ".pyc":
                h.update(f.relative_to(ROOT).as_posix().encode())
                h.update(f.read_bytes())
    return h.hexdigest()


def build_numbers() -> dict[str, str]:
    """``{"engine": "3", "interface": "5"}``; a number rises only when its files changed."""
    state = json.loads(VERSIONS_FILE.read_text()) if VERSIONS_FILE.exists() else {}
    for part, paths in COVERS.items():
        now = digest(paths)
        entry = state.setdefault(part, {"build": 0, "digest": ""})
        if entry["digest"] != now:
            entry["build"] += 1
            entry["digest"] = now
    VERSIONS_FILE.write_text(json.dumps(state, indent=2) + "\n")
    return {part: str(state[part]["build"]) for part in COVERS}


def build_engine(target: str, exe: str, build: str) -> Path:
    """Compile the engine with ``build`` stamped into its version string."""
    subprocess.run(["cargo", "build", "--release", "-p", "pcb-cli", "--target", target],
                   cwd=ROOT, check=True, env={**os.environ, "KSR_BUILD": build})
    base = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    return base / target / "release" / exe


def package(platform: str, engine: Path, dist: Path, builds: dict[str, str]) -> Path:
    _, exe, installers = PLATFORMS[platform]
    stem = f"kicad-smart-router-{version()}-ui{builds['interface']}-eng{builds['engine']}-{platform}-x64"
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp) / stem
        copy_plugin(folder / NAME, engine, exe, builds["interface"], builds["engine"])
        for name in [*installers, "README.txt"]:
            shutil.copy2(ROOT / "packaging" / name, folder / name)
        # The same content, ready to copy: dist/unpacked/<platform>/ (no need to extract the archive).
        unpacked = dist / "unpacked" / platform
        shutil.rmtree(unpacked, ignore_errors=True)
        shutil.copytree(folder, unpacked)
        files = sorted(p for p in folder.rglob("*") if p.is_file())
        if platform == "windows":
            out = dist / f"{stem}.zip"
            with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
                for p in files:
                    z.write(p, p.relative_to(folder.parent).as_posix())
        else:
            out = dist / f"{stem}.tar.gz"
            def permissions(info: tarfile.TarInfo) -> tarfile.TarInfo:
                # Set explicitly: a package built on Windows would otherwise lose them.
                runnable = info.isdir() or Path(info.name).name in ("install.sh", exe)
                info.mode = 0o755 if runnable else 0o644
                return info

            with tarfile.open(out, "w:gz") as t:
                t.add(folder, arcname=stem, filter=permissions)
    digest = hashlib.sha256(out.read_bytes()).hexdigest()
    out.with_name(out.name + ".sha256").write_text(f"{digest}  {out.name}\n")
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("platforms", nargs="*", choices=[*PLATFORMS, []])
    parser.add_argument("--engine", type=Path)
    parser.add_argument("--dist", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    chosen = args.platforms or list(PLATFORMS)
    if args.engine and len(chosen) != 1:
        raise SystemExit("--engine needs exactly one platform")
    builds = build_numbers()
    print(f"interface build {builds['interface']}, engine build {builds['engine']}")
    for platform in chosen:
        target, exe, _ = PLATFORMS[platform]
        engine = args.engine or build_engine(target, exe, builds["engine"])
        if not engine.is_file():
            raise SystemExit(f"engine not found: {engine}")
        print(package(platform, engine, args.dist, builds))
    return 0


if __name__ == "__main__":
    sys.exit(main())
