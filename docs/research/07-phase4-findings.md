# Phase 4 findings: placement

## What the engine does
1. **Fixed parts** are never moved: locked, no net on any pad (holes, fiducials), touched by locked
   copper, or straddling the board edge (assumed to be an intentional connector).
2. **Legalize:** parts already legal stay; the others go to the nearest legal spot to what they
   connect to. If any part fits nowhere, the layout is returned unchanged.
3. **Anneal:** shift, rotate, jump-to-pin and swap moves. Illegal moves are always rejected; the
   cost is total HPWL only. Same seed and input give the same result in deterministic mode.
4. **Copper:** if anything moved, all unlocked tracks and vias are listed for removal.

Legality is defined once, in `pcb_model::geometry`, and re-checked by the solution verifier.

## Measured (one board, one seed)
KiCad demo `multichannel_mixer-unrouted`, 114 footprints, release build:
0.2 s, 456k moves, HPWL 3350 mm -> 1708 mm.
**The starting layout is not a human-finished one** (53 footprints were off the board or otherwise
illegal), so this ratio says nothing about quality against a designer's placement.

DRC after applying, with zones refilled: no new clearance, hole, mask-bridge or edge errors;
2 `starved_thermal` errors; many new silkscreen warnings (`silk_overlap`, `silk_over_copper`).

## Adapter changes this required
- Moving parts leaves copper-pour fills stale; DRC then reports hundreds of false shorts. The DRC
  gate now refills zones on its temporary copy. The live board is **not** refilled (the user presses
  B), to keep the whole change a single undo step.
- For results that move parts and route nothing, the DRC gate counts only errors, and ignores
  unconnected items and `starved_thermal`. Routed results are gated as before.
- Rule areas that forbid footprints or pads are now passed to the engine as keep-outs. The demo
  board has none, so **this path is not tested against a real KiCad**.

## Not done / known limits
- Not compared against a human placement (next: scramble a finished board and compare HPWL).
- No decoupling-capacitor proximity, grouping, alignment or thermal rules: HPWL alone will place
  parts in ways a designer would reject. Connectors that should sit at an edge must be locked.
- Multichannel placement areas are ignored, so channels are not kept together.
- Silkscreen is not considered.
- No single-layer crossing proxy yet; single-sided routability is not optimized.
- Single chain, single thread. Courtyard arcs and pads are approximated conservatively (pads as
  bounding boxes). No footprint side flipping.
- The initial part-to-net index is O(parts x pins); fine at this size, to be revisited for large boards.
