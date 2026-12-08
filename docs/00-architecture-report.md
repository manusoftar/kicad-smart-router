# Phase 1: Technical Architecture and Research Report

Status: DRAFT FOR REVIEW. No production code has been written.
Date: 2026-11-24. Target: KiCad 10.0.8.
Detailed evidence, URLs and VERIFIED/UNVERIFIED labels are in `docs/research/01..04-*.md`.
Labels used here: **[V]** verified from primary source, **[U]** unverified or from secondary source, **[R]** recommendation.

---

## 0. Executive summary

1. **Integrate through the KiCad IPC API, not SWIG pcbnew.** SWIG and action plugins are deprecated since 9.0 and planned for removal in 11.0 [V]. IPC is the supported long-term path [V].
2. **Challenge to the brief: use a Rust sidecar executable, not an in-process PyO3 module, as the primary engine boundary.** KiCad 11 drops its bundled Python [V, maintainer statements], so a PyO3 wheel cannot rely on a known interpreter or ABI. IPC is already out-of-process, so in-process calling gains no speed. The Rust core stays free of PyO3. A thin PyO3 `abi3` wrapper is optional, for scientific-style Python use and tests. The `import pcb_optimizer` API in the brief is still delivered, backed by either transport.
3. **Python stays thin.** It handles the IPC adapter (`kipy`), board extraction, config, progress and applying results in one undoable commit. Rust does everything computational.
4. **No existing tool does true joint placement and detailed routing** [U, survey]. Nothing is worth embedding. Reuse ideas and permissively licensed code only. Freerouting (GPL-3) is a benchmark/fallback subprocess, never linked or copied.
5. **Core algorithm:** force-directed seed, then multi-seed simulated annealing with a routability proxy, then a grid A* router with PathFinder negotiated rip-up and reroute, then routing feedback into placement. Candidates are ranked by a **lexicographic** score, never a weighted sum across tiers.
6. **Single-sided is enforced structurally:** one layer in the routing graph, no via edges, and a final validator that fails the run on any violation.
7. **Validation:** all results are checked with `kicad-cli pcb drc --format json` on a saved copy. IPC has no DRC call [V].
8. **Biggest risks:** single-layer routability feedback may not converge, geometry robustness, inner-loop evaluation cost, and IPC feature gaps.

---

## 1. KiCad 10.0.8 integration capabilities and limitations

**Versions.** KiCad 10.0.0 released 2026-03-20; 10.0.8 released 2026-10-30, the newest release found [V]. No KiCad 11 release date was found [U]. `kipy` (kicad-python) is 0.8.0 on PyPI, Python >=3.9, and master is already 0.9.0.dev0, so it is pre-1.0 [V].

**IPC API** [V from source]:
- Transport: protobuf over NNG (`ipc://api.sock`; Unix socket on Linux/macOS, named pipe on Windows).
- The server is **off by default** (`api.enable_server=false`). The user must enable it. In 9 and 10 it needs a running GUI; headless `kicad-cli` IPC is announced for 11.
- Supported on the board: read items, nets, netclasses, stackup, design rules (including custom rules); create/update/remove tracks, vias, footprints, zones; commits as undo transactions (`begin_commit`, `push_commit`, `drop_commit`); selection, save, revert, `refill_zones`, `flip_items`, `run_action`.
- Missing: **no DRC trigger** (only `InjectDrcError`), no DSN/SES RPC, no autorouter call.
- Plugins: `plugin.json`; KiCad builds a per-plugin venv and installs `requirements.txt`; executables with an arbitrary command line are also allowed [V]. PCM packaging of IPC plugins is only partly documented (`runtime: "ipc"` since 9.0.1) [V]; the platform-filter mechanism is [U].

**Legacy SWIG pcbnew** [V]: still shipped in 10.0.8, with a DeprecationWarning on import; removal planned for 11.0. Action plugins live in the same layer. Native modules and extra packages are tied to KiCad's bundled Python (vcpkg pin 3.11.5 in the 10.0.8 source [V]; actual installer Python per OS not confirmed [U]; a Windows 10.99 nightly contains python312.dll [U]).

**DRC** [V]: `kicad-cli pcb drc` exists in 10.0.8 with `--format json`, `--refill-zones`, `--exit-code-violations`, `--severity-*`. It works headless on a saved file.

