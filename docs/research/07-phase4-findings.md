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

## Speed (one board, one seed)
`multichannel_mixer-unrouted`, 114 footprints, release build, before the rule fixes below:
0.2 s for 456k moves.

DRC after applying, with zones refilled (before the rule fixes): no new clearance, hole,
mask-bridge or edge errors; 2 `starved_thermal`; many new silkscreen warnings.

## Benchmark against the designers' placements
`scripts/benchmark_placement.py`: HPWL ratio engine/designer, mean of 3 seeds, lower is shorter.
"tune" starts from the designer's layout, "scratch" from every movable part piled off the board,
"+c" the same with connectors, pots and switches locked.

| board | parts | tune | scratch | scratch+c |
|---|---|---|---|---|
| sonde xilinx | 25 | 0.90 | 1.12 | 0.91 |
| pic_programmer | 63 | 0.80 | 0.76 | 0.84 |
| complex_hierarchy | 68 | 0.64 | 0.61 | 0.83 |
| StickHub | 94 | 0.97 | failed | failed |
| multichannel_mixer | 114 | 0.68 | 0.64 | 0.70 |
| interf_u | 25 | 0.78 | 0.84 | 0.84 |

A shorter HPWL is **not** a better board: routability, decoupling, grouping, mechanical positions
and silkscreen are not measured. Only the mixer's output has been checked with KiCad's DRC.

Problems the benchmark exposed, now fixed:
- kipy 0.8.0 cannot read boards containing reference points; `kicad-python>=0.9.3` is required.
- Extraction failed on footprints with neither courtyard nor pads (logos).
- Courtyards on opposite sides conflicted whenever one part was through-hole. Now only a hole
  inside the other courtyard does (KiCad's `pth_inside_courtyard`).
- Pad clearance used axis-aligned boxes, far too large on parts at 45 degrees. Now pad outlines.
- One part with no legal spot abandoned the whole layout. A part already on the board now stays.

Open: 29 StickHub footprints are still judged illegal in the designer's layout (cause not yet
established; touching courtyards, which we reject, are one candidate), and StickHub cannot be
placed from scratch (dense, and side flipping is not supported).

## Adapter changes this required
- Moving parts leaves copper-pour fills stale; DRC then reports hundreds of false shorts. The DRC
  gate now refills zones on its temporary copy. The live board is **not** refilled (the user presses
  B), to keep the whole change a single undo step.
- For results that move parts and route nothing, the DRC gate counts only errors, and ignores
  unconnected items and `starved_thermal`. Routed results are gated as before.
- Rule areas that forbid footprints or pads are now passed to the engine as keep-outs. The demo
  board has none, so **this path is not tested against a real KiCad**.

## Not done / known limits
- No decoupling-capacitor proximity, grouping, alignment or thermal rules: HPWL alone will place
  parts in ways a designer would reject. Connectors that should sit at an edge must be locked.
- Multichannel placement areas are ignored, so channels are not kept together.
- Silkscreen is not considered.
- No single-layer crossing proxy yet; single-sided routability is not optimized.
- Single chain, single thread. Courtyard arcs are approximated; edge, keep-out and copper checks use
  pad bounding boxes. No footprint side flipping.
- The initial part-to-net index is O(parts x pins); fine at this size, to be revisited for large boards.
