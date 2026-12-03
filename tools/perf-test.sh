#!/usr/bin/env bash
# End-to-end perf comparison: Electron (Vite bundle + runtime) vs Rune (native binary).
# Headless throughout: no display server needed.
# Usage: bash tools/perf-test.sh [--runs N]
set -euo pipefail
RUNS_N=5
if [ "${1:-}" = "--runs" ]; then RUNS_N="${2:-5}"; fi
case "$RUNS_N" in ''|*[!0-9]*|0) echo "error: --runs needs a positive integer (>= 1)" >&2; exit 2;; esac
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "=== 1. Electron side: production Vite bundle ==="
cd Attendance_frontend
npm install --no-audit --no-fund >/dev/null 2>&1 || true
VITE_SERVER=http://localhost:5003 npm run build
cd "$ROOT"
du -sh my-electron-app/dist

echo ""
echo "=== 2. Rune side: release build (with headless tooling) ==="
cd rune-attendance-app
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_NET_GIT_FETCH_WITH_CLI=true RUSTUP_USE_CURL=1
cargo test 2>&1 | tail -3
cargo build --release 2>&1 | tail -2
ls -lh target/release/identiscan-rune
cd "$ROOT"

echo ""
echo "=== 3. Measured comparison (Chromium headless vs Rune --snap, stub backend) ==="
python3 tools/perf-compare.py --runs "$RUNS_N"
