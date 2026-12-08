//! Identiscan attendance kiosk in Slint (native Rust UI, Electron alternative).
//!
//! Flow parity with `Attendance_frontend/src/App.jsx`:
//! enter-roll (virtual + physical keyboard) -> GET /admin/checkRoll ->
//! camera (10 s auto-cancel) -> capture (V4L2) -> preview
//! (10 s auto-cancel) -> POST /admin/compare (multipart roll + JPEG) ->
//! success (3 s auto-reset).
//! Retake and failed-submit paths rearm a 30 s background auto-cancel
//! (slot hidden until 10 s); every countdown means auto-cancel home.
//!
//! Run (from the crate dir): `cd slint-attendance-app && IDENTISCAN_SERVER=http://localhost:5003 cargo run --release`

use slint::{Image, Rgba8Pixel, SharedPixelBuffer, SharedString, Weak};
use std::sync::{Arc, Mutex};
use std::time::Duration;

slint::include_modules!();

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    EnterRoll,
    Camera,
    Preview,
    Success,
}

impl Step {
    fn as_str(self) -> &'static str {
        match self {
            Step::EnterRoll => "enter-roll",
            Step::Camera => "camera",
            Step::Preview => "preview",
            Step::Success => "success",
        }
    }
}

pub struct App {
    pub ui: Weak<AppWindow>,
    pub server: String,
    pub roll: String,
    pub step: Step,
    pub error: String,
    pub busy: String,
    pub jpeg: Option<Vec<u8>>,
    /// Decoded RGBA for the on-screen preview. The buffer (Arc-backed, Send)
    /// lives here; the `slint::Image` itself is built on the UI thread only,
    /// since `Image` is not `Send`.
    pub preview_pixels: Option<SharedPixelBuffer<Rgba8Pixel>>,
    pub preview_label: String,
    pub success_info: String,
    /// Live viewfinder state: generation (stop token), whether a frame has
    /// arrived yet, and the latest full-resolution RGB frame for capture.
    pub live_seq: u64,
    pub live_active: bool,
    pub live_full: Option<(Vec<u8>, u32, u32)>,
    pub live_error: Option<String>,
    pub countdown: Option<u32>,
    pub countdown_seq: u64,
    pub success_seq: u64,
    /// Generation of the latest capture attempt. Bumped on every capture and
    /// every return home, so a late grab thread drops its frame instead of
    /// resurrecting Preview after an explicit Cancel.
    pub capture_seq: u64,
}

pub type Shared = Arc<Mutex<App>>;

fn server_url() -> String {
    for key in ["IDENTISCAN_SERVER", "VITE_SERVER", "SERVER"] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim().trim_end_matches('/').to_owned();
            if !v.is_empty() {
                return v;
            }
        }
    }
    "http://localhost:5003".to_owned()
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn get_check_roll(server: &str, roll: &str) -> Result<(), String> {
    let url = format!(
        "{}/admin/checkRoll?rollNumber={}",
        server.trim_end_matches('/'),
        url_encode(roll)
    );
    let resp = reqwest::blocking::get(&url).map_err(|e| format!("Network error: {e}"))?;
    if resp.status().is_success() {
        return Ok(());
    }
    Err(read_error_message(resp))
}

fn post_compare(server: &str, roll: &str, jpeg: &[u8]) -> Result<String, String> {
    let url = format!("{}/admin/compare", server.trim_end_matches('/'));
    let part = reqwest::blocking::multipart::Part::bytes(jpeg.to_vec())
        .file_name("capture.jpg")
        .mime_str("image/jpeg")
        .map_err(|e| format!("Encode error: {e}"))?;
    let form = reqwest::blocking::multipart::Form::new()
        .text("rollNumber", roll.to_owned())
        .part("photo", part);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Client error: {e}"))?;
    let resp = client
        .post(&url)
        .multipart(form)
        .send()
        .map_err(|e| format!("Network error: {e}"))?;
    if resp.status().is_success() {
        let body: serde_json::Value = resp.json().map_err(|e| format!("Bad JSON: {e}"))?;
        Ok(body
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("Attendance marked successfully!")
            .to_owned())
    } else {
        Err(read_error_message(resp))
    }
}

