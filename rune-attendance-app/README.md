# identiscan-rune — native Rune kiosk (Electron alternative)

A port of the Linux touchscreen kiosk (`my-electron-app/` wrapping
`Attendance_frontend/`) to [anomalyco/rune](https://github.com/anomalyco/rune),
a native GPU-rendered Rust UI framework. No Electron, no Chromium, no DOM.

Flow parity with `Attendance_frontend/src/App.jsx`:

```
enter-roll (virtual + physical keyboard)
  → GET /admin/checkRoll?rollNumber=…
  → camera (10s auto-cancel) → Capture (live V4L2 viewfinder)
  → preview (10s auto-cancel, Esc retakes with the roll kept) → POST /admin/compare (multipart roll + JPEG)
  → success (3s auto-reset)
```

## Run

```bash
# Backend must be up (MongoDB + face service), e.g.:
#   PORT=5003 SESSION_KEY=… MONGODB_URI=… node backend/index.js

cd rune-attendance-app
IDENTISCAN_SERVER=http://localhost:5003 cargo run
```

`IDENTISCAN_SERVER` (fallback `VITE_SERVER`, then `http://localhost:5003`)
must point at the Express API. Camera is grabbed via `nokhwa` (V4L2 index 0)
through a single-owner live viewfinder (~10 fps); Capture consumes the latest
live frame so `/dev/video0` is never opened twice. There is no demo-frame
button — without a camera the step reports `Camera unavailable`.

## Headless (agent) checks — no display needed

```bash
cd rune-attendance-app
cargo run -- --list-scenes
cargo run -- --snap /tmp/rune-enter.png --scene enter-roll --size 500x760
cargo run -- --snap /tmp/rune-preview.png --scene preview --size 500x760
cargo run -- --tree /tmp/rune-tree.json --scene enter-roll
cargo test
```

Scenes: `enter-roll`, `enter-roll-nokeypad`, `camera`, `preview`,
`failed-face`, `success`. Add `--theme light` for the light reference shots
(the Slint portfolio set); `/tmp/opencode/user-blurred.jpg` is used as the
stand-in photo when present, otherwise a checkerboard.

## Performance test

All commands below run from the **repo root**:

```bash
cd "$(git rev-parse --show-toplevel)"  # repo root, from anywhere
bash tools/perf-test.sh            # release build + tests + headless comparison
python3 tools/perf-compare.py      # headless measurement only
python3 tools/measure-windowed.py electron  # windowed on Xvfb :99
python3 tools/measure-windowed.py rune      # windowed on Xvfb :99
```

Headless throughout for the fast path; windowed + full-stack E2E documented in
`tools/PERF_REPORT.md` with all numbers, methodology, and limits.

## Layout

- `rune-attendance-app/Cargo.toml` — pins `rune` to `dev` rev
  `fd705e10` with the required `[patch.crates-io]` block (see
  [Depending on Rune](https://github.com/anomalyco/rune/blob/dev/crates/rune/README.md#depending-on-rune)).
  The `tooling` feature is enabled so **release** builds keep the headless
  flags (`--snap`/`--tree`); without it only debug builds render headless.
  Re-pin with Rune's own `scripts/check_rune_pins.py` (lives in the
  `anomalyco/rune` repo, not here) when bumping.
- `rune-attendance-app/src/main.rs` — state machine, view, backend client,
  V4L2 capture, countdown timers, headless scenes, unit tests.
- `tools/perf-test.sh`, `tools/perf-compare.py`, `tools/e2e-*.py`,
  `tools/measure-windowed.py`, `tools/seed-e2e.js` — Electron vs Rune measurements.

## Notes / limits

- Rune is pre-release (`dev` is never rewritten; this pins one rev). No pull
  requests are accepted upstream; issues only.
- Camera path is a single-owner live loop (open → ~10 fps grabs → close on
  step exit), not single-shot. Capture flags the request and the loop consumes
  it on the next frame, so V4L2 is never opened twice.
- On-screen keyboard has a show/hide toggle, a `Backspace` key, and full-width
  responsive rows. Physical keys: letters/digits append on enter-roll,
  `Backspace`/`Esc` deletes there, `Enter` verifies; on camera `Enter`
  captures and `Esc` cancels home; on preview `Enter` submits and `Esc`
  retakes with the roll kept — mirroring the on-screen keys.
- No touchscreen on-screen keyboard IME: the virtual keyboard is Rune buttons,
  matching the React kiosk layout.
- Physical keyboard works with nothing focused via `AppSpec::on_key`
  (window-level fallback mirroring the focused `El::on_key`; without it keys
  were silently dropped on fresh boot — see `tools/PERF_REPORT.md` §4).
  Set `IDENTISCAN_DEBUG_KEYS=1` to log received keys to stderr.
