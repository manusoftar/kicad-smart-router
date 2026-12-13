# KiCad Smart Router

Joint placement and routing optimizer for KiCad 10+ (Windows and Linux). KiCad stays the design
environment; this project adds an engine that can move/rotate components and route tracks as one
coordinated optimization. Status: **Phase 6 (joint placement and routing) done.**
The engine tries several placements, routes each, and widens space where routing struggled. Nets it
cannot route are listed and the result is `incomplete`. Routing **removes all unlocked tracks and
vias** and replaces them; lock what you want to keep. `Config(placement=False)` routes the layout as
it is; `Config(routing=False)` only places. Dense boards take minutes and may stay incomplete:
see `docs/research/09-phase6-findings.md`.

Several boards drawn side by side in one file (separate closed outlines on `Edge.Cuts`) are
optimized one by one; a component stays on its board, and nets reaching two boards are reported.
Boards that are exact copies of each other (the same outline and the same schematic symbols, from a
repeated hierarchical sheet, with locked parts in the same places) are calculated once and the result is
copied, so they come out identical and the work is not repeated.

Tracks follow your **netclasses** (width, clearance, via size per net). Set them in KiCad's Board
Setup before running, e.g. wider classes for power and ground nets.

## Architecture (decided in Phase 1, see `docs/00-architecture-report.md`)

```
KiCad 10 (IPC API) <-> Python adapter (kipy) <-> pcb_optimizer (Python facade)
                                                      | spawns, NDJSON over stdin/stdout
                                              pcb-engine-cli (Rust sidecar)
```

* `crates/pcb-geom`   integer-nanometre geometry primitives
* `crates/pcb-model`  `Design` / `Solution` schema, protocol, validation, independent solution verifier
* `crates/pcb-engine` optimizer: simulated-annealing placement, grid routing and the joint loop
* `crates/pcb-cli`    the sidecar executable `pcb-engine-cli`
* `python/pcb_optimizer`  facade package (pure Python, no compiled modules)
* `python/kicad_adapter`  KiCad IPC adapter: extract a board to a `Design`, apply a `Solution` safely (backup, one undo step, verification, DRC gate)
* `plugin/`           the KiCad toolbar button (IPC plugin); `scripts/install_plugin.py` installs it
* `spikes/`           throwaway research code (excluded from the workspace)
* `docs/`             architecture report and evidence (`docs/research/`)

Hard rules baked into the foundation: single-sided mode forbids vias, jumpers and second-layer
copper (rejected on input, re-checked on output); a solution is `complete` only if the engine
claims it **and** an independent verifier agrees; locked items are never changed.

## Install the KiCad button

**From a package** (`dist/`, built with `python3 scripts/package.py`; no Rust needed to install):

Each package has two build numbers, in its file name and at the bottom right of the plugin window: **Interface** (Python) and **Engine** (Rust). Each rises only when its own code changes (`packaging/versions.json`), so the window tells you which build you are really running. If the engine does not match the package, the window says `WRONG ENGINE`.
Windows: extract the `.zip` and run `install.cmd`, or copy `kicad_smart_router` into
`Documents\KiCad\10.0\plugins`. Linux: `./install.sh`.

**From source:** `python3 scripts/install_plugin.py`.

Then in KiCad: *Preferences > Plugins*, enable the KiCad API; restart; open a board in the PCB
editor. The first time KiCad prepares the plugin environment (needs internet), and one more restart
may be needed for the button to appear. **Lock connectors and anything with a fixed mechanical
position before running.** Windows is not yet verified with a real KiCad
(`docs/research/11-phase7-findings.md`).

## Develop

Dev Container (Ubuntu 24.04) provides Rust and Python. Then:

```bash
scripts/check.sh          # fmt, clippy, Rust tests, build sidecar, ruff, Python tests
cargo build --release -p pcb-cli
```

Python usage:

```python
import pcb_optimizer as po
solution = po.Optimizer(po.Config(seed=1)).optimize(design, on_progress=print)
solution.is_complete   # True only for a verified, fully connected result
```

The facade finds the sidecar via `engine_path=`, `$PCB_ENGINE_PATH`, `pcb_optimizer/bin/`, or
`target/{release,debug}/`.

KiCad integration tests (`scripts/check.sh --kicad`) need KiCad 10 and Xvfb
(`scripts/setup-kicad-test-env.sh`); they start their own hermetic KiCad. Note: `CARGO_TARGET_DIR` is set to `./target` by the dev
container; `target/` is git-ignored.

## Not decided yet

PCM packaging
(GitHub releases first), code signing.

## License

Copyright (C) 2026 Carlos Manuel Fernandez Ravelli.

This program is free software: you can redistribute it and/or modify it under the terms of the
GNU General Public License version 3, as published by the Free Software Foundation. It is
distributed without any warranty; see [LICENSE](LICENSE).