fn read_error_message(resp: reqwest::blocking::Response) -> String {
    let status = resp.status();
    match resp.json::<serde_json::Value>() {
        Ok(v) => v
            .get("message")
            .or_else(|| v.get("error"))
            .and_then(|m| m.as_str())
            .map(|s| s.to_owned())
            .unwrap_or_else(|| format!("Request failed (HTTP {status})")),
        Err(_) => format!("Request failed (HTTP {status})"),
    }
}

#[derive(Clone)]
struct Captured {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    jpeg: Vec<u8>,
}

fn open_camera() -> Result<nokhwa::Camera, String> {
    use nokhwa::pixel_format::RgbFormat;
    use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
    use nokhwa::Camera;

    let index = CameraIndex::Index(0);
    let fmt = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut cam = Camera::new(index, fmt).map_err(|e| format!("Camera open failed: {e}"))?;
    cam.open_stream()
        .map_err(|e| format!("Camera stream failed: {e}"))?;
    Ok(cam)
}

/// Grab one full-resolution RGB frame (raw bytes + dimensions).
fn grab_rgb(cam: &mut nokhwa::Camera) -> Result<(Vec<u8>, u32, u32), String> {
    use nokhwa::pixel_format::RgbFormat;
    let buf = cam.frame().map_err(|e| format!("Capture failed: {e}"))?;
    let img = buf
        .decode_image::<RgbFormat>()
        .map_err(|e| format!("Decode failed: {e}"))?;
    let (w, h) = (img.width(), img.height());
    Ok((img.into_raw(), w, h))
}

fn encode_jpeg_rgb(raw: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let rgb = image::RgbImage::from_raw(w, h, raw.to_vec())
        .ok_or_else(|| "Bad frame dimensions".to_string())?;
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80)
        .encode_image(&rgb)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(jpeg)
}

fn rgb_to_rgba(raw: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(raw.len() / 3 * 4);
    for px in raw.chunks_exact(3) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    rgba
}

/// Push the Rust-side state into Slint properties in one place, then
/// re-assert keyboard focus so the hardware keys keep working.
fn sync_ui(s: &App) {
    if let Some(ui) = s.ui.upgrade() {
        ui.set_roll(s.roll.clone().into());
        ui.set_step(s.step.as_str().into());
        ui.set_error_text(s.error.clone().into());
        ui.set_busy_text(s.busy.clone().into());
        ui.set_preview_label(s.preview_label.clone().into());
        ui.set_success_text(s.success_info.clone().into());
        ui.set_server_text(format!("Server: {}", s.server).into());
        ui.set_live_active(s.live_active);
        ui.set_countdown(s.countdown.map(|c| c as i32).unwrap_or(-1));
        ui.invoke_refocus();
    }
}

/// Preview → camera with the verified roll kept (true "Retake"): mirrors the
/// checkRoll-success transition. The rejected frame is dropped; countdown
/// and live loop restart. (Going home instead is Cancel.)
fn retake_to_camera(state: &Shared) {
    {
        let mut s = state.lock().unwrap();
        if s.step != Step::Preview {
            return;
        }
        s.countdown_seq += 1;
        s.step = Step::Camera;
        s.jpeg = None;
        s.preview_pixels = None;
        s.preview_label.clear();
        s.busy.clear();
        // Retake loopback is clean: no error carried into Step 2.
        // The failure note lives only on the failed screen itself
        // (30→10s); the camera restarts with an empty slot until 10s.
        s.error.clear();
        if let Some(ui) = s.ui.upgrade() {
            ui.set_preview_image(Image::default());
        }
        sync_ui(&s);
    }
    start_countdown(state, 30);
    start_live_preview(state);
}

