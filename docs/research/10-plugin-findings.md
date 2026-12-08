# KiCad toolbar button (IPC plugin)

## Verified (KiCad 10.0.8, Linux, Xvfb, driven with xdotool)
Button in the top toolbar of the PCB editor, window opens, Run, Apply with confirmation, DRC
rollback on silkscreen errors, "apply anyway", backup written, one undo restores the board.

## What it takes for the button to show (the Phase 1.5 spike's open question)
- A folder with `plugin.json`, `requirements.txt` and the entry script in
  `~/.local/share/kicad/10.0/plugins/` (KiCad API enabled).
- An icon.
- The environment ready: KiCad creates a venv (with system site packages) and pip-installs
  `requirements.txt`; only then is the action offered. On first start that may take until the next
  restart.
KiCad passes `KICAD_API_SOCKET` and `KICAD_API_TOKEN`; wxPython comes from the system or KiCad's
bundled Python. Plugin stderr is not shown to the user, so the window reports its own errors.

## Not verified
Windows and macOS: neither the install path, the Python/wx setup nor the engine binary.
Single-sided mode and Cancel were not exercised through the window.
