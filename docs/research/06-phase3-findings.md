# Phase 3 findings: KiCad integration (KiCad 10.0.8, kipy 0.8.0)

All items below were verified against a real KiCad by the tests in `python/tests_kicad/`
(16 tests, all passing) unless marked otherwise.

## Solved
- **First-run wizard** (blocked every IPC call): caused by three things in the config dir:
  missing `kicad_common.json`, invalid global library tables, and the *privacy page* unless
  `do_not_show_again.data_collection_prompt` and `.update_check_prompt` are true (source:
  `common/startwizard/*`). A hermetic seed (3 tiny lib tables + a 2-key `kicad_common.json`) makes
  KiCad ready in ~2 s. Those flags only suppress the prompt; they do not opt anyone in.
  See `python/tests_kicad/conftest.py`.

## Facts about the IPC API that shaped the adapter
- `footprint.definition.pads` coordinates are **board** coordinates, not footprint-local.
  Local = un-rotate (and un-mirror) around the footprint origin.
- **Transform convention** (exact to 5 nm vs KiCad for 0/90/180/270/45/30 deg, front and back):
  `board = pos + Rot(MirrorY_if_back(local), orientation)`, Y down, positive = counter-clockwise.
  My first guess (mirror X) was wrong by ~20 mm on back-side parts; caught by the real-KiCad test.
- `board.get_as_string()` returns the in-memory board (includes unsaved edits) without touching
  the user's file: used for backups. `board.save_as(path, include_project=True)` saves a *copy*
  (the open document is not switched): used to feed `kicad-cli pcb drc`.
- A commit (`begin_commit`/`push_commit`) is one undo step: `run_action("common.Interactive.undo")`
  restores the exact previous state (compared item by item).
- **KiCad silently re-assigns the net of a new track to the net of any pad/copper it starts on.**
  A route that touches a foreign pad would therefore *hide a short from DRC*. The adapter verifies
  every created item against the plan after the commit and rolls back on any difference.
- `get_pad_shapes_as_polygons` gives true pad geometry (incl. rounded/custom shapes) in board
  coords: used for all pad shapes (the Design stores them footprint-local, pad-relative polygons).
- 102/114 demo footprints have courtyards; 12 fall back to padded pad bounds (reported as warnings).
- Board minimum rules (min track width, via, annular ring, edge clearance) are NOT in the IPC API;
  they are read from `<project>.kicad_pro` (`board.design_settings.rules`). Netclass values come
  from IPC. If the file is unreadable a warning is recorded and netclass values are used.
- `kipy.check_version()` raises on any KiCad patch newer than kipy's build; we gate on major.minor.
- The demo board has 5 zones: 4 rule areas (multichannel placement areas) and 1 GND copper pour.
  (Corrected in Phase 4: this said all 5 were rule areas, because `is_rule_area` was not called.)

## What the adapter does NOT model yet (reported, never silent)
Zones and rule areas (listed in `ExtractionReport.unsupported` + warnings; the engine does not see
them as obstacles), arc tracks, non-through vias, side changes on apply (refused), copper-layer
graphics, per-net netclass assignment, outline holes beyond keep-outs, custom DRC rules.

## Safety guarantees implemented in `kicad_adapter.apply` (all tested)
refuses `not_implemented`/`invalid` solutions; refuses a stale extraction; refuses moving locked
footprints or removing locked copper; mandatory user confirmation (with `DISCLAIMER`); backup
before the first change; single commit; post-verification (locked items bit-identical, exact item
diff vs plan); automatic rollback on verification failure or DRC regression; single-sided
violations rejected both in the engine and in the adapter.

## Not done / not verified
- Windows and macOS KiCad were not tested (Linux only).
- Live plugin launch from KiCad's GUI (toolbar button) is still unconfirmed; the adapter is
  currently library code driven by tests/scripts.
- Restoring a backup into a *running* KiCad is not possible through the IPC API: restore = undo
  (primary) or open the backup file / `restore_to_file` when KiCad is closed.
- Only one board (multichannel mixer) was exercised end to end.