fn goto_enter_roll(s: &mut App) {
    // Leaving home cancels everything in flight (capture generation bump, so
    // a late grab thread drops its frame instead of resurrecting Preview).
    s.capture_seq += 1;
    s.live_seq += 1;
    s.step = Step::EnterRoll;
    s.jpeg = None;
    s.preview_pixels = None;
    s.live_active = false;
    s.live_full = None;
    s.live_error = None;
    if let Some(ui) = s.ui.upgrade() {
        ui.set_preview_image(Image::default());
        ui.set_live_image(Image::default());
        ui.set_live_active(false);
    }
    s.preview_label.clear();
    s.countdown = None;
    s.busy.clear();
}

fn fail(s: &mut App, msg: String) {
    s.error = msg;
    s.busy.clear();
}

/// Capture failed after the camera step's countdown started: report the real
/// error and defuse that countdown, or its pending thread would overwrite the
/// message with "Timeout" when it fires.
fn capture_failed(s: &mut App, msg: String) {
    s.countdown_seq += 1;
    s.countdown = None;
    fail(s, msg);
    goto_enter_roll(s);
}

/// Publish a captured frame; drops stale generations (post-Cancel landings).
fn apply_capture(s: &mut App, seq: u64, cap: Captured) -> bool {
    if s.capture_seq != seq || s.step != Step::Camera {
        return false;
    }
    let (sw, sh, rgba) = downscale(&cap.rgba, cap.width, cap.height, 480);
    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, sw, sh);
    s.preview_pixels = Some(pixels.clone());
    s.preview_label = format!(
        "{}x{} · {:.0} KB",
        cap.width,
        cap.height,
        cap.jpeg.len() as f32 / 1024.0
    );
    if let Some(ui) = s.ui.upgrade() {
        ui.set_preview_image(Image::from_rgba8(pixels));
    }
    s.jpeg = Some(cap.jpeg);
    s.busy.clear();
    s.step = Step::Preview;
    true
}

fn downscale(src: &[u8], w: u32, h: u32, max_side: u32) -> (u32, u32, Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let scale = ((w.max(h) as f32) / (max_side as f32)).max(1.0);
    if scale <= 1.0 {
        return (w as u32, h as u32, src.to_vec());
    }
    let (nw, nh) = (((w as f32) / scale) as usize, ((h as f32) / scale) as usize);
    let (nw, nh) = (nw.max(1), nh.max(1));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            let sx = (x as f32 * scale) as usize;
            let sy = (y as f32 * scale) as usize;
            let si = (sy.min(h - 1) * w + sx.min(w - 1)) * 4;
            let di = (y * nw + x) * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    (nw as u32, nh as u32, out)
}

/// Decrement the countdown once per second on a background thread; the UI
/// thread applies it via the event loop (keeps working with zero UI activity).
fn spawn_countdown_driver(state: &Shared, seq: u64, secs: u32) {
    let st = state.clone();
    std::thread::spawn(move || {
        for remaining in (0..secs).rev() {
            std::thread::sleep(Duration::from_secs(1));
            let alive = slint::invoke_from_event_loop({
                let st = st.clone();
                move || {
                    let mut s = st.lock().unwrap();
                    if s.countdown_seq != seq {
                        return;
                    }
                    if remaining == 0 {
                        s.countdown = None;
                        s.error = "Timeout".into();
                        goto_enter_roll(&mut s);
                    } else {
                        s.countdown = Some(remaining);
                    }
                    sync_ui(&s);
                }
            });
            if alive.is_err() || remaining == 0 {
                break;
            }
        }
    });
}

fn start_countdown(state: &Shared, secs: u32) {
    let seq = {
        let mut s = state.lock().unwrap();
        s.countdown_seq += 1;
        let seq = s.countdown_seq;
        s.countdown = Some(secs);
        sync_ui(&s);
        seq
    };
    spawn_countdown_driver(state, seq, secs);
}

