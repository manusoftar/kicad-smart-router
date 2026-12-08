# Phase 7 findings: Windows and Linux packages

## Built
`scripts/package.py` produces, from Linux: a Windows x64 `.zip` (engine cross-compiled with
mingw; imports only Windows system DLLs) and a Linux x64 `.tar.gz` (static musl engine).

## Checked under Wine 9 (not real Windows)
- All 63 Rust tests as Windows binaries.
- The Python tests with CPython 3.11 for Windows against the Windows engine.
- The engine from the extracted `.zip`.
- The plugin window with wxPython 4.3 for Windows (fake board).
- `kicad-python` and its dependencies have win_amd64 wheels for Python 3.11.

## Windows problems found and fixed
- Backups were written in text mode, so line endings changed, the size check failed and **no result
  could ever have been applied** (reproduced before fixing).
- Child processes (engine, kicad-cli) would have opened console windows (fixed; not observable
  under Wine).

## Checked on Linux
Package installed with `install.sh`; button, window and a run inside KiCad 10.0.8.

## NOT verified
- **Anything with a real KiCad on Windows:** plugin discovery, environment setup, the named-pipe
  API connection, applying and undo, DRC through `kicad-cli.exe`.
- `install.cmd` / `install.ps1` have never been executed.
- The GitHub release workflow (no remote repository yet).
- Results being identical between Windows and Linux for the same seed.

## Deferred
- PCM package (decision 13a: GitHub releases first).
- Code signing: binaries are unsigned; SmartScreen or antivirus may object.
- KiCad 10.0.x matrix: only 10.0.8 was tested.
