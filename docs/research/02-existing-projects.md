# 02 - Existing projects survey (placement / routing for KiCad)

Researched 2026-11-24. Repos shallow-cloned and source-inspected (never executed) for the first three;
Freerouting inspected via raw GitHub docs/API (full clone timed out). Star/push data from the GitHub API on 2026-11-24.
Items I could not verify are marked UNVERIFIED.

## 1. Summary table

| Project | Last push / release | Stars | License | Lang | KiCad | Placement | Routing | Rip-up | Vias / multilayer | Reuse as |
|---|---|---|---|---|---|---|---|---|---|---|
| DTU-EKB/KiCad-Autoplace | 2026-09-02 (50 commits) | 4 | MIT | Python core + Electron GUI, shells out to Java FreeRouting 1.9.0 | 10 (bundled pcbnew) | Force-directed seed + SA (translate/rotate/swap), connector-edge, coarse global router, exact planarity test | None own; delegates to FreeRouting; route-feedback re-anneal | only FreeRouting's | Single (B.Cu) or double sided | Ideas + code (MIT); best joint place/route-feedback reference |
| ajokela/pyplacer | 2026-04-24 (1 commit) | 3 | BSD-3 | Pure Python stdlib, ~1.4k LOC | 9 | SA: HPWL + overlap + OOB + probe-route congestion | none (outputs for Freerouting) | n/a | n/a | Small reference baseline only |
| rsixel/KiCadRoutingPlacementTools | fork; last commit 2026-05-06 | 0 | MIT | Python + Rust (PyO3), ~3.6k LOC Rust | 9 and 10 | **none** (name misleading) | Grid A* octilinear, multi-layer, diff pairs, plane vias | yes, progressive N+1 | yes, multilayer | Upstream drandyhaas/KiCadRoutingTools (850 stars, pushed 2026-11-24, MIT) is the real project; reuse router ideas/code |
| freerouting/freerouting | v2.5.0 2026-10-05; pushed 2026-11-23 | 2260 | GPL-3.0 | Java 25 | via DSN/SES (KiCad 6+ plugin) | none | Maze/autoroute + optimizer, rip-up and reroute | yes | yes, multilayer | Subprocess only (license) |

## 2. Per-project findings

### 2.1 DTU-EKB/KiCad-Autoplace  (https://github.com/DTU-EKB/KiCad-Autoplace)
- Student project (DTU Ballerup); MIT; 4 stars, 0 forks, 1 open issue; active Aug-Sep 2026. Immature, single-team.
- Architecture (read `plugin/plugins/autoplace/`): engine.py pipeline = block detection -> seed (force-directed or region floorplan) -> SA refine (anneal.py: nudge, rotate 0/90/180/270, swap; incremental cost) -> legalize. anneal.py separates SEARCH cost (HPWL + overlap + channel + edge + cohesion) from SELECTION cost (HPWL + overlap) - a useful, documented lesson. globalroute.py = pure-Python coarse grid global router (~1 ms / 40 parts) giving congestion and "minimum wire bridges" via min vertex cover of the crossing graph; planarity.py = exact planarity test of the net graph to decide if single-sided is feasible; escape.py/padblock.py/orient.py/topoplace.py for escape and orientation; routing.py shells out to `java -jar freerouting-1.9.0.jar -de x.dsn -do x.ses` using pcbnew `ExportSpecctraDSN`; refinement loop re-anneals congested spots from FreeRouting results.
- Core is pure Python without pcbnew (testable headless); I/O uses KiCad 10 pcbnew. Pinned to old FreeRouting 1.9.0.
- Limits: Python speed; FreeRouting is 10-60 s per call; single-sided support is a feature (wire bridges); small tested corpus; no copyright-clean third-party reuse issue (MIT).
- Closest existing thing to the "joint placement + routability feedback" goal.

### 2.2 ajokela/pyplacer  (https://github.com/ajokela/pyplacer)
- BSD-3, 3 stars, 2 forks, single "initial commit" 2026-04-24; author calls it a weekend project.
- Algorithm (placer.py 541 LOC, congestion.py, initial_place.py): SA minimizing HPWL + overlap + out-of-bounds + congestion from probe routing; heuristic initial placement; J*/H* refs fixed. KiCad 9 file parsed with its own s-expression reader (kicad_pcb.py).
- Self-reported benchmark (README, UNVERIFIED independently): 161-net Arduino Giga shield; Quilter 99.4% routed, pyplacer best-of-64-seeds 93.8%, typical 87-90% via Freerouting. Write-up: https://tinycomputers.io/posts/what-a-commercial-pcb-placer-does-that-my-open-source-one-cant.html
- Useful as a baseline for benchmark comparisons; not as a library.