fn verify_roll(state: &Shared) {
    {
        let mut s = state.lock().unwrap();
        if s.roll.is_empty() || !s.busy.is_empty() {
            return;
        }
        s.error.clear();
        s.busy = "Verifying roll number…".into();
        sync_ui(&s);
    }
    let (server, roll) = {
        let s = state.lock().unwrap();
        (s.server.clone(), s.roll.clone())
    };
    let st = state.clone();
    let dbg = std::env::var("IDENTISCAN_DEBUG_E2E").is_ok();
    std::thread::spawn(move || {
        if dbg {
            eprintln!("E2E dbg: checkRoll begin {server} {roll}");
        }
        let res = get_check_roll(&server, &roll);
        if dbg {
            eprintln!("E2E dbg: checkRoll done {res:?}");
        }
        let queued = slint::invoke_from_event_loop(move || {
            if dbg {
                eprintln!("E2E dbg: verify callback running");
            }
            match res {
                Ok(()) => {
                    // Drop the state guard before start_countdown(): it takes
                    // the same non-reentrant Mutex, so locking it while `s` is
                    // alive would deadlock the UI thread at the camera step.
                    {
                        let mut s = st.lock().unwrap();
                        s.busy.clear();
                        s.error.clear();
                        s.step = Step::Camera;
                        sync_ui(&s);
                    }
                    start_countdown(&st, 10);
                    start_live_preview(&st);
                }
                Err(e) => {
                    let mut s = st.lock().unwrap();
                    fail(&mut s, e);
                    sync_ui(&s);
                }
            }
        });
        if dbg {
            eprintln!("E2E dbg: verify callback queued {queued:?}");
        }
    });
}

/// Stream live viewfinder frames while the camera step is active. Holds
/// the V4L2 stream open and pushes a downscaled frame ~10x/s; capture
/// consumes the latest full-resolution frame. Exits on generation bump
/// (cancel, capture, timeout) or step change; the stream closes on drop.
fn start_live_preview(state: &Shared) {
    let seq = {
        let mut s = state.lock().unwrap();
        s.live_seq += 1;
        s.live_active = false;
        s.live_full = None;
        sync_ui(&s);
        s.live_seq
    };
    let st = state.clone();
    std::thread::spawn(move || {
        let mut cam = match open_camera() {
            Ok(c) => c,
            Err(e) => {
                let _ = slint::invoke_from_event_loop(move || {
                    let mut s = st.lock().unwrap();
                    if s.live_seq == seq && s.step == Step::Camera {
                        fail(&mut s, format!("{e}. Check camera permissions."));
                        s.live_error = Some("Camera unavailable".to_owned());
                        sync_ui(&s);
                    }
                });
                return;
            }
        };
        // Let auto-exposure settle before showing frames.
        std::thread::sleep(Duration::from_millis(350));
        loop {
            {
                let s = st.lock().unwrap();
                if s.live_seq != seq || s.step != Step::Camera {
                    break;
                }
            }
            match grab_rgb(&mut cam) {
                Ok((raw, w, h)) => {
                    let stc = st.clone();
                    // Downscale outside the UI thread; the Send-safe buffers
                    // cross into the closure and the Image is built on the
                    // UI thread (slint::Image is !Send).
                    let rgba_full = rgb_to_rgba(&raw);
                    let (sw, sh, small) = downscale(&rgba_full, w, h, 320);
                    let _ = slint::invoke_from_event_loop(move || {
                        let mut s = stc.lock().unwrap();
                        if s.live_seq != seq || s.step != Step::Camera {
                            return;
                        }
                        s.live_full = Some((raw, w, h));
                        s.live_active = true;
                        let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                            &small, sw, sh,
                        );
                        let img = Image::from_rgba8(pixels);
                        if let Some(ui) = s.ui.upgrade() {
                            ui.set_live_image(img);
                        }
                        sync_ui(&s);
                    });
                }
                Err(e) => {
                    let _ = slint::invoke_from_event_loop(move || {
                        let mut s = st.lock().unwrap();
                        if s.live_seq == seq && s.step == Step::Camera && !s.live_active {
                            fail(&mut s, format!("{e}. Check camera permissions."));
                            s.live_error = Some("Camera unavailable".to_owned());
                            sync_ui(&s);
                        }
                    });
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(90));
        }
    });
}

