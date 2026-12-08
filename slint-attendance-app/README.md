# Identiscan Slint attendance kiosk

Native Slint 1.19 port of the Electron attendance kiosk
(`Attendance_frontend/src/App.jsx`). Same flow, no Chromium:

enter-roll (toggleable on-screen keypad + physical keyboard: Backspace/Escape deletes, Enter verifies) → `GET /admin/checkRoll` →
camera (10 s auto-cancel; Enter captures, Escape cancels home) → V4L2 capture → preview
(10 s auto-cancel; Enter submits, Escape retakes with the roll kept) → `POST /admin/compare` (multipart `rollNumber` +
`photo` capture.jpg) → success (3 s auto-reset).
Retake and failed-submit paths rearm a 30 s background auto-cancel (slot hidden until 10 s);
every countdown in the app means auto-cancel home — nothing auto-captures or auto-submits.

## Layout

- `ui/appwindow.slint` — whole view (steps: enter-roll / camera /
  preview / success, toggleable virtual keyboard, live camera viewfinder, step tracker, countdown pills, toasts).
- `src/lib.rs` — all app code: state machine, `build_app()`,
  reqwest blocking HTTP, nokhwa V4L2 capture, countdown drivers,
  plus the unit tests.
- `src/main.rs` — thin entry point (`build_app()` + 500 ms
  focus-timer + `ui.run()`).
- `tests/e2e.rs` — one threaded E2E vs the real backend + camera
  (see below).

## Run / build

Needs the backend stack already running (Express `IDENTISCAN_SERVER`,
default `http://localhost:5003`, plus the Flask face service behind it).

```sh
cd slint-attendance-app && IDENTISCAN_SERVER=http://localhost:5003 cargo run --release
```

Display notes (bare Xvfb has no window manager):

- `unset WAYLAND_DISPLAY; export WINIT_UNIX_BACKEND=x11 DISPLAY=:99`
- Window title is `Identiscan`, 500×760. If physical keys do nothing,
  click once into the window first (the 500 ms focus-timer covers a
  fresh boot; see `src/main.rs`).
- XTEST key events do not reliably reach Slint windows under Xvfb;
  prefer the on-screen buttons for windowed driving. The in-process
  tests below are the keyboard proof.

## Tests

```sh
cd slint-attendance-app && cargo test --release  # 11 unit tests (headless testing backend)
```

Unit tests use `i-slint-backend-testing::init_no_event_loop` — one
backend per test thread, so they pass under cargo's multi-threaded
runner. Keyboard paths are driven with real `WindowEvent::KeyPressed`
dispatches; worker-thread `invoke_from_event_loop` calls fail silently
there by design and are covered by the E2E instead.

### E2E (real backend + real camera, headless, no X needed)

```sh
cd slint-attendance-app && IDENTISCAN_E2E=1 IDENTISCAN_SERVER=http://localhost:5003 \
  cargo test --release --test e2e -- --nocapture
```

Without `IDENTISCAN_E2E=1` the test skips. Requires TEST01 seeded and
an active school date for today (school TZ Asia/Kolkata — past local
midnight `checkRoll` 404s with "No active date"; re-run the backend's
own `POST /admin/activateToday` in that case).

What it does: inits `init_integration_test_with_system_time` once (one
init per process is mandatory), runs `ui.run()` on the test thread so
`invoke_from_event_loop` callbacks pump, and drives the full kiosk
flow from a driver thread — types TEST01 via key events, `verify()` →
asserts camera step (real `GET /admin/checkRoll`), `capture()` →
asserts preview with a real V4L2 JPEG, `submit()` → asserts the result
toast (empty room ⇒ "No face found…"; already-checked-in variants also
accepted). Always uses the real capture path.

## Kiosk UI notes

- Every size derives from the window size, so small touchscreens and large displays scale proportionally (key pitch reserves a few px of slack so rows never overflow their area).
- The on-screen keypad can be hidden (Show/Hide keyboard) for machines with a real keyboard; physical keys always work.
- Physical keys follow the buttons shown: Backspace or Escape deletes a char on enter-roll, Escape cancels home from camera, clean preview Enter submits / Escape retakes, failed preview Enter retakes / Escape cancels home.
- Failed submit arms a 30 s background auto-cancel: the failure text moves into the title, the middle slot stays empty down to 10 s (same footprint, so nothing jumps), then `Auto cancel in N` takes it; Retake / Cancel throughout. Retake loopbacks clean to Step 2 with a 30 s background (empty slot until 10 s); fresh verify/capture steps use the visible 10 s timer.
- Offscreen screenshots: `(cd slint-attendance-app && cargo run --offline --example shots)` renders the kiosk screens to /tmp/opencode/slint-*.png (enter-roll ± keypad, camera, preview, success, failed roll, failed face title + countdown; SHOT_W/SHOT_H/SHOT_TAG override size and filename infix). /tmp/opencode/user-blurred.jpg is used as the stand-in photo when present, otherwise an inline test pattern (never commit real faces).
- Parity note: the Rune (`rune-attendance-app`) and web (`Attendance_frontend`) kiosks share the failed-preview buttons and Enter/Esc mapping, but keep their own timers — 10 s retake countdown and a failed screen that waits for the operator. Only the Slint kiosk runs the 30 s background timers with auto-cancel home.