**Board file** [V]: format version 20260206, read strictly. File editing is only safe offline, never while KiCad has the file open.

**Single-sided boards** [V]: KiCad requires an even copper layer count (>=2). A "single-sided PCB" is a 2-layer board where we only use one copper layer. This is a convention **we enforce**, not something KiCad enforces. Component side (front/back) and copper side are separate fields in the config.

---

## 2. Comparison: `pcbnew` scripting vs IPC API

| Criterion | SWIG pcbnew | IPC (`kipy`) |
|---|---|---|
| Status | Deprecated; removal planned in 11 [V] | Official, growing, pre-1.0 [V] |
| Process model | In-process inside KiCad's Python | External process, needs running GUI with server enabled |
| Native modules | Tied to bundled Python ABI | Not an issue; plugin venv or executable |
| Undo | Manual | One commit = one undo step |
| Board read/write | Broad | Broad for tracks/vias/footprints/zones; gaps possible |
| DRC | Not verified [U]; use kicad-cli | Not via IPC; use kicad-cli |
| Future-proofing | Poor | Good; versioned API, `check_version()` |
| Cross-platform | Bundled Python differs by OS | Socket/pipe handled by `kipy` |
| User friction | Plugin menu | User must enable API server once |

Verdict: IPC wins on every long-term criterion. Its costs are the enable-server step and pre-1.0 API churn, both manageable.

---

## 3. Recommended integration architecture

```
 KiCad 10 GUI (IPC server enabled)
        ^  protobuf/NNG
        |
 +------+-----------------------------+
 | Python adapter  (IPC plugin, kipy)  |  extract board -> Design JSON/binary
 |  - read board, config, progress UI  |  apply Solution in ONE commit
 |  - snapshot/restore, version gate   |  save copy -> kicad-cli DRC
 +------+-----------------------------+
        |  stdin/stdout NDJSON (or file) : Design in, progress + Solution out
        v
 +------------------------------------+
 | Rust engine (sidecar executable)   |  KiCad-agnostic crates
 |  geometry | index | placement |    |  deterministic, seeded, cancelable
 |  router | scoring | orchestrator   |
 +------------------------------------+
```

Rules:
- **Rust core has no KiCad and no PyO3 dependency.** Input is a neutral `Design` schema (versioned).
- **Original recoverable:** before any write, snapshot (save a `.kicad_pcb` backup and keep the original item state in memory). Apply results in a single commit so one undo reverts everything. If anything fails, `drop_commit`.
- **No silent success:** the adapter runs `kicad-cli pcb drc` on a saved copy and reports success only if connectivity is complete and violations are zero. Otherwise it reports the remaining unrouted nets.
- **Pin versions:** KiCad 10.0.x and a tested `kipy` 0.8.x; gate with `check_version()`.
- **Fallback path (offline/CI):** the same engine reads `.kicad_pcb` through a Rust or Python parser for benchmarks and headless tests (no GUI).

---

## 4. Python/Rust interoperability strategy

| Option | Pros | Cons |
|---|---|---|
| **Sidecar executable (recommended primary)** | No Python ABI problem; works for KiCad 11 with user-supplied Python; cancel = kill process; progress = NDJSON; crash isolation | Per-platform binary distribution; unsigned-binary friction (SmartScreen/AV, macOS notarization) [U] |
| PyO3 + maturin `abi3-py39` | Matches the `import pcb_optimizer` ideal; zero-copy possible | Needs host interpreter; abi3 not for free-threaded Python (`abi3t` needs 3.15+) [V]; interpreter uncertainty in KiCad 11 |
| cffi/ctypes C ABI | No Python ABI dependency | Manual FFI, weaker ergonomics |
| WASM | Portable | Weak parallelism and performance fit |

[V] versions at time of research: PyO3 0.30.1, maturin 1.16.0, `allow_threads` is now `Python::detach`, Rust stable 1.100.0 (official blog not fetched [U]).

Recommendation: ship the sidecar first. Keep a stable Python facade `pcb_optimizer.Optimizer(...).optimize(design)` that today spawns the sidecar. Add an optional PyO3 `abi3-py39` crate that exposes the same API in-process, for tests and non-KiCad Python use. One boundary crossing per run (Design in, Solution out), with progress callbacks or NDJSON lines.