fn capture_photo(state: &Shared) {
    // Single camera owner: the live loop holds /dev/video0. Capture waits
    // for a live frame (stream warm-up), then takes it and stops the loop.
    // Never open the device here: a second concurrent open is what V4L2
    // rejects. The generation bump happens when the frame is taken, not
    // before, so the loop stays alive while we wait.
    let seq = {
        let mut s = state.lock().unwrap();
        if !s.busy.is_empty() {
            return;
        }
        s.error.clear();
        s.busy = "Capturing…".into();
        let seq = s.capture_seq + 1;
        s.capture_seq = seq;
        sync_ui(&s);
        seq
    };
    let st = state.clone();
    std::thread::spawn(move || {
        // Wait for the first live frame (stream warm-up); bail out if the
        // step changed, the loop reported an error, or nothing arrives.
        let mut stored = None;
        let mut live_err: Option<String> = None;
        for _ in 0..80 {
            {
                let s = st.lock().unwrap();
                if s.step != Step::Camera {
                    break;
                }
                if s.live_full.is_some() {
                    break;
                }
                if s.live_error.is_some() {
                    live_err = s.live_error.clone();
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if stored.is_none() && live_err.is_none() {
            let mut s = st.lock().unwrap();
            if s.step == Step::Camera {
                stored = s.live_full.take();
                // Stop the loop now that its frame is consumed.
                s.live_seq += 1;
            }
        }
        let (raw, w, h) = match (stored, live_err) {
            (Some(f), _) => f,
            (None, Some(e)) => {
                let _ = slint::invoke_from_event_loop(move || {
                    let mut s = st.lock().unwrap();
                    if s.capture_seq == seq {
                        capture_failed(&mut s, e);
                    }
                    sync_ui(&s);
                });
                return;
            }
            (None, None) => {
                let _ = slint::invoke_from_event_loop(move || {
                    let mut s = st.lock().unwrap();
                    if s.capture_seq == seq {
                        capture_failed(&mut s, "Camera timed out — try again.".into());
                    }
                    sync_ui(&s);
                });
                return;
            }
        };
        match encode_jpeg_rgb(&raw, w, h) {
            Ok(jpeg) => {
                let cap = Captured { rgba: rgb_to_rgba(&raw), width: w, height: h, jpeg };
                let _ = slint::invoke_from_event_loop(move || {
                    let applied = {
                        let mut s = st.lock().unwrap();
                        apply_capture(&mut s, seq, cap)
                    };
                    if applied {
                        start_countdown(&st, 10);
                    }
                    let s = st.lock().unwrap();
                    sync_ui(&s);
                });
            }
            Err(e) => {
                let _ = slint::invoke_from_event_loop(move || {
                    let mut s = st.lock().unwrap();
                    if s.capture_seq == seq {
                        capture_failed(&mut s, e);
                    }
                    sync_ui(&s);
                });
            }
        }
    });
}
fn submit_attendance(state: &Shared) {
    let req = {
        let mut s = state.lock().unwrap();
        let Some(image) = s.jpeg.clone() else {
            fail(&mut s, "No photo captured yet.".into());
            sync_ui(&s);
            return;
        };
        if !s.busy.is_empty() {
            return;
        }
        s.error.clear();
        s.busy = "Submitting…".into();
        s.countdown = None;
        s.countdown_seq += 1;
        sync_ui(&s);
        (s.server.clone(), s.roll.clone(), image)
    };
    let st = state.clone();
    std::thread::spawn(move || {
        let (server, roll, jpeg) = req;
        let res = post_compare(&server, &roll, &jpeg);
        let _ = slint::invoke_from_event_loop(move || {
            match res {
                Ok(msg) => {
                    let mut s = st.lock().unwrap();
                    s.busy.clear();
                    s.error.clear();
                    s.step = Step::Success;
                    s.success_info = msg;
                    s.countdown = None;
                    s.countdown_seq += 1;
                    let seq = s.success_seq + 1;
                    s.success_seq = seq;
                    sync_ui(&s);
                    let st2 = st.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(3));
                        let _ = slint::invoke_from_event_loop(move || {
                            let mut s = st2.lock().unwrap();
                            if s.success_seq != seq || s.step != Step::Success {
                                return;
                            }
                            s.roll.clear();
                            s.jpeg = None;
                            s.success_info.clear();
                            goto_enter_roll(&mut s);
                            sync_ui(&s);
                        });
                    });
                }
                Err(e) => {
                    {
                        let mut s = st.lock().unwrap();
                        fail(&mut s, e);
                        sync_ui(&s);
                    }
                    // Failed submit arms a 30 s background timer instead of
                    // going dead: the failure text moves into the preview
                    // title, the fixed slot stays empty down to 10 s, then
                    // the countdown itself surfaces. Retake / Cancel stay
                    // keyboard-reachable (Enter retakes, Escape cancels)
                    // throughout.
                    start_countdown(&st, 30);
                }
            }
        });
    });
}

