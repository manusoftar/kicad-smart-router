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


def build_engine(target: str, exe: str) -> Path:
    subprocess.run(["cargo", "build", "--release", "-p", "pcb-cli", "--target", target],
                   cwd=ROOT, check=True)
    base = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
    return base / target / "release" / exe


def package(platform: str, engine: Path, dist: Path) -> Path:
    _, exe, installers = PLATFORMS[platform]
    stem = f"kicad-smart-router-{version()}-{platform}-x64"
    dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp) / stem
        copy_plugin(folder / NAME, engine, exe)
        for name in [*installers, "README.txt"]:
            shutil.copy2(ROOT / "packaging" / name, folder / name)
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
    for platform in chosen:
        target, exe, _ = PLATFORMS[platform]
        engine = args.engine or build_engine(target, exe)
        if not engine.is_file():
            raise SystemExit(f"engine not found: {engine}")
        print(package(platform, engine, args.dist))
    return 0


if __name__ == "__main__":
    sys.exit(main())
