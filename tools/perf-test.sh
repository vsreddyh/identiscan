#!/usr/bin/env bash
# End-to-end perf comparison: Electron (Vite bundle + runtime) vs Rune (native binary).
# Headless throughout: no display server needed.
# Usage: bash tools/perf-test.sh [--runs 5]
set -euo pipefail
RUNS="${1:---runs}"
if [ "$RUNS" = "--runs" ]; then RUNS_N="5"; else RUNS_N="$1"; fi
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