### 2.3 rsixel/KiCadRoutingPlacementTools  (https://github.com/rsixel/KiCadRoutingPlacementTools)
- It is a GitHub fork of https://github.com/drandyhaas/KiCadRoutingTools (MIT, 850 stars, 125 forks, 68 open issues, pushed 2026-11-24, VERSION 0.15.1 locally). The fork has 0 stars and its latest commit is upstream's (2026-05-06). Despite the name, I found NO placement code; features are routing only. Evaluate upstream instead.
- Algorithms (README + rust_router/src: router.rs, pose_router.rs, dubins.rs, obstacle_map.rs): grid A* with 8-direction (octilinear) moves, via cost, turn cost, layer-cost multipliers, multi-source/multi-target; pose-based A* with Dubins heuristic for diff pairs; net ordering (MPS crossing-based, inside-out for BGA); rip-up and reroute with progressive N+1 blockers and corridor penalties; stub layer swapping; Hungarian target-swap; plane-via placement with Voronoi multi-net planes; length matching; BGA/QFN fanout. KiCad plugin GUI + CLI; reads/writes .kicad_pcb directly (no DSN).
- Performance: claims "~10x faster than Python", ~7x from incremental obstacle cache (README, UNVERIFIED). Grid-based, so resolution/memory tradeoffs; no topological or any-angle routing.
- Good source of Rust grid A* design to learn from; heavy Python orchestration around a Rust core.

### 2.4 freerouting/freerouting  (https://github.com/freerouting/freerouting)
- GPL-3.0; v2.5.0 (2026-10-05), v2.4.1 (2026-09-03), v2.3.0 (2026-08-07), v2.2.4 (2026-05-13). Maintainer says (README) he now limits time to ~4 h/week and releases every 2-3 months; 332k monthly users, 4 sponsors. Bus-factor 1, but still active.
- Runtime: Java 25 required (build.gradle toolchain 25; README says JRE 25 Temurin). Docker images on ghcr.io (amd64/arm64/armv7).
- Interfaces: GUI; CLI `java -jar freerouting.jar -de board.dsn -do board.ses` (headless supported, see docs/command_line_arguments.md); REST API (beta, api.freerouting.app/v1 or self-hosted), Python client `freerouting-client`, MCP server. Inputs: DSN, optional .ses, .rules, .kicad_dru, .kicad_pro, .kicad_pcb (used to recover clearances, zones, min track width that KiCad omits from DSN). Outputs SES, DSN, Fusion .scr.
- Algorithms (from file layout `src/main/java/app/freerouting/autoroute/`, docs): maze-style autorouter with batch passes, rip-up-and-reroute, post-route optimizer, fanout, board scoring (docs/scoring.md), fallback strategies for neck width. I did not read the routing core line-by-line; deep algorithm claims UNVERIFIED.
- README security note about an OpenJDK CVE ("CVE-2026-114938") affecting the Base64 REST path: quoted from the README, UNVERIFIED by me. Relevant only if API server is network-exposed.
- Limitations: no placement; DSN round trip loses KiCad custom rules (partly mitigated above); runtime 10 s to hours; routing-only is not placement-aware.
- Licensing: GPL-3.0. Calling the jar as a separate process (exchange DSN/SES files) is generally accepted as "mere aggregation"; the product can stay permissive if it does not link/embed/ship-modified Freerouting classes in one program. Shipping the jar alongside requires GPL compliance for the jar (offer source, notices). Not legal advice. A Rust program cannot link Java anyway, so subprocess is natural. Do not copy its code.

## 3. Others surveyed

