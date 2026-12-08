# Phase 1.5 spike results (KiCad 10.0.8, kipy 0.8.0, Ubuntu 24.04, Xvfb)

Test board: KiCad demo `multichannel_mixer-unrouted` (114 footprints, 81 nets, 140 tracks, 19 vias, 5 zones, 327 pads, 2 copper layers).
Scratch scripts live in the session scratchpad (not part of the repo).

## Spike 1: IPC read/write/undo: PASS
- Read of the whole board over IPC: 0.01 s.
- One commit (move a footprint +1 mm and add a track) applied; a single `common.Interactive.undo` (via `run_action`) restored the exact original state (footprint poses and item counts compared).
- Findings:
  - The API server is off by default (`api.enable_server` in `~/.config/kicad/10.0/kicad_common.json`).
  - A first-run "Welcome to KiCad" wizard blocks every API call ("KiCad is not ready to reply") until completed. Cancelling does not persist; it reappears. Automated environments must pre-seed a complete KiCad config.
  - `KiCad.check_version()` in kipy 0.8.0 raises `FutureVersionError` on 10.0.8 because kipy targets 10.0.6. Our version gate must compare major.minor only.
  - `fp.locked` is readable via IPC (needed for the lock-flag policy). All 114 demo footprints are unlocked.

## Spike 4: DRC on IPC-written copper: PASS
- `kicad-cli pcb drc --format json --severity-all` on the board takes ~0.8 s. Baseline: 139 violations, 148 unconnected items.
- A track created via IPC (deliberately shorting two nets), then `board.save()`, was seen by DRC: +1 `shorting_items`, +1 unconnected, +2 `solder_mask_bridge`, +1 `track_width`.
- Connectivity completeness = `unconnected_items` count in the JSON; violations = `violations` list. Both usable as the success gate.

## Spike 2: executable plugin and packaging: PARTIAL
Verified from KiCad 10.0.8 source:
- `plugin.json` schema: `runtime.type` is `python` or `exec`; actions have `entrypoint`, `show-button`, `scopes`, icons (`api/schemas/api.v1.schema.json`).
- Exec plugins are launched only if the entrypoint file is executable (`IsFileExecutable`); env gets `KICAD_API_SOCKET` and `KICAD_API_TOKEN`; cwd = plugin dir; stdout/stderr are captured and only reported when the process exits (so progress cannot stream through KiCad; our adapter must own its own progress UI).
- Plugin scan paths: PCM third-party dir and `~/.local/share/kicad/10.0/plugins` (user path).
- PCM ZIP extraction preserves the executable bit on non-Windows if the ZIP entry carries it (`pcm_task_manager.cpp`).
- PCM version entries support `platforms` with values `windows`, `macos`, `linux` only (no CPU architecture); a mismatch gives a confirmation warning, not a block.
NOT confirmed:
- A live launch from the GUI. A hello-world exec plugin placed in the user plugins dir did not show a toolbar button under Xvfb; the Tools > External Plugins menu is the legacy SWIG one. Likely needs toolbar customization (Preferences) or a different trigger; to be investigated.
- A leftover test plugin exists at `~/.local/share/kicad/10.0/plugins/hello_exec` (dev container only).

## Spike 3: does the RUDY congestion proxy predict real routing outcomes? RESULT: NOT CONFIRMED
Code and raw output: `spikes/s3_congestion_proxy/` (throwaway; see its README).
Method: 6 demo boards (sonde, pic_programmer, complex_hierarchy, StickHub, multichannel mixer, interf_u; 25-114 footprints, 2 layers). For each, the original plus 9 legal random perturbations (shifts up to 40 mm, 90-degree rotations, no overlaps) = 60 placements. Every placement was routed from scratch by a crude Rust grid A* + PathFinder router (0.4 mm pitch, 2 layers, rectangular outline, zones ignored). RUDY computed per 4 mm bin and compared to routed demand.
Results:
- **Spatial agreement within one placement** (Spearman, RUDY vs routed wire per bin): 0.52-0.85, mean about 0.64. Moderate; useful for locating congested areas, not precise.
- **Ranking placements of the same board** (mean of per-board Spearman, n=10 per board):
  | proxy | vs overflow after 1st routing pass | vs routed wirelength |
  |---|---|---|
  | plain total HPWL | **0.75** | **0.92** |
  | RUDY overflow (best threshold) | 0.46 | 0.49 |
  | RUDY 95th-percentile utilisation | 0.53 | 0.51 |
  RUDY was unstable: on the mixer board it correlated NEGATIVELY (-0.44 to -0.64) with router overflow (spreading parts lowers RUDY density, while router overflow rose with total wirelength), and weak on pic_programmer (0.15-0.52).
- **Plain HPWL beat every RUDY variant** at ranking placements here.
- Speed: a full from-scratch route took 8 ms - 2.8 s per placement (single thread, 0.4 mm grid); 60 routings in seconds. Full routing in the loop is cheaper than feared for boards of this size (not fine-pitch/BGA).
Conclusions:
- Do NOT make RUDY the primary placement cost. Use HPWL + overlap as the base cost; use congestion maps (RUDY or router-derived) for LOCALISING problems and biasing moves, not for ranking.
- Evaluate candidates with the real (fast) router more often than planned; the "routing too slow for the inner loop" risk is lower than assumed, at least for coarse grids.
Caveats (this evidence is weak):
- n=10 per board; perturbations mostly raise HPWL, which inflates HPWL's correlation (a confound).
- Four of six boards routed fully or failed identically in every variant, so the routability outcome (unrouted nets) barely varies: that outcome is essentially untested. Only StickHub varied (0.17-0.52 correlations, flat).
- The router is crude: 20 nets on the mixer never route in any variant, which suggests my obstacle model (zones ignored, rectangular outline, uniform pitch) is not representative. Absolute numbers should not be trusted, only relative trends.
- Not tested: single-layer mode, any-angle routing, real optimized placements (as opposed to perturbed human layouts).
Follow-up if we want a firmer answer: tighter outlines (shrink boards) to create a real gradient of unrouted-net counts, many more variants, and a better router.

## Other environment notes
- KiCad 10.0.8 from `ppa:kicad/kicad-10.0-releases`, plus `kicad-demos`, `xvfb`, `imagemagick`, `xdotool` installed in the dev container with apt.
