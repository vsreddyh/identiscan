//! Threaded end-to-end test against the REAL backend + camera.
//!
//! Gated on `IDENTISCAN_E2E=1` (needs Express on :5003 with TEST01 seeded,
//! the Flask face service, and a V4L2 camera). Headless — no X needed.
//!
//! Run:
//!   IDENTISCAN_E2E=1 IDENTISCAN_SERVER=http://localhost:5003 \
//!     cargo test --test e2e -- --nocapture
//!
//! Headed (real winit window + renderer, for resource parity with the
//! windowed Electron/Rune/Tauri clients):
//!
//!   DISPLAY=:99 IDENTISCAN_E2E=1 IDENTISCAN_E2E_HEADED=1 \
//!   IDENTISCAN_SERVER=http://localhost:5003 \
//!     cargo test --release --test e2e -- --nocapture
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Whole-process RSS (KB). Single process here: the test binary IS the app
/// (in-process backend), so /proc/self covers the same ground as the Python
/// harnesses' `ps`-tree sampler.
fn proc_rss_kb() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident * 4) // 4 KB pages on x86_64
}

/// Whole-process CPU time in clock ticks (100/s on Linux).
fn proc_ticks() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let end = stat.rfind(')')?;
    let f: Vec<&str> = stat[end + 2..].split_whitespace().collect();
    let (utime, stime): (u64, u64) = (f.get(11)?.parse().ok()?, f.get(12)?.parse().ok()?);
    Some(utime + stime)
}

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

    // Headed mode skips the testing backend so the real winit backend
    // (window + renderer) initializes instead — same flow, fair RSS/CPU.
    let headed = std::env::var("IDENTISCAN_E2E_HEADED").map(|v| v == "1").unwrap_or(false);
    if !headed {
        i_slint_backend_testing::init_integration_test_with_system_time();
    }
    eprintln!("E2E dbg: backend inited (headed={headed})");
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

    // Resource sampler: RSS + CPU every 100 ms into a shared log. Same
    // Verify -> verdict window as the Python harnesses' ps-tree sampler.
    let res_log: Arc<std::sync::Mutex<Vec<(Duration, u64, f64)>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let res_stop = Arc::new(AtomicBool::new(false));
    let res_t0 = Instant::now();
    {
        let log = res_log.clone();
        let stop = res_stop.clone();
        std::thread::spawn(move || {
            let mut prev = (Instant::now(), proc_ticks().unwrap_or(0));
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                let now = Instant::now();
                let ticks = proc_ticks().unwrap_or(prev.1);
                let cpu = (ticks.saturating_sub(prev.1)) as f64
                    / (now.duration_since(prev.0).as_secs_f64() * 100.0)
                    * 100.0;
                prev = (now, ticks);
                if let Some(rss) = proc_rss_kb() {
                    log.lock().unwrap().push((now.duration_since(res_t0), rss, cpu));
                }
            }
        });
    }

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
        res_stop.store(true, Ordering::Relaxed);
        let (roll, step, busy, error, jpeg) = snapshot(&driver_state);
        // Working-phase resources: sampler entries between the Verify click
        // and the verdict — the same window as the Python harnesses.
        {
            let log = res_log.lock().unwrap();
            let from = t_verify.duration_since(res_t0);
            let to = Instant::now().duration_since(res_t0);
            let win: Vec<(u64, f64)> = log
                .iter()
                .filter(|(t, _, _)| *t >= from && *t <= to)
                .map(|(_, rss, cpu)| (*rss, *cpu))
                .collect();
            if !win.is_empty() {
                let rss_mean =
                    (win.iter().map(|(r, _)| *r as f64).sum::<f64>() / win.len() as f64).round()
                        as u64;
                let rss_max = win.iter().map(|(r, _)| *r).max().unwrap_or(0);
                let cpu_mean =
                    (win.iter().map(|(_, c)| *c).sum::<f64>() / win.len() as f64 * 100.0).round()
                        / 100.0;
                let cpu_max =
                    (win.iter().map(|(_, c)| *c).fold(0.0_f64, f64::max) * 100.0).round() / 100.0;
                eprintln!(
                    "E2E RESOURCES {}",
                    serde_json::json!({
                        "working_rss_mean_kb": rss_mean,
                        "working_rss_max_kb": rss_max,
                        "working_cpu_mean_pct": cpu_mean,
                        "working_cpu_max_pct": cpu_max,
                        "working_samples": win.len(),
                    })
                );
            }
        }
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
