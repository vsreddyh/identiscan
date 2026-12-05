# Identiscan Slint attendance kiosk

Native Slint 1.19 port of the Electron attendance kiosk
(`Attendance_frontend/src/App.jsx`). Same flow, no Chromium:

enter-roll (on-screen + physical keyboard) → `GET /admin/checkRoll` →
camera (10 s auto-cancel) → V4L2 capture / demo frame → preview
(10 s auto-cancel) → `POST /admin/compare` (multipart `rollNumber` +
`photo` capture.jpg) → success (3 s auto-reset).

## Layout

- `ui/appwindow.slint` — whole view (steps: enter-roll / camera /
  preview / success, virtual keyboard, countdown text, toasts).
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
IDENTISCAN_SERVER=http://localhost:5003 cargo run --release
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
cargo test --release            # 8 unit tests (headless testing backend)
```

Unit tests use `i-slint-backend-testing::init_no_event_loop` — one
backend per test thread, so they pass under cargo's multi-threaded
runner. Keyboard paths are driven with real `WindowEvent::KeyPressed`
dispatches; worker-thread `invoke_from_event_loop` calls fail silently
there by design and are covered by the E2E instead.

### E2E (real backend + real camera, headless, no X needed)

```sh
IDENTISCAN_E2E=1 IDENTISCAN_SERVER=http://localhost:5003 \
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
accepted). Uses the real capture path; the in-app "demo frame" button
exists only for broken-camera smoke tests.