---

## 5. Cross-platform build and packaging strategy

- **Release builds on native GitHub runners:** windows-x64 (msvc), ubuntu-x64 (manylinux 2_28 if wheels), later ubuntu-arm64, macos-arm64, macos-x64 [V as capability].
- **cargo-xwin** from the Linux dev container for Windows smoke builds and wine-based tests only [V feasible; not for releases].
- Static CRT on Windows (`+crt-static`) [U details]; avoid OS-specific crates; `rayon` is the only threading dependency.
- **PCM package:** ZIP with `metadata.json` and `plugins/` [V]. Whether PCM filters per-platform is [U]. Fallback: one ZIP containing `bin/<triple>/engine[.exe]` and a launcher that selects the binary at runtime. Executable-bit preservation in PCM ZIPs is [U]; the launcher should `chmod +x` on first run.
- **Plugin side:** the Python adapter ships as pure Python (`kipy` plus protobuf via the plugin venv). No compiled Python modules, so no per-ABI builds.
- CI matrix: build, unit tests, benchmark smoke, and a KiCad 10.0.8 headless DRC job on Ubuntu (KiCad via `ppa:kicad/kicad-10.0-releases`, which has a noble index [V]; IPC works under Xvfb [V for 9]).

---

## 6. Existing projects worth reusing

| Project | Status | License | Verdict |
|---|---|---|---|
| DTU-EKB/KiCad-Autoplace | Pushed 2026-09; 4 stars; student project | MIT | Closest to joint P&R: SA + congestion + planarity test + FreeRouting loop. **Reuse ideas** (two-tier cost, planarity/bridge reasoning), not code architecture. FreeRouting calls take 10-60 s each. |
| ajokela/pyplacer | One commit, April 2026 | BSD-3 | Weekend baseline; ignore except as a comparison. |
| rsixel/KiCadRoutingPlacementTools | Fork; no placement code found | MIT | Evaluate upstream **drandyhaas/KiCadRoutingTools** (MIT, ~850 stars): Rust grid A*, rip-up, net ordering. **Reference and possible code reuse** (MIT). |
| freerouting/freerouting | v2.5.0, 2026-10-05; maintainer ~4 h/week | GPL-3.0 | **Benchmark baseline / optional subprocess only.** Needs Java 25. Never link or copy. |
| KiCad PNS router | Part of KiCad | GPL [U] | Not reusable headless. Study only. |
| OpenROAD | Active | BSD-3 | Algorithm reference (global routing, congestion-driven placement). |
| TopoR, Quilter, DeepPCB | Commercial/closed | n/a | Competitive context only. |
| Rust crates | rstar, geo, i_overlay, clipper2, petgraph, rayon (MIT/Apache); parry2d (Apache) | permissive | Use. |

Gap: no open tool performs true joint placement and detailed routing. KiCad-Autoplace and the claims of DeepPCB are the nearest, with limited evidence. Caveat: the survey did not read Freerouting's routing core line by line and could not locate "kicad-auto-placer" or "PCBFlow" [U].

---

## 7. Recommended placement and routing algorithms

Evidence note: RUDY, FLUTE, PathFinder, ePlace/RePlAce and NP-hardness of single-layer routing were confirmed at snippet level only; TimberWolf, Lee/Hadlock and topological routing material is background knowledge [U].

**Pipeline (MVP, then advanced):**
- **Stage 0, normalize.** Integer-nanometre geometry. Precompute each footprint's orientation and side variants and its obstacle shapes. Single-sided mode: one layer in the routing graph and no via edges.
- **Stage 1, seed.** Quadratic/force-directed spread or connectivity clustering, then legalize on courtyard polygons (convex decomposition, separating-axis tests) honouring outline, keep-outs, locked parts and orientation masks.
- **Stage 2, simulated annealing.** Moves: translate, rotate, swap, flip side (two-sided only), group moves. Cost: HPWL (FLUTE for small nets) as the base, overlap penalty, RUDY only as a secondary/localising term (spike 3 found it unreliable for ranking), and on single-sided boards a Steiner-topology crossing count. Target ~1M moves/s/thread through incremental per-net and per-bin updates on a uniform grid.
- **Stage 3, routing.** Grid A* with octilinear moves, obstacle inflation by clearance + half track width, MST-based multi-terminal nets, PathFinder negotiated congestion for rip-up and reroute. Vias exist only when 2 or more routable layers are enabled.
- **Stage 4, joint loop.** Periodic coarse global route plus a time-bounded full route on elite candidates. Failed nets and the parts blocking them produce a congestion heat map that biases SA moves toward the offending parts. Keep an elite archive; finish with a placement ECO and incremental reroute.
- **Advanced:** global/detailed split with GCells, any-angle shortening, via minimization, pin/gate swap, topological (constrained Delaunay) router, learned congestion predictor.