pub fn build_app() -> Result<(AppWindow, Shared), slint::PlatformError> {
    // Default to the software renderer where a display server exists:
    // softbuffer instead of GL-on-CPU (llvmpipe) measured ~5x less idle
    // RSS (140 -> 26 MB) and ~half the working CPU with identical timings.
    // Only the software renderer is compiled in (FemtoVG GL was removed
    // for size), so naming another renderer falls back to software.
    // The pin applies only when DISPLAY/WAYLAND_DISPLAY is present; on a
    // bare KMS console SLINT_BACKEND stays unset so the backend selector
    // falls through to the compiled-in linuxkms backend automatically.
    if std::env::var_os("SLINT_BACKEND").is_none() {
        let has_display = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("DISPLAY").is_some();
        if has_display {
            std::env::set_var("SLINT_BACKEND", "winit-software");
        }
    }
    let ui = AppWindow::new()?;
    let server = server_url();
    let state: Shared = Arc::new(Mutex::new(App {
        ui: ui.as_weak(),
        server,
        roll: String::new(),
        step: Step::EnterRoll,
        error: String::new(),
        busy: String::new(),
        jpeg: None,
        preview_pixels: None,
        preview_label: String::new(),
        success_info: String::new(),
        live_seq: 0,
        live_active: false,
        live_full: None,
        live_error: None,
        countdown: None,
        countdown_seq: 0,
        success_seq: 0,
        capture_seq: 0,
    }));
    {
        let s = state.lock().unwrap();
        sync_ui(&s);
    }

    // Focus the keyboard scope shortly after startup. `init => fs.focus()`
    // in markup runs before the window is mapped and does not stick, leaving
    // physical keys dead until the first click. (Without this, typing on a
    // fresh boot goes nowhere — caught by the windowed E2E.)
    // Kept alive in main() until ui.run() returns.
    let _focus_timer = {
        let weak = ui.as_weak();
        let focus_timer = slint::Timer::default();
        focus_timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(500),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_refocus();
                }
            },
        );
        focus_timer
    };

    {
        let st = state.clone();
        ui.on_key_typed(move |t: SharedString| {
            let mut s = st.lock().unwrap();
            if s.step != Step::EnterRoll {
                return;
            }
            for ch in t.chars() {
                if ch.is_ascii_alphanumeric() {
                    s.roll.push(ch.to_ascii_uppercase());
                }
            }
            s.error.clear();
            sync_ui(&s);
        });
    }
    {
        let st = state.clone();
        ui.on_delete_pressed(move || {
            let mut s = st.lock().unwrap();
            s.roll.pop();
            sync_ui(&s);
        });
    }
    {
        let st = state.clone();
        ui.on_enter_pressed(move || verify_roll(&st));
    }
    {
        let st = state.clone();
        ui.on_verify(move || verify_roll(&st));
    }
    {
        let st = state.clone();
        ui.on_capture(move || capture_photo(&st));
    }
    {
        let st = state.clone();
        ui.on_submit(move || submit_attendance(&st));
    }
    {
        let st = state.clone();
        ui.on_cancel(move || {
            let mut s = st.lock().unwrap();
            s.countdown_seq += 1;
            // Explicit Cancel leaves no trace: web clears too (parity).
            s.error.clear();
            goto_enter_roll(&mut s);
            sync_ui(&s);
        });
    }
    {
        let st = state.clone();
        ui.on_retake(move || retake_to_camera(&st));
    }

    Ok((ui, state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_keeps_unreserved() {
        assert_eq!(url_encode("CS101"), "CS101");
        assert_eq!(url_encode("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn downscale_keeps_small_frames() {
        let src = vec![7u8; 8 * 4 * 4];
        let (w, h, out) = downscale(&src, 8, 4, 480);
        assert_eq!((w, h), (8, 4));
        assert_eq!(out, src);
    }

    #[test]
    fn capture_generation_guards_stale_frames() {
        // Mirrors the windowed cancel race: a late frame with a stale seq
        // must be dropped, a fresh one applied.
        let mut s = App {
            ui: Weak::<AppWindow>::default(),
            server: "http://localhost:5003".into(),
            roll: "CS101".into(),
            step: Step::Camera,
            error: String::new(),
            busy: "Capturing…".into(),
            jpeg: None,
            preview_pixels: None,
            preview_label: String::new(),
            success_info: String::new(),
            live_seq: 0,
            live_active: false,
            live_full: None,
            live_error: None,
            countdown: None,
            countdown_seq: 0,
            success_seq: 0,
            capture_seq: 5,
        };
        let frame = || Captured {
            rgba: vec![9u8; 8 * 4 * 4],
            width: 8,
            height: 4,
            jpeg: vec![1, 2, 3],
        };
        s.capture_seq += 1; // cancel path: goto_enter_roll bumps the generation
        s.step = Step::EnterRoll;
        assert!(!apply_capture(&mut s, 5, frame()));
        assert_eq!(s.step, Step::EnterRoll);
        assert!(s.jpeg.is_none());
        s.step = Step::Camera;
        s.capture_seq += 1;
        let seq = s.capture_seq;
        assert!(apply_capture(&mut s, seq, frame()));
        assert_eq!(s.step, Step::Preview);
        assert!(s.jpeg.is_some());
    }

    /// Deterministic UI tests: drive the real .slint view through Slint's
    /// headless testing backend (no display, no Xvfb flakiness).
    mod headless_ui {
        use super::*;
        use slint::platform::WindowEvent;

        fn setup() -> (AppWindow, Shared) {
            // No-event-loop backend: each test thread gets its own backend
            // (the threaded backend variants bind the platform to the init
            // thread and break under cargo's multi-threaded runner, where
            // every #[test] runs on its own thread). Keyboard dispatch and
            // callback invoke_* are synchronous, so they work without a
            // running loop; worker-thread invoke_from_event_loop calls fail
            // silently here and are NOT asserted in unit tests (covered by
            // tests/e2e.rs instead).
            std::thread_local! {
                static INIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
            }
            INIT.with(|f| {
                if !f.get() {
                    i_slint_backend_testing::init_no_event_loop();
                    f.set(true);
                }
            });
            build_app().expect("build app")
        }

        fn key(ui: &AppWindow, text: &str) {
            ui.window().dispatch_event(WindowEvent::KeyPressed {
                text: text.into(),
            });
            ui.window().dispatch_event(WindowEvent::KeyReleased {
                text: text.into(),
            });
        }

        #[test]
        fn typing_appends_uppercase_roll() {
            let (ui, state) = setup();
            key(&ui, "a");
            key(&ui, "1");
            assert_eq!(state.lock().unwrap().roll, "A1");
            assert_eq!(ui.get_roll().as_str(), "A1");
        }

        #[test]
        fn backspace_deletes() {
            let (ui, state) = setup();
            key(&ui, "A");
            key(&ui, "B");
            key(&ui, "\u{8}"); // what winit Backspace maps to (see to_slint_key)
            assert_eq!(state.lock().unwrap().roll, "A");
        }

        #[test]
        fn ignored_outside_enter_roll() {
            let (ui, state) = setup();
            {
                let mut s = state.lock().unwrap();
                s.step = Step::Camera;
                sync_ui(&s);
            }
            key(&ui, "Z");
            assert_eq!(state.lock().unwrap().roll, "");
        }

        #[test]
        fn enter_triggers_verify_busy() {
            // verify() must at least leave enter-roll with the busy
            // indicator set (proves Enter is wired end to end). The
            // background HTTP thread's invoke_from_event_loop fails
            // silently under init_no_event_loop, so only the synchronous
            // state is asserted here; the pumped path is covered by
            // tests/e2e.rs.
            let (ui, state) = setup();
            key(&ui, "C");
            key(&ui, "\n");
            let s = state.lock().unwrap();
            assert_eq!(s.roll, "C");
            assert!(!s.busy.is_empty());
            assert_eq!(ui.get_busy_text().as_str(), s.busy.as_str());
            drop(s);
            // Let the background thread finish against closed port; must not panic.
            std::thread::sleep(std::time::Duration::from_millis(500));
        }

        #[test]
        fn button_callbacks_match_keyboard() {
            // on-screen keyboard path: same state transitions as physical keys.
            let (ui, state) = setup();
            ui.invoke_key_typed("Q".into());
            ui.invoke_key_typed("2".into());
            assert_eq!(state.lock().unwrap().roll, "Q2");
            ui.invoke_delete_pressed();
            assert_eq!(state.lock().unwrap().roll, "Q");
        }

        #[test]
        fn failed_preview_enter_retakes() {
            // Error on preview (e.g. face not recognised): Enter retakes
            // instead of resubmitting the known-bad frame.
            let (ui, state) = setup();
            {
                let mut s = state.lock().unwrap();
                s.step = Step::Preview;
                s.roll = "24CS001".into();
                s.jpeg = Some(vec![1, 2, 3]);
                s.error = "Face not recognised".into();
                sync_ui(&s);
            }
            key(&ui, "\n");
            assert_eq!(state.lock().unwrap().step, Step::Camera);
            // Defuse the timer threads the retake started (headless has no
            // event loop, so stop them explicitly like the retake test).
            {
                let mut s = state.lock().unwrap();
                s.countdown_seq += 1;
                s.live_seq += 1;
                s.countdown = None;
                sync_ui(&s);
            }
        }

        #[test]
        fn failed_preview_esc_cancels() {
            // Error on preview: Escape follows the secondary button
            // (Cancel) home instead of retaking, so Cancel stays
            // keyboard-reachable while Enter retakes.
            let (ui, state) = setup();
            {
                let mut s = state.lock().unwrap();
                s.step = Step::Preview;
                s.roll = "24CS001".into();
                s.jpeg = Some(vec![1, 2, 3]);
                s.error = "Face not recognised".into();
                sync_ui(&s);
            }
            key(&ui, "\u{1b}"); // what winit Escape maps to
            {
                let s = state.lock().unwrap();
                assert_eq!(s.step, Step::EnterRoll);
                assert!(s.error.is_empty());
            }
        }

        #[test]
        fn retake_returns_to_camera_with_roll() {
            // Preview Retake must restart the camera flow, not go home:
            // roll and step say Camera, rejected jpeg is dropped, and the
            // loopback is clean — no error carried into Step 2.
            let (ui, state) = setup();
            {
                let mut s = state.lock().unwrap();
                s.step = Step::Preview;
                s.roll = "24CS001".into();
                s.jpeg = Some(vec![1, 2, 3]);
                s.error = "Face not recognised".into();
                sync_ui(&s);
            }
            ui.invoke_retake();
            {
                let s = state.lock().unwrap();
                assert_eq!(s.step, Step::Camera);
                assert_eq!(s.roll, "24CS001");
                assert!(s.jpeg.is_none());
                assert!(s.error.is_empty());
            }
            // Defuse the countdown/live threads the retake started:
            // headless has no event loop, so stop them explicitly.
            {
                let mut s = state.lock().unwrap();
                s.countdown_seq += 1;
                s.live_seq += 1;
                s.countdown = None;
                sync_ui(&s);
            }
        }

    }
}
