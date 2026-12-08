"""Entry point KiCad runs when the toolbar button is pressed.

KiCad shows nothing of what a plugin prints, so a failure to even start is written to a log file
and, where possible, shown in a message box."""

import sys
import tempfile
import traceback
from pathlib import Path

LOG = Path(tempfile.gettempdir()) / "kicad-smart-router.log"


def report_startup_failure() -> None:
    text = f"{traceback.format_exc()}\nPython {sys.version}\n{sys.executable}\n"
    LOG.write_text(text, encoding="utf-8")
    message = f"KiCad Smart Router could not start.\n\nDetails were saved to:\n{LOG}\n\n{text[-900:]}"
    if sys.platform == "win32":
        import ctypes

        ctypes.windll.user32.MessageBoxW(None, message, "KiCad Smart Router", 0x10)
    else:
        print(message, file=sys.stderr)


try:
    from kicad_adapter.ui import main

    main()
except Exception:
    report_startup_failure()
    raise
