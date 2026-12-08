"""Safety copies of the board, taken from KiCad's in-memory state (so unsaved edits are included
and the user's file on disk is never touched)."""

from __future__ import annotations

import os
from datetime import datetime, timezone
from pathlib import Path
from typing import Optional

BACKUP_DIRNAME = ".kicad-smart-router-backups"


class BackupError(RuntimeError):
    pass


def write_backup(board, directory: Optional[Path] = None) -> Path:
    """Write the board's current in-memory state to a timestamped ``.kicad_pcb`` and return it.

    Default directory: ``<project>/.kicad-smart-router-backups``. The file is a normal KiCad
    board: restore by opening it in KiCad, or with :func:`restore_to_file` when KiCad is closed."""
    text = board.get_as_string()
    if not text.lstrip().startswith("(kicad_pcb"):
        raise BackupError("KiCad returned something that is not a board file; refusing to continue")
    project_dir = Path(board.get_project().path)
    directory = Path(directory) if directory else project_dir / BACKUP_DIRNAME
    directory.mkdir(parents=True, exist_ok=True)
    stem = Path(board.name).stem
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    path = directory / f"{stem}.{stamp}.kicad_pcb"
    # Bytes, not text mode: Windows would turn every "\n" into "\r\n".
    data = text.encode("utf-8")
    tmp = path.with_suffix(".tmp")
    tmp.write_bytes(data)
    os.replace(tmp, path)
    if path.stat().st_size != len(data):
        raise BackupError(f"backup {path} was not written completely")
    return path


def restore_to_file(backup: Path, target: Path, force: bool = False) -> None:
    """Copy a backup over ``target`` (the board file). Refuses while KiCad has the board open
    (its ``~<name>.lck`` file exists) unless ``force`` is set: overwriting a file KiCad holds
    open would be silently lost or corrupt the session."""
    target = Path(target)
    lock = target.with_name(f"~{target.name}.lck")
    if lock.exists() and not force:
        raise BackupError(f"{target.name} appears to be open in KiCad ({lock.name} exists); "
                          "close it first, or restore by opening the backup file in KiCad")
    data = Path(backup).read_bytes()
    if not data.lstrip().startswith(b"(kicad_pcb"):
        raise BackupError(f"{backup} is not a KiCad board file")
    tmp = target.with_suffix(".restore-tmp")
    tmp.write_bytes(data)
    os.replace(tmp, target)