**Scoring: lexicographic tuple, never a weighted sum across tiers:**
T0 hard-invalid (overlap, outside outline, keep-out, locked, orientation) is rejected; T1 unrouted nets; T2 DRC violations; T3 congestion overflow; T4 length + vias + bends; T5 tie-breakers (area, soft constraints, determinism hash). This matches the brief: a longer fully valid solution always beats a shorter incomplete one.

**Single-layer theory.** A net list is unroutable on one layer when interleaved pin order around a ring forces crossings, one net is enclosed by another's pads, a body or keep-out splits free space, or a channel is too narrow. Placement fixes: rotate, swap parts, swap equivalent pins/gates, mirror symmetric footprints in-plane, move a part out of an enclosing ring. Routing failures must report the blocking set of nets and parts so moves can target it.

**Rejected for MVP:** genetic algorithms (poor fit for incremental cost), tabu (possible later as a local polish), and RL (no public PCB training sets, high compute; the AlphaChip-vs-SA dispute shows the evidence is contested) [V]. Hooks for a learned congestion model remain.

---

## 8. Scalability strategy

- Spatial indexes: uniform grid for the dynamic placement loop; R-tree (`rstar`) for static obstacles.
- Incremental evaluation (per-net, per-bin) and caching of footprint variants and inflated obstacles.
- Parallelism: independent SA chains with fixed per-chain seeds and fixed reduction order; route batches of non-overlapping bounding boxes with deterministic commit order; never parallelize inside one A*.
- Hierarchical optimization for large boards: cluster by connectivity, place clusters, then refine.
- Budgets: iteration-count budgets in deterministic mode, wall-clock deadlines otherwise. Anytime behaviour: always keep the best complete solution so far.
- Reproducibility: seeded RNG; the same input and seed give a bit-identical output in deterministic mode.

---

## 9. Technical risks

| # | Risk | Severity | Mitigation |
|---|---|---|---|
| 1 | Single-layer planarity failures may not converge under place-to-route feedback | High | Planarity/crossing proxy in SA; blocking-set feedback; planted-solution benchmarks; honest unroutable reports |
| 2 | Geometry robustness (arbitrary polygons, arcs, zones, exact clearance) | High | Integer nm geometry; conservative inflation; KiCad DRC as ground truth; property tests |
| 3 | Inner-loop cost and proxy quality | Medium (reduced by spike 3) | Spike 3 (weak evidence, see 05-spike-results.md): RUDY did NOT beat plain HPWL at ranking placements (Spearman about 0.5 vs 0.75-0.92) and was unstable; a crude full route took only 8 ms-2.8 s per placement. So: HPWL + overlap as base cost, congestion maps only to localise problems, and run the real router on candidates far more often than first planned. Re-test with a better router and tighter boards. |
| 4 | IPC gaps or churn (pre-1.0, no DRC RPC, server off by default) | Medium | Pin versions; `check_version()`; kicad-cli DRC; onboarding doc; file-based fallback |
| 5 | Sidecar distribution friction (unsigned binaries, PCM platform handling) | Medium | Test PCM early; launcher with `bin/<triple>/`; signing later |
| 6 | KiCad 11 changes (SWIG removal, bundled Python, headless IPC) | Medium | IPC-only design; sidecar |
| 7 | Determinism under parallelism | Medium | Fixed seeds, fixed reduction order |
| 8 | GPL contamination (Freerouting, KiCad) | Medium | Subprocess only; no code copy; license audit (`cargo-deny`) |
| 9 | Fine-pitch BGA/QFN escape routing | Medium | Out of MVP scope; later dedicated escape router |
| 10 | Zones/copper pours and pre-existing tracks interacting with routing | Medium | Define policy: treat as obstacles by default; refill zones via IPC then DRC |

