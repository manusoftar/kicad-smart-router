"""Exact, comparable snapshot of a KiCad board's items.

Used to (a) detect that the board changed between extraction and apply, and (b) prove after an
apply that locked items are bit-identical and only the intended items changed.
"""

from __future__ import annotations

import hashlib
from dataclasses import dataclass
from typing import Dict, Tuple

from kipy.proto.board.board_types_pb2 import ZoneType


def _xy(v) -> Tuple[int, int]:
    return int(v.x), int(v.y)


def _mdeg(angle) -> int:
    return round(angle.degrees * 1000) % 360_000


def is_teardrop(zone) -> bool:
    return zone.type == ZoneType.ZT_TEARDROP


@dataclass
class BoardSnapshot:
    footprints: Dict[str, tuple]
    tracks: Dict[str, tuple]
    vias: Dict[str, tuple]
    zones: Dict[str, tuple]

    @classmethod
    def take(cls, board) -> BoardSnapshot:
        fps = {
            f.id.value: (_xy(f.position), _mdeg(f.orientation), int(f.layer), bool(f.locked))
            for f in board.get_footprints()
        }
        trs = {
            t.id.value: (t.net.name, int(t.layer), _xy(t.start), _xy(t.end), int(t.width),
                         bool(t.locked))
            for t in board.get_tracks()
        }
        vias = {
            v.id.value: (v.net.name, _xy(v.position), int(v.diameter), int(v.drill_diameter),
                         bool(v.locked))
            for v in board.get_vias()
        }
        # Teardrops are zones KiCad regenerates by itself whenever tracks change.
        zones = {z.id.value: (z.net.name if z.net else "", bool(z.locked))
                 for z in board.get_zones() if not is_teardrop(z)}
        return cls(fps, trs, vias, zones)

    def _digest(self, only_locked: bool) -> str:
        h = hashlib.sha256()
        for kind in ("footprints", "tracks", "vias", "zones"):
            for k, v in sorted(getattr(self, kind).items()):
                if only_locked and not v[-1]:
                    continue
                h.update(f"{kind}|{k}|{v!r}\n".encode())
        return h.hexdigest()

    def digest(self) -> str:
        """Hash of every item. Equal digests = identical boards (for the item kinds we track)."""
        return self._digest(False)

    def locked_digest(self) -> str:
        """Hash of locked items only: must never change across an apply."""
        return self._digest(True)

    def counts(self) -> Dict[str, int]:
        return {k: len(getattr(self, k)) for k in ("footprints", "tracks", "vias", "zones")}
