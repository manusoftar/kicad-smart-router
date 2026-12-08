"""Run KiCad's own design-rule check on a copy of the board (the IPC API cannot run DRC)."""

from __future__ import annotations

import json
import shutil
import subprocess
import tempfile
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, Optional

#: Errors that follow from copper not being there yet.
UNROUTED_ERRORS = frozenset({"starved_thermal"})


class DrcError(RuntimeError):
    pass


@dataclass
class DrcReport:
    by_type: Dict[str, int] = field(default_factory=dict)
    unconnected: int = 0
    #: Subset of ``by_type`` with severity "error".
    errors_by_type: Dict[str, int] = field(default_factory=dict)

    @property
    def violations(self) -> int:
        return sum(self.by_type.values())

    def regressions_vs(self, before: DrcReport, errors_only: bool = False,
                       unrouted_expected: bool = False) -> Dict[str, int]:
        """Types whose count increased (including new ones), plus ``unconnected``.

        ``errors_only``: ignore warnings (moving parts always shuffles silkscreen warnings).
        ``unrouted_expected``: the result declares unrouted nets, so unconnected items and the
        errors that merely follow from missing copper are not regressions."""
        now = self.errors_by_type if errors_only else self.by_type
        was = before.errors_by_type if errors_only else before.by_type
        worse = {t: n - was.get(t, 0) for t, n in now.items()
                 if n > was.get(t, 0) and not (unrouted_expected and t in UNROUTED_ERRORS)}
        if not unrouted_expected and self.unconnected > before.unconnected:
            worse["unconnected"] = self.unconnected - before.unconnected
        return worse


def run_drc(board, kicad_cli: Optional[str] = None, refill_zones: bool = False,
            timeout: float = 300) -> DrcReport:
    """Save a *copy* of the in-memory board (user's file untouched) and run ``kicad-cli pcb drc``."""
    exe = kicad_cli or shutil.which("kicad-cli")
    if not exe:
        raise DrcError("kicad-cli not found; cannot run DRC")
    with tempfile.TemporaryDirectory(prefix="ksr-drc-") as tmp:
        pcb = Path(tmp) / "check.kicad_pcb"
        board.save_as(str(pcb), overwrite=True, include_project=True)
        out = Path(tmp) / "drc.json"
        cmd = [exe, "pcb", "drc", "--format", "json", "--severity-all", "-o", str(out)]
        if refill_zones:
            cmd.append("--refill-zones")
        cmd.append(str(pcb))
        # kicad-cli's messages are in whatever encoding the system uses; never fail on them.
        proc = subprocess.run(cmd, capture_output=True, text=True, errors="replace", timeout=timeout,
                              check=False, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        if not out.exists():
            raise DrcError(f"kicad-cli produced no report (exit {proc.returncode}): {proc.stderr.strip()}")
        data = json.loads(out.read_text(encoding="utf-8"))
    found = data.get("violations", [])
    return DrcReport(dict(Counter(v["type"] for v in found)),
                     len(data.get("unconnected_items", [])),
                     dict(Counter(v["type"] for v in found if v.get("severity") == "error")))
