"""Connecting to a running KiCad and gating on its version."""

from __future__ import annotations

import re
from typing import Tuple

MIN_KICAD = (10, 0)


class UnsupportedKiCad(RuntimeError):
    """The connected KiCad is older than the minimum supported version."""


def parse_version(text: str) -> Tuple[int, int, int]:
    m = re.match(r"\s*(\d+)\.(\d+)(?:\.(\d+))?", text)
    if not m:
        raise UnsupportedKiCad(f"cannot parse KiCad version from {text!r}")
    return int(m.group(1)), int(m.group(2)), int(m.group(3) or 0)


def check_version(version_text: str, minimum: Tuple[int, int] = MIN_KICAD) -> Tuple[int, int, int]:
    """Compare major.minor only. kipy's own ``check_version`` raises for any KiCad *patch*
    release newer than the one kipy was built against (10.0.8 vs 10.0.6), which would break on
    every patch update, so we do not use it."""
    v = parse_version(version_text)
    if v[:2] < minimum:
        raise UnsupportedKiCad(f"KiCad {version_text} is older than the minimum {minimum[0]}.{minimum[1]}")
    return v


def connect(minimum: Tuple[int, int] = MIN_KICAD, timeout_ms: int = 10_000):
    """Return ``(kicad, board)`` for the running KiCad's open PCB, after the version gate."""
    from kipy import KiCad

    kicad = KiCad(timeout_ms=timeout_ms)
    check_version(str(kicad.get_version()), minimum)
    return kicad, kicad.get_board()
