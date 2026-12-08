# Phase 6 findings: joint placement and routing

## What the engine does
Round 1 routes, in parallel: the user's layout untouched, the legalized layout, and annealed
layouts asking for 0/1/2/4 units of routing space around parts (a soft penalty, scaled by pin
count). While connections are missing, further rounds widen the space around the footprints where
routing struggled. The winner is lexicographic: fewest open connections, then copper length
(a via counts as 3 mm). Stops when complete, after 2 rounds without fewer open connections, or
after 5 feedback rounds. Results do not depend on the thread count (up to 8).

## Results (unrouted nets / nets, seed 1, same router for every column)
| board | designer's placement | tune: Phase 5 -> 6 | scratch+c: Phase 5 -> 6 | time (tune, scratch) |
|---|---|---|---|---|
| sonde xilinx | 0/26 | 0 -> 0 | 0 -> 0 | <1 s |
| pic_programmer | 0/34 | 0 -> 0 | 0 -> 0 | 3 s, 7 s |
| complex_hierarchy | 0/50 | 0 -> 0 | 0 -> 0 | 2 s |
| multichannel_mixer | 0/79 | 1 -> 0 | 0 -> 0 | 53 s, 3 min |
| StickHub | 3/45 | 17 -> 3 (nothing moved) | cannot place | - |
| interf_u | 15/110 | 27 -> 8 | 60 -> 2 | 8 min, 10 min |

StickHub "tune" is from the DRC run after the original-layout candidate was added; the other rows
were measured just before it, and their input layouts are legal so the candidate does not apply.

**Read carefully:** on interf_u the engine's placement routes better than the designer's *with our
router*. The designer's board is fully routed, so this does not show a better board than theirs.

## KiCad DRC after full optimization
No new copper, clearance or courtyard errors on any of the six boards. New silkscreen errors
(`silk_overlap`, `silk_over_copper`) on three whose projects rate them as errors: silkscreen is not
optimized. **`apply_solution(check_drc=True)` therefore rolls back on such projects.** Open decision.

## Limits
- Decoupling, grouping, mechanical and thermal intent are still invisible to the score.
- StickHub: no improvement over routing it as it is, and it cannot be placed from scratch.
- Dense boards take minutes; `max_seconds` bounds the rounds only approximately.
- Feedback is a heuristic (heat from congestion and open nets), tuned on nothing but these boards.
- No placement ECO with incremental reroute: every candidate is routed from scratch.
