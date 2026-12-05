//! Threaded end-to-end test against the REAL backend + camera.
//!
//! Gated on `IDENTISCAN_E2E=1` (needs Express on :5003 with TEST01 seeded,
//! the Flask face service, and a V4L2 camera). Headless — no X needed.
//!
//! Run:
//!   IDENTISCAN_E2E=1 IDENTISCAN_SERVER=http://localhost:5003 \
//!     cargo test --test e2e -- --nocapture
//!
//! Why this shape (single #[test], loop on the test thread): the
//! system-time testing backend allows exactly one init per process and
//! binds the platform to the init thread, and `invoke_from_event_loop`
//! callbacks (which the verify/capture/submit worker threads rely on) are
//! only pumped by `run_event_loop()`. So the test thread owns init +
//! `build_app()` + `ui.run()`, while a driver thread performs the kiosk
//! flow via `invoke_from_event_loop` and polls the shared `Mutex` state.

use identiscan_slint::{App, Shared, Step, build_app};
use slint::ComponentHandle;
use slint::platform::WindowEvent;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Run `f` on the Slint event-loop thread and block until it has run.
/// Returns None if the loop is gone or the round-trip times out.
fn on_loop<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let r = slint::invoke_from_event_loop(move || {
        let _ = tx.send(f());
    });
    eprintln!("E2E dbg: invoke_from_event_loop -> {r:?}");
    r.ok()?;
    let out = rx.recv_timeout(Duration::from_secs(15)).ok();
    eprintln!("E2E dbg: round-trip -> {}", if out.is_some() { "ok" } else { "TIMEOUT" });
    out
}

fn wait_state(state: &Shared, timeout: Duration, mut done: impl FnMut(&App) -> bool) -> bool {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if done(&state.lock().unwrap()) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    done(&state.lock().unwrap())
}

fn snapshot(state: &Shared) -> (String, String, String, String, Option<usize>) {
    let s = state.lock().unwrap();
    (
        s.roll.clone(),
        format!("{:?}", s.step),
        s.busy.clone(),
        s.error.clone(),
        s.jpeg.as_ref().map(|j| j.len()),
    )
}

