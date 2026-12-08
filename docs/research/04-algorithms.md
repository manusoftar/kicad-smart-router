# 04 - Algorithm Evaluation: Joint PCB Placement + Routing Optimizer (Rust)

Date: 2026-11-24. Scope: general boards (1-sided / 2-sided / multilayer), hard manufacturing constraints.
HARD INVARIANT: a single-sided board never gets a via, jumper, or second copper layer. Enforce this in the
routing graph (only one layer node set exists), not in a penalty term.

Labels: **VERIFIED** = confirmed by a web search/fetch in this session (search-snippet level, not full-paper reading).
**UNVERIFIED** = from background knowledge; cite is the canonical reference but was not re-checked; confirm before relying on numbers.

---
## 1. Placement

| Method | Fit for PCB | Notes / citations | Label |
|---|---|---|---|
| Simulated annealing (TimberWolf lineage; Sechen & Sangiovanni-Vincentelli, JSSC 1985; adaptive cooling e.g. Huang-Romeo-SV 1986, Lam-Delosme) | **Best primary engine**: handles arbitrary polygons, hard constraints, discrete rotations, side flip, non-smooth objectives, trivial to plug in a routability term | Move set: translate (range window shrinking with T), rotate (allowed set only), swap two parts, flip side (2-sided only; mirrors footprint, swaps pad layer), group move (cluster/net-connected), shift-along-row for aligned parts. Cooling: accept-rate-targeted adaptive schedule (target ~44% early -> ~0), reheats, restarts. | UNVERIFIED (TimberWolf); consistent with later evidence that SA is a strong baseline (see RL critique below) |
| Quadratic / force-directed (Spindler Kraftwerk2; SimPL; analytic with B2B net model) | Good for **initial global spread** of 100s of parts; fast (sparse CG solve) | Overlap removal needs spreading forces/legalizer. Polygon shapes approximated by bbox/circles in analytic stage. | UNVERIFIED |
| Electrostatic nonlinear (ePlace, Lu et al., ACM TODAES 2015; RePlAce, Cheng-Kahng-Kang-Wang, TCAD 2019; DREAMPlace GPU) | Best quality at VLSI scale (1e5+ cells). Density via FFT Poisson solve, Nesterov step. RePlAce adds routability via local density/Lagrangian multipliers | Overkill for typical PCB (10^2-10^4 parts, huge size disparity, rectangle-only density model). Useful idea to borrow: smooth density penalty + WA/LSE wirelength for a global stage. | VERIFIED (ePlace/RePlAce descriptions: [ePlace](https://cseweb.ucsd.edu/classes/fa23/cse248-a/papers/placement/ePlaceACM.pdf), [RePlAce/OpenROAD](https://github.com/The-OpenROAD-Project/RePlAce/blob/master/README.md)) |
| Genetic / memetic | Possible as outer elite-population layer (crossover on region-wise placements) | Slow convergence per evaluation; evaluation is expensive for PCB. Use only as population manager over SA runs. | UNVERIFIED |
| Tabu | Cheap local refinement for swap/rotate neighborhoods | Marginal over SA; skip in MVP. | UNVERIFIED |
| Hierarchical / clustering | Needed for scale: cluster by netlist connectivity (hMETIS / FM-style), schematic sheets, user groups; place clusters then refine | Also supports "module" templates (decoupling cap near IC pin). | UNVERIFIED |

Legalization: after global stage, resolve overlap by minimal displacement (sweep + local search, or SA at low T with overlap as hard tier). Overlap tested on **courtyard polygons** (convex decomposition or ear-clipped triangles; use separating-axis tests on convex pieces; Minkowski-inflate by min part clearance).

Arbitrary footprints / constraints:
- Represent each footprint as: pads (shape, layer mask, net), courtyard polygon, keep-out polygons (copper/via/component), height. Pre-compute rotated/flipped variants (orientations x sides) once -> inner loop only translates + table lookup.
- Locked parts: excluded from move set but remain obstacles. Orientation restrictions: per-part allowed-rotation bitmask. Board outline: polygon containment test, parts must be inside minus edge clearance. Keep-out zones: polygon-polygon intersection tier-0 violation.
- Two-sided: flip = mirror pad geometry and swap layer; through-hole parts occupy both sides' courtyards. Single-sided: flip move disabled, only top copper layer exists.

### Routability-driven placement and congestion estimation
- **RUDY** (Spindler & Johannes, DATE 2007): per net, wire density = (w+h)/(w*h) spread uniformly across net bbox; sum into a grid. O(nets x bins covered), no routing model needed. **VERIFIED** ([TUM portal](https://portal.fis.tum.de/en/publications/fast-and-accurate-routing-demand-estimation-for-efficient-routabi/)).
- **FLUTE** (Chu & Wong, TCAD 2008): lookup-table RSMT, optimal for degree <= 9, nearly as fast as rectilinear MST. Use for HPWL-to-Steiner wirelength and for probabilistic L/Z-shape demand. **VERIFIED** ([DBLP](https://dblp.dagstuhl.de/rec/journals/tcad/ChuW08.html)).
- Probabilistic (Lou et al. ISPD 2001 style) L/Z-route demand: more accurate than RUDY, ~2-5x cost. UNVERIFIED.
- Global-router-based estimate (coarse grid maze/PathFinder with few iterations): most accurate, 10-100x RUDY cost; use periodically, not per move.

Inner-loop speed guidance (UNVERIFIED estimates, to be benchmarked):
- Per move, incremental HPWL over nets of moved parts only: ~O(deg) ~ 1 us.
- Incremental RUDY: subtract old/add new bbox rectangles for affected nets on a grid using 2D prefix-sum-free "rectangle add" with a difference array lazily flushed; ~ few us. Evaluate congestion cost only over touched bins.
- Overlap/clearance check via uniform grid or R-tree on courtyards: ~ 1 us.
- Target 0.5-2 M moves/s/thread on <=500 parts. Full global-route estimate every N (e.g. 1e5) moves or at temperature plateaus.

**Single-layer-specific placement proxy (important)**: for 1-sided boards RUDY is insufficient; add a **planarity/crossing proxy** (Section 2.5): count of crossings between net MST/Steiner straight-line topologies (segment-intersection counting with grid index). Crossings must reach 0 (modulo jumper-free resolution by placement).

---
## 2. Routing

### 2.1 Path search
- Lee/Moore BFS (Moore 1959, Lee 1961): complete on a grid, O(cells). Hadlock (1977) detour-number search: fewer expansions. A* with Manhattan/octile heuristic is the practical default. UNVERIFIED (classical).
- Grid vs gridless: grid router easiest and deterministic but needs pitch = min(width+clearance) and mishandles mixed pad pitches/off-grid pads (fine pitch QFN/BGA). Gridless/shape-based: obstacles inflated by (clearance + half track width), search on corner/visibility graph or "expansion rooms" (Freerouting-style). Freerouting: Java, Specctra DSN in / SES out, GPL-3. **VERIFIED** ([freerouting/freerouting](https://github.com/freerouting/freerouting/)); the shape-based/rip-up internals were NOT found in search -> **UNVERIFIED** (read source before copying design; GPL implications for a Rust port).
- KiCad PNS (push-and-shove) is interactive, shape-based with walk-around/shove and is GPL; not an autorouter. UNVERIFIED in detail.
- Topological routing (constrained Delaunay triangulation of pads + rubber-band wires, e.g. Specctra's "topological" claims, TopoR): enables any-angle, high completion on dense boards, but heavy to implement; searches did not confirm literature (UNVERIFIED). Defer to "advanced".
- Recommended: **hybrid**. Grid-based A* on a fine, clearance-correct grid for MVP (inflate obstacles by exact pad shapes rasterized conservatively; use per-net-class width/clearance maps), then gridless cleanup/shortening (any-angle 45/any-angle post-pass using visibility checks against inflated obstacle polygons). 45/90 as a constraint set: octilinear moves in A* with corner-cut check. Any-angle: Theta*/visibility graph in post-pass.

### 2.2 Obstacle inflation with real pad shapes
Minkowski-expand each foreign-net copper shape by (clearance(netclass pair) + track_width/2). Track then = a point; check segment vs inflated polygons (index with R-tree/grid). For vias: radius + clearance. Same-net shapes are not inflated. Keep per-layer separate inflated sets. Hole-to-hole, copper-to-edge, annular ring and min-drill are static pre-checks.

### 2.3 Multi-terminal nets
MST (Prim on pad distances) as initial topology, then route each MST edge with A* from the existing partial tree (multi-source A*, tree = source set) -> "incremental Steiner". Steiner improvement: FLUTE/1-Steiner for estimation only; route actual connections with tree-as-source search. UNVERIFIED (standard practice).

### 2.4 Congestion negotiation / rip-up and reroute
**PathFinder** (McMurchie & Ebeling, FPGA 1995): iterate; all nets routed, with shared-resource cost = (base + history) x present-sharing penalty, history grows each iteration; converges to conflict-free. **VERIFIED** ([DOI](https://www.doi.org/10.1145/201310.201328), [lecture notes](https://www.esa.informatik.tu-darmstadt.de/archive/twiki/pub/Lectures/AlgorithmenImChipEntwurfDe/router-pathfinder.pdf)). Applies directly: graph nodes = grid cells x layer (capacity 1 for exclusive copper; fractional occupancy in coarse global grid). Rip-up order: failed/most-congested nets first; randomized tie-breaking with seeded RNG for determinism.
Global + detailed split: coarse GCell grid with capacity from track pitch (global route via PathFinder on GCell graph) -> corridors -> detailed A* restricted to corridor. Needed above ~1000 nets; not for MVP.

### 2.5 Layer assignment, vias, single-layer theory
- Multilayer: layer assignment is joint with routing in the 3D grid graph (via edges with cost + via-obstacle area). Via minimization as post-pass (move vertical transitions, remove redundant vias). Via types (through/blind/buried) = optional edge classes by stack-up.
- **Single-layer (planar) routing**: nets are routable on one layer iff there exists a planar embedding where all nets' pins connect without crossing, with pads/obstacles as fixed "holes". General planar-graph construction with obstacles is NP-hard per one cited source ([core.ac.uk thesis](https://core.ac.uk/download/4826802.pdf)): **VERIFIED snippet**. Exact polynomial-time max-planar single-layer routing was given via longest-path-with-forbidden-pairs formulation in an ICCAD 2004 paper ([computer.org](https://computer.org/csdl/proceedings-article/iccad/2004/87020822/12OmNvpw7gP)) **VERIFIED snippet**, restricted setting (escape/ordered). Pin order drives layer count (escape routing; [UCR TCAD'17](https://webarchive.ucr.edu/public/archived-sites/microfluidics.cs/microfluidics.cs.ucr.edu/media/371/tcad17-pcb_escape_routing4429.pdf)) VERIFIED snippet.
- Unroutable-on-one-layer causes: (a) two nets with interleaved pin order around a closed boundary (K3,3-like crossing; e.g., 4 pins around a ring component, nets A-C and B-D with both inside the outer face); (b) net enclosed by a ring of another net's pads/traces; (c) component body/keep-out splitting the free space; (d) through-hole or large pad blocking channels; (e) insufficient channel width at fine-pitch pins.
- Placement fixes (searched and applied as moves): **rotate** a part (cyclic shift of pin order seen from other parts), **mirror (only if footprint allows and no flip side; for single-sided, mirroring a symmetric footprint is allowed as an in-plane reflection, not a layer flip)**, **swap** parts to untangle crossings, **pin/gate/swap-group equivalence** (swap functionally equivalent pins/gates, e.g. resistor pack lines, passives' pad 1/2 for 2-terminal symmetric parts, connector rows if user allows), moving part out of ring of another, making channel wider. Implement via crossing-count objective on straight Steiner topologies + faces-of-planar-graph analysis; routing failure then yields a "blocking set" of nets/parts to target moves.
- Single-sided hard rule: routing graph has exactly one layer; no via edges; zero-ohm jumpers must not be auto-inserted (only a *report* suggesting designer changes). Test: property test asserting output has 0 vias and all copper on one layer.

---
## 3. Joint optimization

Coupling architecture (recommended):
1. Outer placement (SA) with fast proxies: HPWL + RUDY/probabilistic congestion + (1-sided) crossing count.
2. Periodically (every temperature step or when best-so-far improves materially) run a **coarse global route** and a **time-bounded full route** on the elite candidate; convert failures into a **penalty heat map** (cells where nets failed/overflowed, history costs, blocked-net counts) fed back into the congestion term (as in routability-driven RePlAce style inflation; analogous cell-inflation, UNVERIFIED). Also feed failed-net endpoints into move proposal bias (pick parts attached to failed nets with higher probability).
3. Final: full route + rip-up/reroute + DRC repair; local placement micro-adjust (nudge parts, "placement ECO") on remaining failures, then re-route only affected nets (incremental).

Lexicographic scoring prevents tradeoffs among tiers (compare tuples, not weighted sums; within tier use weighted sums normalized). Maintain an **elite archive** (top-K diverse placements, diversity by placement-distance) plus Pareto front on (unrouted nets, DRC count, length, vias, area/congestion) for user display; restart SA from elites (population-based).

RL/learning approaches:
- DeepPCB (InstaDeep): cloud RL router launched 2019 (beta, ~150 pairs, 2 layers, 24h turnaround), DSN in; later "Pro" with placement claimed (<=1000 components, 2200 pins). Sources are marketing/trade press -> performance **UNVERIFIED**; scope claims conflict. ([InstaDeep](https://instadeep.com/2019/11/instadeep-launches-first-pure-ai-powered-printed-circuit-board-pcb-router/), [PCD&F](https://www.pcdandf.com/pcdesign/index.php/editorial/menu-new-indust-prod/17292-instadeep-releases-deeppcb-ai-pcb-routing-platform)).
- AlphaChip (Mirhoseini et al., Nature 2021; macro placement): contested. Cheng-Kahng-Kundu-Wang-Wang "An Updated Assessment of RL for Macro Placement" found SA and human baselines superior at lower resources ([arXiv 2302.11014](https://arxiv.org/pdf/2302.11014v3)); Google rebuttal ([arXiv 2411.10053](https://arxiv.org/html/2411.10053v1)). **VERIFIED that dispute exists**; neither side adjudicated here.
- Verdict: **not practical for MVP**: no public PCB training sets, large compute, generalization to arbitrary polygons/constraints weak, nondeterministic. Practical learning hooks later: learned congestion predictor (RouteNet-style from RUDY features; UNVERIFIED), bandit/online tuning of SA move probabilities and PathFinder parameters.

---
## 4. Scalability

- Spatial indexes: uniform grid hash for courtyards/pads at fine scale (O(1) updates; best for dynamic placement inner loop); R-tree (`rstar` crate) for static obstacle polygons and track segments in gridless routing; BVH optional. Per-layer indexes. UNVERIFIED (engineering judgment).
- Incremental routing: keep routed state per net; when a part moves, rip up only nets touching it, plus nets whose copper intersects its new courtyard/inflated area; re-route with current history costs. Cache: inflated obstacle sets per (net class, layer), pad geometry per orientation, A* heuristic tables.
- Parallelism (rayon): evaluate K candidate moves / K independent SA chains per thread with separately seeded `SmallRng`; **determinism**: fixed seed per chain index, fixed reduction order (collect to Vec, choose by (score, chain_id)), no work-stealing-dependent order effects, no floating-point reductions across variable partitions (use integer nm coordinates and fixed-point scores). Routing parallelism: partition nets by non-overlapping bboxes batches (like parallel PathFinder, deterministic batch commit order). Never parallelize inside a net's A*.
- Hierarchical partitioning: cluster -> place regions -> route per region + inter-region global route.
- Time budgets / anytime: every stage is an iterator returning best-so-far valid state; `Instant` deadline + max-iteration counters (not wall-time in deterministic mode; offer "deterministic iteration budget" mode); always keep best complete solution; checkpoint archive.
- Units: integer nanometers (i64) geometry, exact predicates for clearance (avoid float robustness bugs).

---
## 5. Recommendation

### 5.1 Staged pipeline
**MVP (stage 0-2)**
0. Import (KiCad board / DSN) -> normalized model, integer nm, orientation variants precomputed. Validate hard constraints and mark single-sided mode.
1. Initial placement: quadratic/force-directed spread (or greedy connectivity clustering) + legalization (courtyards, outline, keep-outs, locked). ~O(n log n).
2. SA refinement: moves translate/rotate/swap/(flip if 2-sided); cost = HPWL + overlap/violation hard penalties + RUDY + (1-sided) crossing count. ~1e6 moves/s/thread.
3. Grid A* router, PathFinder negotiation, MST+tree-source multi-terminal, per-layer 3D grid (vias only if >=2 layers), exact inflation. Complexity per net ~O(E log V) on its search window; PathFinder ~10-50 iterations.
4. Scoring + DRC check + elite archive + report. Deterministic seeds.

**Advanced**
5. Global/detailed route split with GCell capacity; layer assignment pre-pass.
6. Routing-failure heat-map feedback into SA; failure-guided move bias; placement ECO.
7. Gridless any-angle shortening/45 post-pass; via minimization; pin/gate swap.
8. Topological/CDT router (high risk); length matching/diff pairs (as constraints).
9. Learned congestion predictor / parameter tuning.

### 5.2 Data structures
`Board{layers, outline: Polygon, stackup}`; `Part{footprint_variants[orient][side], pose, locked, allowed_orient}`; `Net{pins, class}`; per-layer `ObstacleIndex` (grid + rstar); `RoutingGraph` (grid cell arrays with `occupancy: u16`, `history: f32`; implicit neighbors); `Solution{placement, routes: Vec<Path>, score: Score}`; `Archive`.

### 5.3 Lexicographic score (smaller is better; compare tuples)
- T0 hard-invalid (reject, never archived as complete): part overlap, outside outline, keep-out violation, locked/orientation violation, single-sided with via/second layer (impossible by construction, assert).
- T1 `unrouted_nets` count (then `unconnected pins`).
- T2 `drc_violations` (clearance, width, annular ring, drill, edge), weighted by severity.
- T3 `congestion_overflow` / near-violation margin (soft robustness; thresholded).
- T4 `total_track_length` + `via_count` x w_via (+ bends/acute angles).
- T5 tie-breakers: board area/bbox, decap distance, user soft constraints, determinism hash.
Intermediate (placement-only) tiers: overlap -> crossing_count (1-sided) -> est. congestion overflow -> HPWL.

### 5.4 Highest risks
1. Single-layer routability: planar embedding failure is combinatorial; placement-to-routability feedback may not converge. Mitigate with crossing proxy + pin/gate swaps + explicit unroutable-reason reports.
2. Geometry robustness (exact clearance with arbitrary polygons, arcs, thermal/zone fills).
3. Evaluation cost: full route inside the loop too slow; proxy-to-real correlation of RUDY on PCBs unvalidated.
4. Gridless/topological router complexity.
5. Determinism with parallelism.
6. Licensing if borrowing Freerouting/KiCad (GPL).
7. Fine-pitch BGA/QFN escape needing dedicated escape routing.

### 5.5 Benchmark plan (public sets: all UNVERIFIED availability, check licenses)
- Specctra DSN boards used by Freerouting/autorouter community (e.g., Freerouting test boards; DSN archives in autorouter repos) - not confirmed this session.
- KiCad demo projects shipped with KiCad (`demos/`), plus open-hardware boards on GitHub (Arduino-class, Raspberry Pi HATs, Adafruit/SparkFun, OLIMEX) exported to DSN/kicad_pcb; use their *original netlists* with parts scrambled.
- Synthetic generators: random netlists with controlled Rent exponent, size 10-2000 parts, 1/2/4/8 layers, ring/BGA/QFP/DIP footprints; **planted-solution generator** (generate a routed board, strip placement/routing, optimizer must recover feasibility) - especially for single-sided (planted planar solutions).
- VLSI proxies for placement components: ISPD/DAC/ICCAD contest benchmarks (e.g., ICCAD-2012, DAC-2012 mentioned in RePlAce results, VERIFIED mention).
- Metrics: completion rate (nets/pins), DRC count (via KiCad DRC as ground truth), time-to-first-complete, anytime curve (score vs time), total length ratio vs reference human layout, via count, HPWL, proxy correlation (RUDY vs final overflow, Spearman), determinism (bit-identical repeat), scaling exponent, single-sided violations (must be 0), memory.
- Baselines: Freerouting on same placement; human layout; SA-only with HPWL; ablation of each tier/proxy.

---
## References (verified this session via search)
- Spindler & Johannes RUDY: https://portal.fis.tum.de/en/publications/fast-and-accurate-routing-demand-estimation-for-efficient-routabi/
- Chu & Wong FLUTE: https://dblp.dagstuhl.de/rec/journals/tcad/ChuW08.html
- McMurchie & Ebeling PathFinder: https://www.doi.org/10.1145/201310.201328
- ePlace: https://cseweb.ucsd.edu/classes/fa23/cse248-a/papers/placement/ePlaceACM.pdf ; RePlAce: https://github.com/The-OpenROAD-Project/RePlAce/blob/master/README.md
- Freerouting: https://github.com/freerouting/freerouting/
- DeepPCB: https://instadeep.com/2019/11/instadeep-launches-first-pure-ai-powered-printed-circuit-board-pcb-router/
- AlphaChip dispute: https://arxiv.org/pdf/2302.11014v3 ; https://arxiv.org/html/2411.10053v1
- PCB planar/escape routing: https://core.ac.uk/download/4826802.pdf ; https://computer.org/csdl/proceedings-article/iccad/2004/87020822/12OmNvpw7gP
