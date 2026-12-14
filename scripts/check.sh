#!/usr/bin/env bash
# Run every local check the CI runs. Usage: scripts/check.sh [--kicad]
# --kicad also runs the integration tests against a real KiCad 10 (needs scripts/setup-kicad-test-env.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p pcb-cli

if [ ! -x .venv/bin/python ]; then
  python3 -m venv .venv
  .venv/bin/pip install -q -e "python[dev,kicad]"
fi
.venv/bin/ruff check python scripts plugin
.venv/bin/python -m pytest python/tests -q
if [ "${1:-}" = "--kicad" ]; then
  .venv/bin/pip install -q -e "python[kicad]"
  .venv/bin/python -m pytest python/tests_kicad -q
fi
echo "ALL CHECKS PASSED"
