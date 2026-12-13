# Phase 5 findings: routing

## What the engine does
Grid A* (octilinear), multi-terminal nets grown as trees, PathFinder negotiated congestion, then a
rip-up-and-reroute repair. Vias only with two or more layers; none in single-sided mode. Locked
copper is kept and used; all unlocked copper is replaced. Unroutable connections are listed.
The solution verifier re-checks clearance, edge distance, keep-outs, width and connectivity from
geometry alone, without knowing the grid.

## Measured with KiCad 10.0.8 DRC (designer's placement, our routing, seed 1)
No new DRC errors on any of the six demo boards (unrouted nets and `starved_thermal` aside;
warnings not counted).

## Benchmark (`scripts/benchmark_placement.py --route`)
Unrouted nets / nets, vias. Same router for all three placements.

| board | designer's placement | engine "tune" | engine "scratch+c" |
|---|---|---|---|
| sonde xilinx | 0/26, 4 | 0/26, 6 | 0/26, 4 |
| pic_programmer | 0/34, 6 | 0/34, 7 | 0/34, 5 |
| complex_hierarchy | 0/50, 5 | 0/50, 5 | 0/50, 1 |
| StickHub | 3/45, 55 | 17/45, 75 | cannot place |
| multichannel_mixer | 0/79, 51 | 1/79, 120 | 0/79, 70 |
| interf_u | 15/110, 190 | 27/110, 144 | 60/110, 77 |

**Shorter wirelength did not mean more routable.** On the dense boards the engine's placements
have lower HPWL and route clearly worse: the annealer packs parts as tight as legality allows and
knows nothing about routing space.

The designers' own versions of StickHub and interf_u are routed; our router fails to complete them
even on their placement. So both stages are limited on dense boards.

## Problems found by running KiCad's DRC and the benchmark, now fixed
- Copper text/drawings and solder-mask openings were invisible: real shorts. Now per-layer keep-outs.
- Arc tracks and non-through vias were skipped, so they stayed and KiCad re-assigned their nets.
- Teardrop zones, which KiCad regenerates, made every apply on such boards roll back.
- Round pads arrive as polygons a few microns small: 10 um clearance margin in the router.
- A* did not apply congestion to its starting nodes: one `invalid` result (caught by the verifier).

## Limits
- (Fixed later) Each net now uses the track width, clearance and via size of its KiCad netclass.
  A track too wide for the pads it must reach is not necked down: the net is reported unrouted.
- Single-sided routing is weak: some solvable cases are not found.
- Copper pours are not used as connections; GND is routed with tracks. Refill zones after applying.
- Copper or mask drawings inside movable footprints are not modelled.
- No length matching, differential pairs, or via minimisation. Single-threaded.
- Dense boards are slow (up to ~4 minutes here), and `max_seconds` is not enforced inside a single
  search.
- Drawing keep-outs use bounding boxes, which can block more than needed.
- Running the DRC gate is still opt-in (`apply_solution(check_drc=True)`).
