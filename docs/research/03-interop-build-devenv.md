# 03 - Interop, cross-platform build, packaging, dev environment

Research date: 2026-11-24. Method: web search/fetch only. Labels: VERIFIED = read on a primary/authoritative page this session; UNVERIFIED = secondary source, search snippet, memory, or inference.

## Verified facts

### KiCad plugin model (the decisive finding)
- KiCad IPC API needs KiCad 9.0+. In KiCad 9 and 10 it only talks to a running KiCad GUI; headless via `kicad-cli` arrives in KiCad 11. Plugins only work in the PCB Editor in 9/10 (Schematic Editor in 11). No plot/export via IPC in 9/10 (call kicad-cli). https://dev-docs.kicad.org/en/apis-and-binding/ipc-api/for-addon-developers/index.html
- IPC plugins can be Python (KiCad creates a per-plugin venv and installs declared deps in background; venv at `${KICAD_CACHE_HOME}/python-environments/<plugin_identifier>`; "Recreate Plugin Environment" in prefs) OR executables ("run as separate processes with an arbitrary command line", e.g. compiled languages, no Python needed). Same page.
- Default interpreter: KiCad's bundled Python on Windows/macOS, first Python on PATH on Linux (user can override). Same page. (This is what the 9/10 docs say; see KiCad 11 below.)
- plugin.json is required, follows schema at go.kicad.org/api/schemas/v1 (field list not on the page; not read).
- KiCad 11 (10.99 nightly): bundled Python removed, SWIG removed, "All plugins must switch to the IPC API"; Windows installer offers to install external Python; maintainer says Python 3.12 from python.org suffices; PCM creates venvs for Python IPC plugins; nightly had bugs (0-byte python.exe venv). https://forum.kicad.info/t/kicad-10-99-win-missing-python-exe/71638 (forum thread, maintainer statements; not an official release note).
- KiCad 10 is current stable: 10.0.0 released March 2026, 10.0.7/10.0.8 posted by Oct 2026. https://www.kicad.org/blog/2026/10/KiCad-10.0.8-Release/ ; 10.0.7 notes mention venvs "automatically recreated when needed" (from search snippet).
- PCM: package is a ZIP with root `metadata.json`; plugin content in `plugins/`, optional `resources/icon.png`. Version entries have `version, status, kicad_version, kicad_version_max, download_url, download_sha256, download_size, install_size, runtime`. `runtime` ("ipc" | "swig") exists since KiCad 9.0.1; default is swig. The addons doc documents NO platform-targeting field. https://dev-docs.kicad.org/en/addons/
- The KiCad source (`PACKAGE_VERSION` in pcm_data.h) does have a `platforms` string-list per version (Doxygen: https://docs.kicad.org/doxygen/structPACKAGE__VERSION.html) - existence verified via search snippet only; accepted values and archive layout not verified. So per-platform versions are plausibly supported by listing the same version number multiple times with different `platforms`, but this is UNVERIFIED.
- Known rough edge: IPC plugin installed via PCM not showing icon (KiCad 9.0.4, kicad-python 0.4.0) - unresolved in the issue. https://gitlab.com/kicad/code/kicad-python/-/issues/81

### PyO3 / maturin / Rust versions
- PyO3 crate latest 0.30.1 (updated 2026-10-14). https://crates.io/api/v1/crates/pyo3
- maturin latest on PyPI 1.16.0 (requires_python >=3.7 for maturin itself). https://pypi.org/pypi/maturin/json
- Rust stable 1.100.0 released 2026-11-12 (per Phoronix and others; official blog post not fetched; 1.97.0 on 2026-07-09 confirmed at blog.rust-lang.org/2026/07/09/Rust-1.97.0/). https://phoronix.com/news/Rust-1.100-Released
- PyO3: `allow_threads` renamed `Python::detach`, `with_gil` -> `attach` (0.26). Guidance: detach for long-running work on both GIL and free-threaded builds. In 0.29 modules are assumed free-thread-safe by default unless `#[pymodule(gil_used = true)]`. https://pyo3.rs/v0.27.2/changelog ; https://docs.rs/crate/pyo3/0.29.0/source/guide/src/parallelism.md
- PyO3 abi3: features `abi3-py39` ... `abi3-py315` (lowest listed is py39). Plain `abi3` needs a host interpreter, cannot cross-compile; version-specific `abi3-pyXY` can cross-compile. abi3 is NOT usable on free-threaded builds; `abi3t` works on 3.15+ only. https://pyo3.rs/main/features.html
- maturin-action: `PyO3/maturin-action@v1`, `manylinux:` input (auto, 2_28, 2_34, 2014), built-in cross compile via containers; page doesn't mention zig. https://github.com/PyO3/maturin-action
- cibuildwheel 4.3.5 (PyPI), supports CPython 3.9-3.15, auditwheel/delocate/delvewheel. https://pypi.org/pypi/cibuildwheel/json
- cargo-xwin cross-compiles to `x86_64-pc-windows-msvc` from Linux (needs LLVM/clang; downloads MS CRT/SDK via xwin); Docker image with wine allows `cargo xwin test`. https://docs.rs/crate/cargo-xwin/latest/source/README.md (docs.rs shows 0.22/0.23.x; newest not verified).

### Dev environment
- KiCad 10 stable PPA: `ppa:kicad/kicad-10.0-releases`; a Noble (24.04) package index exists at `/kicad/kicad-10.0-releases/ubuntu noble/main amd64` (forum snippet; kicad.org/download/ubuntu fetch returned nothing useful). Testing PPA `ppa:kicad/kicad-10.0-nightly`.
- Official KiCad Docker images are aimed at kicad-cli, not GUI (kicad.org/download/docker, via snippet).
- IPC in a container works under Xvfb in KiCad 9: install xvfb, launch pcbnew with DISPLAY, set `"api": {"enable_server": true}` in `~/.config/kicad/9.0/kicad_common.json`, create placeholder `fp-lib-table` to avoid first-run popup, poll `kipy.KiCad().ping()`. https://adamws.github.io/using-the-new-kicad-ipc-api-in-a-ci-environment (KiCad 9.0.0 on Ubuntu 22.04 image; expect same for 10, path `~/.config/kicad/10.0/`, unverified).

## Unverified / open items (resolve before committing)
- Python version bundled by KiCad 9/10 on Windows and macOS. Not found in any primary source. Hints only: KiCad 10.99 Windows nightly ships python312.dll; macOS builds historically 3.9 (old, via snippet); one KiCad 9.0.0 Windows user ran Python 3.11.3 (own install). Action: in a real KiCad 10 install run `import sys; print(sys.version)` in the scripting console / check `kicad-mac-builder` and `kicad-win-builder` repos on gitlab.com/kicad/packaging. Linux uses system Python (Ubuntu 24.04 = 3.12 from memory).
- PCM `platforms` accepted values (likely `windows`, `linux`, `macos` - guess) and how binaries are laid out; whether PCM runs per-platform filtering for IPC/exec plugins.
- plugin.json exact fields for an executable runtime (read schema at https://go.kicad.org/api/schemas/v1).
- Whether PCM installs executable-bit and preserves permissions on Linux/macOS from the ZIP; macOS Gatekeeper/notarization behavior for unsigned downloaded binaries; Windows SmartScreen/AV on unsigned exe (forum concern raised in the 10.99 thread).
- Whether `kicad-cli api-server` exists in 11 (single snippet).
- Static CRT: `-C target-feature=+crt-static` on windows-msvc is standard Rust knowledge (from memory, not fetched this session); for PyO3 cdylib/pyd it is not needed (links vcruntime via python's own CRT; Rust std needs VC runtime, which Python installs) - unverified.
- numpy zero-copy via `rust-numpy` crate; FlatBuffers/JSON IPC tradeoffs - from memory, not researched.
- Tool versions: cargo-nextest, criterion, divan, proptest, cargo-deny, rayon current versions not looked up; check `cargo search` in the container.

## Analysis

PyO3-abi3 inside KiCad's Python:
- Pro: in-process, fast, zero-copy numpy, one wheel per OS/arch (abi3-py39..).
- Con: (1) bundled Python version/arch on Win/mac unknown and KiCad 11 drops the bundled Python entirely, so the user's own Python (any 3.x, maybe 3.13/3.14 with free-threaded variants where abi3 does not work) is what runs; (2) the IPC API plugin runs in a venv that KiCad creates, so a wheel must be pip-installable from PyPI or bundled as a local wheel referenced in requirements (platform-specific wheel selection by pip works, but PCM `platforms` support is unverified); (3) no benefit from in-process because IPC API is already out-of-process (plugin talks to KiCad over a socket), so we gain no performance by sharing KiCad's interpreter; (4) native crash takes down the plugin process (acceptable, it is separate from KiCad).
Sidecar executable:
- Pro: no Python ABI at all; KiCad officially supports exec-runtime IPC plugins ("arbitrary command line"); Rust can talk to KiCad IPC directly (protobuf over NNG; not verified crate availability) or Python thin shim speaks IPC and spawns the engine; hard isolation, trivially cancellable (kill process), progress via line-delimited JSON on stdout, deterministic, easy to test/bench standalone; fits KiCad 11 direction.
- Con: per-platform binary distribution via PCM (platform filter unverified), Windows AV/SmartScreen and macOS notarization for unsigned binaries, serialization cost (fine: board data is MBs, use JSON/MessagePack/bincode or flatbuffers; optimization loop stays in Rust).

## Recommendation

1. Build the engine as a standalone Rust crate (`router-core` lib + `router-cli` bin). Make the sidecar the primary integration: a thin Python IPC plugin (kicad-python/`kipy`) or a pure-Rust plugin extracts the board, runs `router-cli` as a subprocess with versioned JSON (or MessagePack) over stdin/stdout, with NDJSON progress events and cancel = close stdin/terminate. Rationale: independent of unknown bundled Python versions, survives KiCad 11 removing bundled Python, avoids abi3-vs-free-threaded gaps.
2. Optionally add a PyO3 `abi3-py39` crate later (maturin, `maturin-action` manylinux_2_28 + windows/macos runners) purely for Python-side tests/notebooks; keep the core free of PyO3 so both share code.
3. CI: native runners (windows-latest MSVC, ubuntu-24.04 + ubuntu-24.04-arm, macos-14 arm64, macos-13/15-intel x64) building release binaries; use cargo-xwin only as a cheap Linux smoke check, not for releases. Static-link CRT on Windows (`+crt-static`) so the exe needs no VC redistributable; avoid OS-specific deps (pure Rust, no system C libs). Sign/notarize when distributing.
4. Packaging: ship one PCM ZIP per platform if `platforms` filtering works (verify in KiCad source `pcm_data.h`/`pcm.cpp`), else one universal ZIP with `bin/<triple>/router-cli[.exe]` and the shim selecting by `platform.machine()`/`sys.platform` (size cost ~ a few MB x 5). `runtime: "ipc"`, `kicad_version: "9.0"` (or 10.0 given minimum features).
5. Dev: pin Rust via `rust-toolchain.toml` (stable 1.100 now), use rustfmt/clippy, nextest, criterion or divan, proptest, cargo-deny, rayon with explicit seeded RNG (e.g. `rand_chacha`) and deterministic reduction order. Devcontainer: Ubuntu 24.04 base, features `ghcr.io/devcontainers/features/rust`, `python`, apt `xvfb`, KiCad from `ppa:kicad/kicad-10.0-releases` (`kicad-cli` for headless export tests; GUI+IPC tests under `xvfb-run` with `enable_server` set in `~/.config/kicad/10.0/kicad_common.json`). Cache cargo with named volumes for `~/.cargo/registry` and `CARGO_TARGET_DIR=/cache/target` (keep target off the Windows bind mount under WSL2; keep the repo in the WSL filesystem). Windows verification: GitHub Actions windows-latest runner; wine only for cargo-xwin smoke tests, not for KiCad GUI.
