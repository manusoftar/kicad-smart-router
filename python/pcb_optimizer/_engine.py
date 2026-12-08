"""Locate and talk to the sidecar executable. See ``pcb_model::protocol`` in the Rust workspace
for the wire format (one JSON request line in, newline-delimited JSON events out)."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
from collections import deque
from pathlib import Path
from typing import Any, Callable, Deque, Dict, List, Optional

from .errors import (
    BadRequestError,
    Cancelled,
    EngineCrashed,
    EngineNotFound,
    EngineTimeout,
    InvalidDesignError,
    PcbOptimizerError,
    ProtocolMismatch,
)
from .model import PROTOCOL_VERSION, SCHEMA_VERSION

EXE_NAME = "pcb-engine-cli.exe" if sys.platform == "win32" else "pcb-engine-cli"
#: Keeps Windows from opening a console window for each child process of a GUI program.
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
ENV_VAR = "PCB_ENGINE_PATH"

ProgressCallback = Callable[[str, Optional[float], str], None]


def find_engine(explicit: Optional[str] = None) -> Path:
    """Resolve the executable: explicit argument, $PCB_ENGINE_PATH, the bundled ``bin/`` dir,
    then a development build under the repository's ``target/``."""
    for label, value in (("engine_path", explicit), (ENV_VAR, os.environ.get(ENV_VAR))):
        if value:
            if Path(value).is_file():
                return Path(value)
            raise EngineNotFound(f"{label} points to '{value}', which is not a file")
    candidates: List[Path] = []
    here = Path(__file__).resolve().parent
    candidates.append(here / "bin" / EXE_NAME)
    for parent in here.parents:
        for profile in ("release", "debug"):
            candidates.append(parent / "target" / profile / EXE_NAME)
    for c in candidates:
        if c.is_file():
            return c
    raise EngineNotFound(
        f"{EXE_NAME} not found. Build it with `cargo build --release -p pcb-cli`, "
        f"or set {ENV_VAR}. Looked in: " + ", ".join(str(c) for c in candidates[:4]) + ", ..."
    )


def engine_version(explicit: Optional[str] = None) -> Dict[str, Any]:
    exe = find_engine(explicit)
    out = subprocess.run([str(exe), "version"], capture_output=True, text=True, encoding="utf-8",
                         timeout=30, creationflags=NO_WINDOW)
    if out.returncode != 0:
        raise EngineCrashed(f"`version` exited with {out.returncode}: {out.stderr.strip()}")
    return json.loads(out.stdout)


def run_optimize(
    request: Dict[str, Any],
    *,
    explicit_path: Optional[str] = None,
    on_progress: Optional[ProgressCallback] = None,
    cancel: Optional[threading.Event] = None,
    timeout: Optional[float] = None,
) -> Dict[str, Any]:
    """Run one optimisation. Returns the raw ``solution`` dict from the ``result`` event.

    Raises a ``PcbOptimizerError`` subclass for every non-result outcome."""
    exe = find_engine(explicit_path)
    proc = subprocess.Popen(
        [str(exe), "optimize"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        bufsize=1,
        creationflags=NO_WINDOW,
    )
    assert proc.stdin is not None and proc.stdout is not None and proc.stderr is not None

    stderr_tail: Deque[str] = deque(maxlen=50)
    threading.Thread(target=lambda: [stderr_tail.append(x.rstrip()) for x in proc.stderr],
                     daemon=True).start()

    timed_out = threading.Event()
    timer: Optional[threading.Timer] = None
    if timeout is not None:
        def _kill() -> None:
            timed_out.set()
            proc.kill()
        timer = threading.Timer(timeout, _kill)
        timer.daemon = True
        timer.start()

    stop_watch = threading.Event()

    try:
        try:
            proc.stdin.write(json.dumps(request) + "\n")
            proc.stdin.flush()
        except OSError:
            pass  # the engine may already have exited; its events explain why
        # Only now may a cancel line be sent: it must never overtake the request line.
        if cancel is not None:
            def _watch() -> None:
                while not stop_watch.is_set():
                    if cancel.wait(0.05):
                        try:
                            proc.stdin.write('{"type":"cancel"}\n')  # type: ignore[union-attr]
                            proc.stdin.flush()  # type: ignore[union-attr]
                        except (OSError, ValueError):
                            pass
                        return
            threading.Thread(target=_watch, daemon=True).start()

        saw_hello = False
        result: Optional[Dict[str, Any]] = None
        error: Optional[Dict[str, Any]] = None
        for line in proc.stdout:
            line = line.strip()
            if not line:
                continue
            ev = json.loads(line)
            kind = ev.get("type")
            if kind == "hello":
                saw_hello = True
                got = (ev["protocol_version"], ev["schema_version"])
                if got != (PROTOCOL_VERSION, SCHEMA_VERSION):
                    proc.kill()
                    raise ProtocolMismatch(
                        f"engine speaks protocol {got[0]} / schema {got[1]}, "
                        f"host expects {PROTOCOL_VERSION} / {SCHEMA_VERSION}"
                    )
            elif kind == "progress":
                if on_progress:
                    on_progress(ev["stage"], ev.get("fraction"), ev["message"])
            elif kind == "result":
                result = ev["solution"]
            elif kind == "error":
                error = ev
        proc.wait()
    finally:
        stop_watch.set()
        if timer:
            timer.cancel()
        if proc.poll() is None:
            proc.kill()
            proc.wait()

    if timed_out.is_set():
        raise EngineTimeout(f"engine killed after {timeout} s")
    if error is not None:
        _raise_for(error)
    if result is None or not saw_hello:
        raise EngineCrashed(
            f"engine exited with code {proc.returncode} without a result. stderr: "
            + " | ".join(stderr_tail)
        )
    return result


def _raise_for(ev: Dict[str, Any]) -> None:
    code, msg = ev.get("code"), ev.get("message", "")
    table: Dict[str, type] = {
        "invalid_design": InvalidDesignError,
        "bad_request": BadRequestError,
        "protocol_version": ProtocolMismatch,
        "cancelled": Cancelled,
    }
    raise table.get(code, PcbOptimizerError)(msg)