---

## 10. Proposed internal data model and API

**Rust crates (workspace):** `pcb-geom` (integer-nm primitives, polygons, transforms), `pcb-model` (Design schema + serde, versioned), `pcb-index`, `pcb-place`, `pcb-route`, `pcb-score`, `pcb-orchestrator`, `pcb-cli` (sidecar), optional `pcb-py` (PyO3, later).

**Design (versioned schema `schema_version`):**
- `Board`: outline polygon(s), keep-outs, layer stack (copper layers, enabled-for-routing flags), `mode` = `SingleSided{copper_layer, component_side}` | `DoubleSided` | `Multilayer{n}`.
- `Constraints`: min track width, clearance (per netclass and pairwise), via dims and drill, annular ring, board-edge clearance, allowed angles, `allow_vias`, `allow_jumpers=false` default. In single-sided mode, vias/jumpers are forbidden by construction.
- `Footprint`: id, reference, position, rotation, side, locked, allowed rotations/sides, courtyard polygon, pads, body/keep-out shapes, equivalent pin/gate groups (optional).
- `Pad`: id, footprint-relative shape (polygon/circle/oval/rect), layers, drill, net, position.
- `Net`: id, name, netclass, pad refs, priority, fixed flag.
- `ExistingCopper`: tracks, vias, zones (obstacles or preserved), with a `keep` flag.
- `Config`/`Budget`: seed, deterministic flag, time or iteration budget, threads, strategy toggles.

**Solution:** `placements` (footprint to pose/side), `routes` (per net: segments/arcs per layer, vias), `unrouted` (nets with reasons and blocking sets), `score` (tier tuple), `diagnostics`, `provenance` (engine version, seed). A `Solution` is only `complete` if T0, T1 and T2 are all zero. Final validation happens in KiCad DRC.

**Python facade (illustrative):**
```python
import pcb_optimizer as po
design = po.Design.from_kipy(board)          # adapter-side extraction
opt = po.Optimizer(constraints=po.Constraints.single_sided(copper="B.Cu"),
                   budget=po.Budget(seconds=120), seed=1)
result = opt.optimize(design, on_progress=print)   # runs sidecar (or in-process wrapper)
if result.complete: po.apply_to_kicad(board, result.best)   # one commit
else: print(result.unrouted)
```

---

## 11. Development environment recommendations

- Dev Container on Ubuntu 24.04 with a minimal Dockerfile: build-essential, pkg-config, git, Python 3 + venv. Rust through `rustup` or the devcontainer Rust feature, pinned via `rust-toolchain.toml` (stable; 1.100.0 at time of research [U]).
- Keep the base image generic; install KiCad (`ppa:kicad/kicad-10.0-releases`) only in a separate test layer or CI job. Xvfb for IPC tests; `kicad-cli` for headless DRC.
- Cache `~/.cargo` and the `target` dir in named volumes (the bind mount over WSL2 is slow).
- Tools: rustfmt, clippy, cargo-nextest, criterion or divan, proptest, cargo-deny [versions not verified], ruff and pytest on the Python side.
- Windows testing: CI Windows runners as the source of truth; cargo-xwin plus wine only as a smoke test.
- The container is a dev environment only. KiCad runs on the user's OS, so end-to-end IPC testing needs the Linux test layer in CI plus a manual Windows check.

---

## 12. Detailed implementation roadmap

**Phase 1.5, de-risking spikes (before committing to full Phase 2):**
1. Install KiCad 10.0.8 plus `kipy`; enable the API server; read and write a board in one commit; confirm undo works. Also confirm the Python version bundled in the 10.0.8 Windows and macOS installers.
2. Package a hello-world IPC plugin with a native sidecar as a PCM ZIP; test install on Windows and Linux, executable bit, per-platform handling.
3. Measure RUDY-to-actual-overflow correlation on 3 open boards with a throwaway router.
4. Verify `kicad-cli pcb drc` JSON output on a scrambled board, and what IPC-created tracks look like to DRC.