| Item | Facts | Reusable? |
|---|---|---|
| KiCad PNS (interactive router, `pcbnew/router` in KiCad source) | GPL-3.0-or-later (KiCad source; license not re-fetched, from general knowledge, UNVERIFIED here). C++ push-and-shove, walkaround, line placers, diff pairs. Not exposed as headless autorouter. | Only via the running KiCad (IPC API in KiCad 9+, UNVERIFIED details) or Python pcbnew; code is GPL, cannot embed in permissive product. |
| TopoR / Eremex Delta Design | Commercial, topological any-angle router, no preferred directions; imports DSN, PADS, Eagle, P-CAD; free lite edition (amateur, ~125 nets per a forum post, UNVERIFIED). https://en.wikipedia.org/wiki/TopoR | Not open; inspiration for topological routing. gEDA/PCB "toporouter" is an open (GPL) topological router based on Dayan's 1997 thesis. |
| Quilter.ai | Cloud, "physics-driven AI" placement + routing, exports to Altium/Allegro/Xpedition/KiCad (vendor claim), pin-count pricing, free tier claimed. $25M Series B. https://www.quilter.ai/product | Competitor/benchmark; closed. |
| DeepPCB (InstaDeep) | RL router since 2019, reported up to 150 pairs / 2 layers; later RL placement up to 1000 components (trade press). https://instadeep.com/2019/11/instadeep-launches-first-pure-ai-powered-printed-circuit-board-pcb-router/ ; https://hackaday.com/2019/12/01/deeppcb-routes-your-kicad-pcbs | Closed service. |
| arXiv 2602.23540 | Component-centric PCB placement with deep RL (main part fixed, passives around). https://arxiv.org/html/2602.23540 | Idea source (small scope). |
| Chip-design joint place/route | DeepPlace/DeepPR https://arxiv.org/abs/2111.00234 ; Google macro placement https://arxiv.org/abs/2004.10746 and critique https://arxiv.org/abs/2302.11014 ; SRLPlacer https://arxiv.org/abs/2407.18499 | Concepts (congestion in cost) only; IC not PCB. |
| OpenROAD / TritonRoute | BSD-3, 3311 stars, active. Global routing (FastRoute-derived), detailed routing with track assignment, congestion-driven global placement (RePlAce). https://github.com/The-OpenROAD-Project/OpenROAD | License-friendly algorithm reference; grid/gcell-based, preferred-direction assumptions poorly fit PCB. |
| kicad-skip | LGPL-2.1, 230 stars, last push 2024-05 (stale). S-expression editing of KiCad files from Python. | Low (stale; Python). |
| SKiDL | MIT, 1732 stars, pushed 2026-11-09. Python netlist/schematic-as-code; no autoplace of note. | Netlist input source only. |
| Horizon EDA | GPL-3.0, 1331 stars, active. Has own router? UNVERIFIED. | Not reusable (GPL, different format). |
| LibrePCB | GPL-3.0, 3067 stars, active; no autorouter (uses Specctra export to Freerouting, UNVERIFIED). | No. |
| tscircuit / tscircuit-autorouter | MIT, 3065 / 100 stars, very active (TypeScript). https://github.com/tscircuit/tscircuit-autorouter | Possible algorithm reference (MIT). Not deeply inspected. |
| 'kicad-auto-placer', 'PCBFlow' | I could not locate authoritative repos: UNVERIFIED / not found. | - |

### Rust crates (crates.io API, 2026-11-24)
| Crate | Version | License | Use |
|---|---|---|---|
| rstar | 0.14.0 | MIT OR Apache-2.0 | R-tree for obstacle / clearance queries |
| geo | 0.33.1 | MIT OR Apache-2.0 | polygon ops, distances, outline handling |
| i_overlay | 9.2.0 | MIT OR Apache-2.0 | robust polygon boolean/offset (copper clearance inflate) |
| clipper2 (Rust port) | 0.6.1 | MIT OR Apache-2.0 | alternative polygon clip/offset |
| parry2d | 0.31.1 | Apache-2.0 | collision / distance between convex shapes |
| petgraph | 0.8.3 | MIT OR Apache-2.0 | netlist graph, MST, planarity-adjacent algorithms |
| rayon | 1.12.0 | MIT OR Apache-2.0 | parallel multi-seed SA, parallel net trials |
All are permissive and compatible with an MIT/Apache product. Planarity testing crate availability: petgraph has none I could confirm (UNVERIFIED; KiCad-Autoplace implements its own in Python).

## 4. Gaps in the field (relevant to a joint placement+routing product)
- No open tool does true joint placement + detailed routing in one loop. The nearest is KiCad-Autoplace (place, route with FreeRouting, re-anneal congested spots) but at 10-60 s per Freerouting call and with ~4 stars of validation.
- Open routers are either grid-A* (KiCadRoutingTools, octilinear) or maze/rip-up (Freerouting). Topological/any-angle routing is closed-source (TopoR) or old GPL (toporouter).
- Single-sided routing and wire-bridge minimization appear only in KiCad-Autoplace (min vertex cover of crossings, exact planarity).

## 5. Reuse recommendation
1. Routing engine: write own Rust engine; study (read, do not copy GPL) KiCadRoutingTools (MIT, may adapt code with attribution) for grid A*, rip-up N+1 with corridor penalties, net ordering, obstacle cache. Consider a topological/global-routing front-end (gcell capacity à la OpenROAD, BSD-3) for fast routability estimates inside placement.
2. Placement: adopt SA + force-directed seed with the two-tier cost lesson from KiCad-Autoplace (search vs selection cost) and its coarse global-router estimator; port to Rust with rayon multi-seed. pyplacer only as a benchmark baseline (BSD-3 permits reuse but it is tiny).
3. Freerouting: use as an optional external subprocess for benchmarking and a fallback detailed router (DSN in, SES out; needs Java 25). Do not link or embed; do not copy code (GPL-3.0). Ship it, if at all, as a separately downloaded user-installed component.
4. KiCad PNS: not reusable in code (GPL); interact with KiCad through file I/O (.kicad_pcb) or its IPC API, and validate output with KiCad DRC.
5. Geometry: rstar + geo + i_overlay (or clipper2) + petgraph + rayon; all permissive.
6. Benchmarks: use the Freerouting DAC2020 fixtures (in its repo under scripts/benchmark/fixtures, license GPL-3.0 repo, check per-file before redistributing) and pyplacer's Arduino-Giga style comparison for sanity; Quilter as an external reference only.
7. Mitigation of risk: Freerouting is single-maintainer and DSN loses KiCad rules; own router avoids both.
