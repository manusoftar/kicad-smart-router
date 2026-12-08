# Spike 3: does a RUDY congestion proxy predict real routing outcomes? (THROWAWAY)

Not product code. Kept only so the numbers in `docs/research/05-spike-results.md` can be reproduced.

1. `dump_variants.py` (system python3 with SWIG `pcbnew`, KiCad 10.0.8 + `kicad-demos` installed):
   `python3 dump_variants.py <board.kicad_pcb> <outdir> <name>` -> 10 legal placement variants (random shifts/rotations, no bbox overlap, inside outline) as JSON.
2. `router/`: crude 2-layer grid A* + PathFinder router (0.4 mm pitch, rectangular outline, zones ignored).
   Build with `CARGO_TARGET_DIR=<somewhere outside the repo> cargo build --release` (the dev container sets CARGO_TARGET_DIR to /workspaces/Kicad_smart_router/target).
   Run: `router <variant.json> 12 > result.json`
3. `analyze.py` (needs numpy + scipy) computes RUDY and compares against router results. Output of the recorded run: `analysis_output.txt`.