#[test]
fn full_flow_against_real_backend() {
    if std::env::var("IDENTISCAN_E2E").map(|v| v == "1").unwrap_or(false) {
        // fall through
    } else {
        eprintln!("skipped: set IDENTISCAN_E2E=1 with backend on :5003 (TEST01 seeded) + camera");
        return;
    }

    i_slint_backend_testing::init_integration_test_with_system_time();
    eprintln!("E2E dbg: backend inited");
    let pre = slint::invoke_from_event_loop(|| {});
    eprintln!("E2E dbg: pre-flight invoke on test thread -> {pre:?}");
    let (ui, state) = build_app().expect("build app");
    eprintln!("E2E dbg: app built");
    let weak = ui.as_weak();
    let driver_state = state.clone();

    // Backstop: never hang the harness forever — force the loop to quit.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(90));
        eprintln!("E2E dbg: watchdog firing");
        let r = slint::quit_event_loop();
        eprintln!("E2E dbg: watchdog quit -> {r:?}");
    });

    let driver = std::thread::spawn(move || -> Result<String, String> {
        let quit = || {
            // quit_event_loop is documented callable from any thread.
            let r = slint::quit_event_loop();
            eprintln!("E2E dbg: quit -> {r:?}");
        };
        let fail = |msg: String| {
            eprintln!("E2E dbg: FAIL {msg}");
            quit();
            Err(msg)
        };

        // 1. Type TEST01 with real key events (proves the FocusScope path).
        for ch in ["T", "E", "S", "T", "0", "1"] {
            let w = weak.clone();
            let delivered = on_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.window().dispatch_event(WindowEvent::KeyPressed { text: ch.into() });
                    ui.window()
                        .dispatch_event(WindowEvent::KeyReleased { text: ch.into() });
                    true
                } else {
                    false
                }
            });
            if delivered != Some(true) {
                return fail(format!("key event {ch:?} never ran on the loop"));
            }
        }
        if !wait_state(&driver_state, Duration::from_secs(10), |s| s.roll == "TEST01") {
            return fail(format!("roll never became TEST01: {:?}", snapshot(&driver_state)));
        }

        // 2. Verify -> camera step (real GET /admin/checkRoll).
        let t_verify = Instant::now();
        {
            let w = weak.clone();
            if on_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_verify();
                    true
                } else {
                    false
                }
            }) != Some(true)
            {
                return fail("verify invoke lost".into());
            }
        }
        if !wait_state(&driver_state, Duration::from_secs(20), |s| {
            s.step == Step::Camera
        }) {
            return fail(format!("never reached camera: {:?}", snapshot(&driver_state)));
        }
        let enter_to_camera_s = t_verify.elapsed().as_secs_f64();
        eprintln!("E2E: reached camera step ({enter_to_camera_s:.3}s)");

        // 3. Capture -> preview (real V4L2 frame).
        let t_capture = Instant::now();
        {
            let w = weak.clone();
            if on_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_capture();
                    true
                } else {
                    false
                }
            }) != Some(true)
            {
                return fail("capture invoke lost".into());
            }
        }
        if !wait_state(&driver_state, Duration::from_secs(60), |s| {
            s.step == Step::Preview
        }) {
            return fail(format!("never reached preview: {:?}", snapshot(&driver_state)));
        }
        let capture_to_preview_s = t_capture.elapsed().as_secs_f64();
        let (jpeg_len, preview_label) = {
            let s = driver_state.lock().unwrap();
            (s.jpeg.as_ref().map(|j| j.len()), s.preview_label.clone())
        };
        eprintln!("E2E: reached preview in {capture_to_preview_s:.3}s, jpeg={jpeg_len:?}, label={preview_label:?}");
        match jpeg_len {
            Some(n) if n > 1000 => {}
            other => return fail(format!("preview jpeg missing/too small: {other:?}")),
        }

        // 4. Submit -> result toast (real POST /admin/compare; an empty room
        //    means the face service finds no face, a populated frame may
        //    legitimately yield "Faces do not match.").
        let t_submit = Instant::now();
        {
            let w = weak.clone();
            if on_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_submit();
                    true
                } else {
                    false
                }
            }) != Some(true)
            {
                return fail("submit invoke lost".into());
            }
        }
        if !wait_state(&driver_state, Duration::from_secs(90), |s| {
            !s.error.is_empty() || s.step == Step::Success
        }) {
            return fail(format!("no result toast: {:?}", snapshot(&driver_state)));
        }
        let submit_to_result_s = t_submit.elapsed().as_secs_f64();
        let (roll, step, busy, error, jpeg) = snapshot(&driver_state);
        eprintln!("E2E: result in {submit_to_result_s:.3}s roll={roll} step={step} busy={busy:?} error={error:?} jpeg={jpeg:?}");
        // A real dlib round trip is a valid E2E result whichever way it
        // lands: no face, a mismatch, success, or already-checked-in.
        if !(error.contains("No face")
            || step == "Success"
            || error.contains("already")
            || error.contains("Faces do not match"))
        {
            return fail(format!("unexpected outcome step={step} error={error:?}"));
        }
        eprintln!(
            "E2E METRICS {}",
            serde_json::json!({
                "enter_to_camera_s": (enter_to_camera_s * 1000.0).round() / 1000.0,
                "capture_to_preview_s": (capture_to_preview_s * 1000.0).round() / 1000.0,
                "submit_to_result_s": (submit_to_result_s * 1000.0).round() / 1000.0,
                "preview_label": preview_label,
                "result": if step == "Success" { "success".to_owned() } else { error.clone() },
                "jpeg_bytes": jpeg,
            })
        );

        quit();
        Ok(format!("roll={roll} step={step} error={error:?} jpeg={jpeg:?}"))
    });

    eprintln!("E2E dbg: entering ui.run()");
    ui.run().expect("run event loop");
    eprintln!("E2E dbg: ui.run() returned");
    match driver.join().expect("driver thread panicked") {
        Ok(summary) => eprintln!("E2E OK: {summary}"),
        Err(e) => panic!("E2E FAILED: {e}"),
    }
}
