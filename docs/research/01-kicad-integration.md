# 01 - KiCad integration research (as of 2026-11-24)

Labels: VERIFIED = seen in official docs or in source I cloned (kicad tag 10.0.8, kicad-python master at commit 76b47d2, 2026-11-08). UNVERIFIED = third-party/secondary or inferred.
Source clones: scratchpad `kicad_src/kicad/repo` (tag 10.0.8) and `kicad_src/kipy/repo`.

## Verified facts

### Release status
- KiCad 10.0.0 released 2026-03-20 (https://www.kicad.org/blog/2026/03/Version-10.0.0-Released/). VERIFIED
- 10.0.8 released 2026-10-30 (https://www.kicad.org/blog/2026/10/KiCad-10.0.8-Release/); it is the newest post on https://www.kicad.org/blog/ as of today (no 10.0.9 or KiCad 11 release found). 10.0.7 = 2026-10-07, 10.0.6 = 2026-08-29. VERIFIED. So 10.0.8 is a valid and current target.
- KiCad 11: no release date found. Official docs say headless IPC via kicad-cli, plotting/export in IPC, and schematic-editor IPC plugins arrive in KiCad 11 (https://dev-docs.kicad.org/en/apis-and-binding/ipc-api/for-addon-developers/). VERIFIED (statement of plan, no date).

### 1. SWIG pcbnew scripting
- Deprecated since 9.0; "The current plan is to remove the SWIG bindings in KiCad 11.0" (https://dev-docs.kicad.org/en/apis-and-binding/pcbnew/). VERIFIED. Still shipped in 10.0.8: `pcbnew/python/swig/pcbnew.i` emits a DeprecationWarning on import ("will be removed in a future version... plan to move to the new IPC API and/or kicad-cli"). VERIFIED (source). Reports that SWIG is already gone in 11 nightlies: UNVERIFIED (third-party PR/mailing list).
- Action plugins (`pcbnew.ActionPlugin`) live in `pcbnew/python/scripting/pcbnew_action_plugins.*` in 10.0.8; they die with SWIG. VERIFIED (source) for presence; the removal timing for them is inferred from the SWIG plan.
- SWIG exposes the full in-process BOARD object model (footprints, pads, nets, tracks, vias, zones, edge cuts, netclasses/design settings, `ExportSpecctraDSN`/`ImportSpecctraSES` helpers in `pcbnew_scripting_helpers.h`). VERIFIED (source). Plugins run inside the KiCad process; `pcbnew.LoadBoard()` also works from a standalone Python that can import the module (needs KiCad's Python/lib path), but this is not an official external-process API. Undo support/refresh details (`pcbnew.Refresh()`, `UpdateUserInterface`): UNVERIFIED here (from memory; not rechecked).
- Python bundling: Windows/macOS builds bundle Python (vcpkg pin is python3 3.11.5 in 10.0.8 `vcpkg.json`; macOS bundles Python.framework in `CMakeLists.txt`). VERIFIED (source) for the pin; actual shipped installer version not checked. Linux uses system Python. Native modules for SWIG plugins must match the bundled ABI and be installed into KiCad's site-packages: this is the major pain point and the reason to avoid SWIG.

### 2. IPC API (kipy / kicad-python)
- Package `kicad-python` on PyPI, import `kipy`. Latest 0.8.0 (2026-08-30); 0.7.1 2026-04-17/18; 0.7.0 2026-04-17; 0.6.0 2026-03-15; 0.5.0 2025-10-13. requires Python >=3.9. (https://pypi.org/pypi/kicad-python/json). VERIFIED. Git master is already moving to 0.9.0.dev0, so the API is still pre-1.0 and moving.
- Transport: protobuf over NNG, `ipc://<tmp>/api.sock` (verified `common/api/api_server.cpp`); Unix domain socket on Linux/macOS, named pipe on Windows; PID appended if name taken. Env vars `KICAD_API_SOCKET`, `KICAD_API_TOKEN` given only to plugins launched by KiCad (docs). VERIFIED.
- Server is OFF by default: `api.enable_server` default false (`common/settings/common_settings.cpp`); user must enable "Enable KiCad API" in Preferences. VERIFIED (source).
- Requires a running KiCad GUI in 9 and 10; headless via kicad-cli only arrives in 11 (docs). No standalone file library planned. VERIFIED.
- Board API surface in kipy (from `kipy/board.py`, `kipy/editor.py`): get_items/get_items_by_id/by_net/by_netclass/connected_items, get_tracks/vias/pads/footprints/zones/shapes/text/groups..., create_items/update_items/remove_items(+by_id), begin_commit/push_commit/drop_commit (undo transactions with message), get/add/clear selection, save/save_as/revert, is_document_modified, get_nets, get_netclass_for_nets, get_stackup (+UpdateBoardStackup proto), get_copper_layer_count, get/set_enabled_layers, get/set_design_rules, get/set_custom_design_rules (also DRC severity settings/exclusions types), get_origin, hit_test, bounding boxes, pad shapes as polygons, padstack presence per layer, refill_zones, flip_items, interactive_move, place_footprint_from_library, import_netlist, run_action(action-name) on KiCad, export_* helpers (gerbers, drill, pdf, svg, step etc.; docs say export is KiCad 11+, but 0.8.0 master has wrappers - version dependence UNVERIFIED), project/library access. VERIFIED (source).
- DRC: no "run DRC and return violations" RPC in 10.0.8 `board_commands.proto`; only `InjectDrcError` (adds markers). VERIFIED (source). Plausible workaround: `run_action` of a DRC UI action (opens dialog; not suitable) - UNVERIFIED. Use kicad-cli instead.
- Plugin system: `plugin.json` validated against https://go.kicad.org/api/schemas/v1 (schema in `api/schemas/api.v1.schema.json`): fields identifier, name, description, runtime{type: python|exec, min_version (unused)}, actions[{identifier,name,description,show-button,scopes,entrypoint,icons-light/dark}]. Scopes include pcb, schematic, footprint, symbol, project_manager; docs say only PCB editor supported in 9/10. VERIFIED.
- Launch/venv: KiCad runs python plugins with an external interpreter (bundled Python on Windows/macOS, first `python` in PATH on Linux), auto-creates a venv at `${KICAD_CACHE_HOME}/python-environments/<identifier>`, pip-installs `requirements.txt` from the plugin dir (verified in `api_plugin_manager.cpp`), actions appear after setup; "Recreate Plugin Environment" in prefs. `exec` runtime allows any binary. VERIFIED. Implication: a pure-Python wheel plugin is easy; native deps (numpy, scipy, OR-tools) require pip wheels for the interpreter in use, with an internet connection at first run.
- PCM distribution of IPC plugins: dev-docs PCM page fetch returned 404; whether PCM packages carry IPC plugins in 10.x: UNVERIFIED (kipy ships a `kicad-python-packager` CLI in `kipy/packaging`, suggesting support).
- Stability: docs promise API stable across internal refactors but coverage still expanding; no semver guarantee found. kipy has `check_version()`/`get_api_version()`. UNVERIFIED for formal compatibility policy.

### 3. DRC programmatically
- `kicad-cli pcb drc` exists in 10.0.8 with `--format json|report`, `--all-track-errors`, `--units`, `--severity-all/error/warning/exclusions`, `--exit-code-violations`, `--refill-zones`, `--save-board`, `--schematic-parity` (verified `kicad/cli/command_pcb_drc.cpp`). VERIFIED. Works on a saved file, headless, no running GUI. kicad-cli ships in all official installers (UNVERIFIED per-OS but standard). IPC can call it via `get_kicad_binary_path("kicad-cli")` (verified in `kipy/kicad.py` + proto).
- SWIG DRC from Python: not rechecked (UNVERIFIED); irrelevant given deprecation.

### 4. Headless / file-level
- Board file version in 10.0.8: `SEXPR_BOARD_FILE_VERSION 20260206` (verified source). Format is versioned and changes every major release; older readers refuse newer files. VERIFIED.
- kiutils (GitHub mvnmgrx/kiutils): supports KiCad 6+ `.kicad_pcb`; release/maintenance status could not be determined and KiCad 10 format support is UNVERIFIED.
- Editing a file KiCad has open: KiCad does not live-reload; user must reopen/revert, otherwise a later save overwrites external edits. General behavior, UNVERIFIED in docs (IPC `revert()` exists to reload from disk, verified).

### 5. Routing / autorouting
- Specctra DSN export and SES import are still in 10.0.8 (`pcbnew/specctra_import_export/`, menu actions `pcbnew.EditorControl.exportSpecctraDSN` etc.; SWIG helpers `ExportSpecctraDSN/ImportSpecctraSES`). VERIFIED (source). They are PCB-editor GUI actions plus SWIG helpers; no IPC RPC for DSN/SES and no autorouter API (grep of `api/proto` found nothing). The Freerouting path remains the standard external autorouter. IPC `run_action` could trigger the GUI action but opens file dialogs (UNVERIFIED).
- The interactive push-and-shove router is GUI-only; IPC exposes `interactive_move` only. No programmatic call to route a net. VERIFIED (proto/kipy scan).
- Practical: external router writes tracks/vias via IPC `create_items` inside a commit. Track, ArcTrack, Via, Zone wrappers exist.

### 6. Single-sided boards
- KiCad requires an even copper layer count >= 2: parser throws "%d is not a valid layer count" for <2 or odd (`pcb_io_kicad_sexpr_parser.cpp` ~L2398); Board Setup choice list starts at 2 (`panel_board_stackup_base.cpp`); manual says only even counts supported (https://docs.kicad.org/10.0/en/pcbnew/pcbnew.html). VERIFIED.
- Therefore a "single-sided board" = 2-layer board where the optimizer simply uses only one copper layer (F.Cu or B.Cu) and leaves the other empty/unrouted; SMD on the opposite side is a footprint flip (side property) and through-hole pads exist on all copper layers. This is a convention enforced by the optimizer, not by board setup. Inference (UNVERIFIED as a documented workflow).

## Unverified / assumptions
- SWIG action-plugin removal in 11 is plan, not date; nightly removal rumors unconfirmed.
- Exact bundled Python on Windows 10.0.8 installer (3.11.x from vcpkg pin; not checked against installer).
- IPC DRC trigger, PCM packaging of IPC plugins, kiutils KiCad-10 support, whether IPC export wrappers work in 10.0.x (docs say 11).
- kipy 0.8.0 vs KiCad 10.0.8 compatibility matrix: master appears to target newer protos; pin kipy to a version tested against 10.0.x and call `check_version()`.
- Undo/refresh semantics of SWIG from memory only.

## pcbnew (SWIG) vs IPC
| Aspect | SWIG pcbnew | IPC (kipy) |
|---|---|---|
| Status | Deprecated, removal planned 11.0 | Official, growing, pre-1.0 client |
| Runs where | In-process plugin or hacky standalone | Separate process/venv talking to running GUI (server must be enabled) |
| Headless | Possible via import (unsupported) | No in 10; kicad-cli headless in 11 |
| Read/modify | Entire object model | Tracks, vias, pads, footprints, zones, nets, netclasses, stackup, design rules, selection |
| Undo | Manual | Commit/push/drop with message |
| DRC | Python-callable (unchecked) | Not exposed; use kicad-cli |
| DSN/SES | Helper functions | Not exposed |
| Deps | Bundled Python ABI, painful | Per-plugin venv + requirements.txt |
| Longevity | Dies in 11 | Future-proof |

## Recommendation
1. Build the optimizer as an external core (own process; file/JSON-based interchange) with a thin KiCad adapter using the IPC API (kipy) as an IPC plugin (`runtime: python`, requirements.txt, venv by KiCad). Do not build on SWIG.
2. For validation and headless/CI: `kicad-cli pcb drc --format json --refill-zones --exit-code-violations` on the saved board; call it from the plugin (path via `get_kicad_binary_path`). Save board before running (IPC `save()`).
3. Write results via a single commit (`begin_commit`/`create_items`/`update_items`/`push_commit`) so the user gets one undo step.
4. Single-sided: model as 2-layer board, restrict routing to one copper layer; document it.
5. Optional offline mode: read/write `.kicad_pcb` via kiutils or own parser only with strict version checks against 20260206; never write while KiCad has the file open.
6. Pin tested versions (KiCad 10.0.8, kicad-python 0.8.x), gate on `check_version()`, and re-test when KiCad 11 lands.
7. Quick next experiments: enable API server and run a kipy smoke test (get_items, commit); verify DRC JSON schema; check PCM IPC-plugin packaging.