**Phase 2, Foundation:** devcontainer, Cargo workspace, `Design` schema v0, CLI sidecar skeleton, optional PyO3 wrapper, CI matrix, benchmark harness skeleton.
**Phase 3, KiCad integration:** kipy extractor, snapshot/restore, commit-based apply, no-op roundtrip test (extract then apply unchanged equals zero diff), DRC gate.
**Phase 4, Placement:** transforms, courtyard collision, constraints, force-directed seed, SA with HPWL/overlap, then RUDY.
**Phase 5, Routing:** grid A*, obstacle inflation, MST multi-terminal, PathFinder rip-up, single-sided enforcement, connectivity validator, unroutable reporting.
**Phase 6, Joint:** routing feedback heat maps, elite archive, lexicographic scoring, multi-seed parallelism, ECO.
**Phase 7, Cross-platform:** Windows/Linux release artifacts, PCM package, signing investigation, KiCad 10.0.x matrix.
**Phase 8, Benchmarking:** benchmark suite (KiCad demo boards with scrambled placement, community Specctra DSN boards, synthetic and planted-solution generators), compare against Freerouting on the same placement. Metrics: completion rate, KiCad DRC count, length ratio vs human layout, vias, time, memory, scaling exponent, determinism, and single-sided violations (must be 0).

Exit criteria for every phase: automated tests green, no unverified success claims, original board restorable.

---

## 13a. Decisions recorded after review (2026-11-24)

1. **Sidecar-first** engine boundary; Python facade keeps the `import pcb_optimizer` API.
2. **GitHub repository / releases first**; PCM packaging to be investigated later.
3. **Platforms:** Windows x64 and Linux x64 only for now. macOS deferred (design stays portable).
4. **KiCad 10+ only**; no KiCad 9 support.
5. **Existing copper/footprints:** KiCad's lock flag is the only mechanism (see item 3 below). Unlocked items may be changed. Requirements: prominent disclaimer, pre-apply summary, single-undo commit plus automatic backup.
6. **Phase 1.5 spikes authorised and run** (results: `docs/research/05-spike-results.md`). Spike sources are kept in `spikes/`.
7. **Phase 2 authorised** (foundation only).

## 13. Open questions for review

1. **Sidecar-first (recommended) vs PyO3-first?** This departs from the brief's stated preference; please confirm.
2. **Distribution scope:** is PCM distribution required, or is a GitHub-release install acceptable for the first versions?
3. **Pre-existing tracks, zones and pours: DECIDED.** KiCad's own per-item lock flag is the only mechanism. Locked items are never touched; unlocked items may be moved or re-routed.
   Requirements that follow from this:
   - **Clear disclaimer** shown before every run (not buried in docs): unlocked hand-routed tracks, vias, zones and footprints WILL be changed. Lock anything you want to keep.
   - **Pre-apply summary:** "will re-route N tracks, move M footprints, K items locked and untouched".
   - **Undo guarantee:** all changes are applied as a single KiCad commit (one Ctrl+Z reverts everything), plus an automatic timestamped backup of the original `.kicad_pcb` written before the first change. A "restore original" action must be available even after KiCad is restarted.
   - Tests must prove: locked items are bit-identical after a run, and undo/restore returns the board to the original state.
4. **Unsigned binaries:** is code signing in scope for Windows/macOS?
5. **KiCad 9 support:** the plan assumes 10.x only (IPC is stronger in 10). Is 9 needed?
6. **Spike authorization:** may I run Phase 1.5 spikes (install KiCad locally, build throwaway code) before Phase 2, given that they involve throwaway code?

## 14. Known gaps in this research (honest list)

- Bundled Python version in KiCad 9/10 Windows/macOS installers: not confirmed.
- PCM per-platform filtering, executable-bit handling, and exec-plugin `plugin.json` fields: not confirmed.
- SWIG undo/refresh behaviour and whether DRC is reachable via IPC: not confirmed (kicad-cli is the plan regardless).
- Classical algorithm sources (TimberWolf, Lee/Hadlock, KiCad PNS internals): background knowledge, not freshly verified. Cited papers were checked at snippet level only.
- Freerouting internals and a few third-party tools (kicad-auto-placer, PCBFlow, Horizon, LibrePCB): not verified.
- Vendor performance claims (DeepPCB, Quilter, pyplacer's own numbers): unverified marketing or self-reported.
