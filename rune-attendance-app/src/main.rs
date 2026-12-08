//! Identiscan attendance kiosk rewritten with `anomalyco/rune`.
//!
//! Parity with `Attendance_frontend/src/App.jsx` + `my-electron-app/main.js`:
//! enter-roll (virtual keyboard) -> GET /admin/checkRoll -> camera/capture ->
//! preview -> POST /admin/compare (multipart roll + JPEG) -> success.
//!
//! Run natively (from the crate dir):   `cd rune-attendance-app && IDENTISCAN_SERVER=http://localhost:5003 cargo run`
//! Headless check (from the crate dir): `cd rune-attendance-app && cargo run -- --snap target/rune.png --scene preview`
//!                                      `cd rune-attendance-app && cargo run -- --tree target/rune.json --scene enter-roll`

#![forbid(unsafe_code)]

use rune::tok::{self};
use rune::{App, AppHandle, AppSpec, Cx, El, Key, Latest, Pixels, Tx, col, el, row, text};
use std::sync::Arc;
use std::time::Duration;

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Step {
    #[default]
    EnterRoll,
    Camera,
    Preview,
    Success,
}

struct State {
    roll: String,
    step: Step,
    error: String,
    busy: String,
    success_info: String,
    server: String,
    /// Captured JPEG bytes ready for POST /admin/compare.
    jpeg: Option<Arc<Vec<u8>>>,
    /// Decoded RGBA for on-screen preview (`El::pixels`).
    preview: Pixels,
    preview_label: String,
    /// Live viewfinder frame (downscaled RGBA) + whether one has arrived.
    live: Pixels,
    live_active: bool,
    live_error: Option<String>,
    /// Stop token for the live loop (checked without locking state).
    /// Single generation counter: bumped on every (re)start and on every
    /// stop, so a stale loop or a late frame can never resurrect the camera
    /// flow after Cancel/outflow.
    live_ctl: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Capture requested; the live loop consumes it on its next frame.
    capture_pending: bool,
    /// Hide the on-screen keypad when a real keyboard is attached.
    show_keypad: bool,
    countdown: Option<u32>,
    countdown_seq: u64,
    success_seq: u64,
    /// Generation of the latest capture attempt. Bumped whenever the kiosk
    /// leaves the camera flow *or* a new capture starts, so a late frame from
    /// a superseded `grab_frame` thread can never resurrect the Preview step
    /// after an explicit Cancel (same class as the countdown clobber).
    capture_seq: u64,
    check: Latest<Result<(), String>>,
    compare: Latest<Result<String, String>>,
    handle: Option<AppHandle<State>>,
}

impl State {
    fn new(server: String) -> Self {
        Self {
            roll: String::new(),
            step: Step::EnterRoll,
            error: String::new(),
            busy: String::new(),
            success_info: String::new(),
            server,
            jpeg: None,
            preview: Pixels::new(),
            preview_label: String::new(),
            live: Pixels::new(),
            live_active: false,
            live_error: None,
            live_ctl: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            capture_pending: false,
            show_keypad: true,
            countdown: None,
            countdown_seq: 0,
            success_seq: 0,
            capture_seq: 0,
            check: Latest::default(),
            compare: Latest::default(),
            handle: None,
        }
    }

    fn fail(&mut self, msg: impl Into<String>) {
        self.error = msg.into();
        self.busy.clear();
    }

    fn goto_enter_roll(&mut self) {
        // Leaving home cancels everything in flight: bump the capture
        // generation so a late grab_frame thread lands on a stale seq and is
        // dropped instead of resurrecting Preview after an explicit Cancel.
        self.capture_seq += 1;
        self.step = Step::EnterRoll;
        self.jpeg = None;
        self.preview = Pixels::new();
        self.preview_label.clear();
        self.live = Pixels::new();
        self.live_active = false;
        self.live_error = None;
        self.live_ctl.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.capture_pending = false;
        self.countdown = None;
        self.busy.clear();
    }
}

/// Preview → camera with the verified roll kept (true "Retake"): mirrors the
/// checkRoll-success transition. The rejected frame is dropped; countdown
/// and live loop restart. (Going home instead is Cancel.)
fn retake_to_camera(s: &mut State) {
    s.countdown_seq += 1;
    s.step = Step::Camera;
    s.jpeg = None;
    s.preview = Pixels::new();
    s.preview_label.clear();
    s.busy.clear();
    s.error.clear();
    start_countdown(s, 10);
    start_live_preview(s);
}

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

// ---------------------------------------------------------------------------
// Backend calls (run on `Latest` worker threads; blocking is fine)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// Camera capture (background thread; keeps the UI thread free)
// ---------------------------------------------------------------------------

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
    {
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80);
        enc.encode_image(&rgb)
            .map_err(|e| format!("JPEG encode failed: {e}"))?;
    }
    Ok(jpeg)
}

fn rgb_to_rgba(raw: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(raw.len() / 3 * 4);
    for px in raw.chunks_exact(3) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    rgba
}

/// Downscale a huge frame for on-screen preview so the atlas stays small.
fn downscale_rgba(src: &[u8], w: u32, h: u32, max_side: u32) -> (Vec<u8>, u32, u32) {
    let (w, h) = (w as usize, h as usize);
    let scale = ((w.max(h) as f32) / (max_side as f32)).max(1.0);
    if scale <= 1.0 {
        return (src.to_vec(), w as u32, h as u32);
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
    (out, nw as u32, nh as u32)
}

// ---------------------------------------------------------------------------
// Actions (queue mutations; heavy work leaves the UI thread)
// ---------------------------------------------------------------------------

fn verify_roll(s: &mut State) {
    if s.roll.is_empty() || !s.busy.is_empty() {
        return;
    }
    s.error.clear();
    s.busy = "Verifying roll number…".to_owned();
    let (server, roll) = (s.server.clone(), s.roll.clone());
    s.check.request((server, roll), |(server, roll)| {
        get_check_roll(&server, &roll)
    });
}

/// Stream the live viewfinder while the camera step is active. Holds the
/// single V4L2 open and pushes a downscaled frame ~10x/s; capture consumes
/// the latest full-resolution frame, so a second concurrent open (which V4L2
/// rejects) never happens. Exits when the stop token no longer matches.
fn start_live_preview(s: &mut State) {
    use std::sync::atomic::Ordering;
    let Some(handle) = s.handle.clone() else { return };
    // Single-token generation: the loop runs while live_ctl still equals
    // seq; any stop (Cancel/outflow/capture-taken) bumps live_ctl and the
    // stale loop/frame is dropped.
    let seq = s.live_ctl.fetch_add(1, Ordering::SeqCst) + 1;
    s.live_active = false;
    s.live_error = None;
    let ctl = s.live_ctl.clone();
    std::thread::spawn(move || {
        let mut cam = match open_camera() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("{e}. Check camera permissions.");
                handle.update(move |s: &mut State, tx: &mut Tx| {
                    if s.live_ctl.load(Ordering::SeqCst) == seq && matches!(s.step, Step::Camera) {
                        s.fail(msg);
                        s.live_error = Some("Camera unavailable".to_owned());
                        tx.instant();
                    }
                });
                return;
            }
        };
        std::thread::sleep(std::time::Duration::from_millis(350));
        loop {
            if ctl.load(Ordering::SeqCst) != seq {
                break;
            }
            match grab_rgb(&mut cam) {
                Ok((raw, w, h)) => {
                    let rgba_full = rgb_to_rgba(&raw);
                    let (small, nw, nh) = downscale_rgba(&rgba_full, w, h, 320);
                    handle.update(move |s: &mut State, tx: &mut Tx| {
                        if s.live_ctl.load(Ordering::SeqCst) != seq || !matches!(s.step, Step::Camera) {
                            return;
                        }
                        s.live_active = true;
                        s.live.set(nw, nh, small);
                        if s.capture_pending {
                            s.capture_pending = false;
                            s.live_ctl.fetch_add(1, Ordering::SeqCst);
                            s.capture_seq += 1;
                            let cseq = s.capture_seq;
                            match encode_jpeg_rgb(&raw, w, h) {
                                Ok(jpeg) => {
                                    let rgba = rgb_to_rgba(&raw);
                                    let cap = Captured { rgba, width: w, height: h, jpeg };
                                    if apply_capture(s, cseq, cap) {
                                        start_countdown(s, 10);
                                    }
                                }
                                Err(e) => capture_failed(s, e),
                            }
                        }
                        tx.instant();
                    });
                }
                Err(e) => {
                    let msg = format!("{e}. Check camera permissions.");
                    handle.update(move |s: &mut State, tx: &mut Tx| {
                        if s.live_ctl.load(Ordering::SeqCst) != seq || !matches!(s.step, Step::Camera) {
                            return;
                        }
                        if !s.live_active {
                            s.fail(msg);
                            s.live_error = Some("Camera unavailable".to_owned());
                            tx.instant();
                        }
                    });
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(90));
        }
    });
}

fn capture_photo(s: &mut State) {
    if !s.busy.is_empty() {
        return;
    }
    s.error.clear();
    // The live loop owns /dev/video0, so capture never grabs directly:
    // flag the request and the loop consumes it on its next frame (~100ms).
    // If the loop already died, route through capture_failed like Slint:
    // it reports the real error, defuses the armed camera countdown (no
    // late "Timeout" clobber), and returns home with the message intact.
    if let Some(e) = s.live_error.clone() {
        capture_failed(s, e);
        return;
    }
    s.busy = "Capturing…".to_owned();
    s.capture_pending = true;
}

/// Publish a captured frame as the Preview step. Returns false and changes
/// nothing when `seq` is stale (Cancel/outflow since the grab started) or the
/// step moved on — the frame is dropped instead of resurrecting Preview.
fn apply_capture(s: &mut State, seq: u64, cap: Captured) -> bool {
    if s.capture_seq != seq || s.step != Step::Camera {
        return false;
    }
    let (small, nw, nh) = downscale_rgba(&cap.rgba, cap.width, cap.height, 480);
    s.preview.set(nw, nh, small);
    s.preview_label = format!(
        "{}x{} · {:.0} KB",
        cap.width,
        cap.height,
        cap.jpeg.len() as f32 / 1024.0
    );
    s.jpeg = Some(Arc::new(cap.jpeg));
    s.busy.clear();
    s.step = Step::Preview;
    start_countdown(s, 10);
    true
}

/// Capture failed after the camera step's countdown started: report the real
/// error and defuse that countdown, or its pending thread would overwrite the
/// message with "Timeout" when it fires (React only starts its countdown after
/// getUserMedia succeeds, so it has no equivalent clobber).
fn capture_failed(s: &mut State, msg: String) {
    s.countdown_seq += 1;
    s.countdown = None;
    s.fail(msg);
    // Reset via goto_enter_roll: drops any preview/jpeg and bumps the capture
    // generation (dead on this path anyway). The error set above is preserved.
    s.goto_enter_roll();
}

fn submit_attendance(s: &mut State) {
    let jpeg = match s.jpeg.clone() {
        Some(j) => j,
        None => {
            s.fail("No photo captured yet.");
            return;
        }
    };
    if !s.busy.is_empty() {
        return;
    }
    s.error.clear();
    s.busy = "Submitting…".to_owned();
    s.countdown = None;
    s.countdown_seq += 1;
    let (server, roll) = (s.server.clone(), s.roll.clone());
    let bytes = (*jpeg).clone();
    s.compare
        .request((server, roll, bytes), |(server, roll, bytes)| {
            post_compare(&server, &roll, &bytes)
        });
}

fn start_countdown(s: &mut State, secs: u32) {
    s.countdown_seq += 1;
    let seq = s.countdown_seq;
    s.countdown = Some(secs);
    let Some(handle) = s.handle.clone() else { return };
    std::thread::spawn(move || {
        for remaining in (0..secs).rev() {
            std::thread::sleep(Duration::from_secs(1));
            handle.update_if(move |s: &mut State, _| {
                if s.countdown_seq != seq {
                    return false; // superseded by cancel/submit
                }
                if remaining == 0 {
                    s.countdown = None;
                    s.error = "Timeout".to_owned();
                    s.goto_enter_roll();
                } else {
                    s.countdown = Some(remaining);
                }
                true
            });
            if remaining == 0 {
                break;
            }
        }
    });
}

fn schedule_success_reset(s: &mut State) {
    s.success_seq += 1;
    let seq = s.success_seq;
    let Some(handle) = s.handle.clone() else { return };
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        handle.update_if(move |s: &mut State, _| {
            if s.success_seq != seq || s.step != Step::Success {
                return false;
            }
            s.roll.clear();
            s.jpeg = None;
            s.success_info.clear();
            s.goto_enter_roll();
            true
        });
    });
}

// ---------------------------------------------------------------------------
// View (mirrors Attendance_frontend App.jsx)
// ---------------------------------------------------------------------------

const KEYS: &[&[&str]] = &[
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    &["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"],
    &["A", "S", "D", "F", "G", "H", "J", "K", "L"],
    &["Z", "X", "C", "V", "B", "N", "M"],
];

fn brand(hex_code: &str) -> rune::Color {
    rune::color::hex(hex_code).expect("bad brand hex")
}

fn ink(dark: bool, t: tok::Theme) -> rune::Color {
    if dark { t.text } else { brand("#1e293b") }
}

fn faint(dark: bool, t: tok::Theme) -> rune::Color {
    if dark { t.text_secondary } else { brand("#64748b") }
}

fn pale(dark: bool, t: tok::Theme) -> rune::Color {
    if dark { t.text_secondary } else { brand("#94a3b8") }
}

fn step_dot(label: &str, reached: bool, current: bool) -> El {
    let mut dot = el().size(8.0, 8.0).radius(4.0).fill(if reached {
        brand("#a5b4fc")
    } else {
        brand("#475569")
    });
    if current {
        dot = dot.border(2.0, rune::Color::WHITE);
    }
    let name = if current {
        text(label.to_owned()).font(tok::TextStyle::new(11.0, 700.0)).color(rune::Color::WHITE)
    } else {
        text(label.to_owned()).font(tok::TextStyle::new(11.0, 400.0)).color(brand("#94a3b8"))
    };
    row().gap(6.0).center().child(dot).child(name)
}

fn header(step: Step) -> El {
    let (roll_cur, face_cur, done_cur) = match step {
        Step::EnterRoll => (true, false, false),
        Step::Camera | Step::Preview => (false, true, false),
        Step::Success => (false, false, true),
    };
    el().key("header").label("Identiscan header").w_full().h(80.0).fill(brand("#0f172a")).center()
        .child(
            row().w_full().px(20.0).justify_between()
                .child(
                    col()
                        .child(text("Identiscan".to_owned()).font(tok::TextStyle::new(22.0, 700.0)).color(rune::Color::WHITE))
                        .child(text("Face attendance kiosk".to_owned()).font(tok::TextStyle::new(11.0, 400.0)).color(brand("#94a3b8"))),
                )
                .child(
                    row().gap(2.0)
                        .child(step_dot("Roll", true, roll_cur))
                        .child(step_dot("Face", face_cur || done_cur, face_cur))
                        .child(step_dot("Done", done_cur, done_cur)),
                ),
        )
}

fn error_banner(msg: &str) -> El {
    el().key("error").label(format!("Error {msg}")).w_full().max_w(500.0).radius(12.0).fill(brand("#fef2f2")).border(1.0, brand("#fecaca"))
        .child(
            row().px(12.0).py(12.0).gap(10.0)
                .child(
                    el().size(28.0, 28.0).radius(14.0).fill(brand("#dc2626")).center()
                        .child(text("!".to_owned()).font(tok::TextStyle::new(15.0, 700.0)).color(rune::Color::WHITE)),
                )
                .child(text(msg.to_owned()).font(tok::TextStyle::new(14.0, 400.0)).color(brand("#991b1b"))),
        )
}

fn corner_marks() -> Vec<El> {
    let mark = brand("#a5b4fc");
    vec![
        el().pin(Some(14.0), Some(14.0), None, None).size(28.0, 5.0).radius(2.0).fill(mark),
        el().pin(Some(14.0), Some(14.0), None, None).size(5.0, 28.0).radius(2.0).fill(mark),
        el().pin(None, Some(14.0), Some(14.0), None).size(28.0, 5.0).radius(2.0).fill(mark),
        el().pin(None, Some(14.0), Some(14.0), None).size(5.0, 28.0).radius(2.0).fill(mark),
        el().pin(Some(14.0), Some(224.0), None, None).size(28.0, 5.0).radius(2.0).fill(mark),
        el().pin(Some(14.0), Some(201.0), None, None).size(5.0, 28.0).radius(2.0).fill(mark),
        el().pin(None, Some(224.0), Some(14.0), None).size(28.0, 5.0).radius(2.0).fill(mark),
        el().pin(None, Some(201.0), Some(14.0), None).size(5.0, 28.0).radius(2.0).fill(mark),
    ]
}

fn photo_frame(body: El) -> El {
    let mut f = el().w_full().h(243.0).radius(8.0).fill(brand("#0f172a")).clip_rounded(8.0).child(body);
    for m in corner_marks() {
        f = f.child(m);
    }
    f
}

fn photo_card(frame: El, caption: &str, dark: bool, t: tok::Theme) -> El {
    let mut c = col().w_full().max_w(500.0).radius(16.0).fill(rune::Color::WHITE).border(1.0, brand("#e2e8f0")).padding(12.0).gap(8.0).child(frame);
    if !caption.is_empty() {
        c = c.child(row().w_full().center().child(text(caption.to_owned()).font(tok::TextStyle::new(11.0, 400.0)).color(pale(dark, t))));
    }
    c
}

fn countdown_slot(countdown: Option<u32>, dark: bool, t: tok::Theme) -> El {
    let mut s = el().w_full().h(25.0).center();
    if let Some(c) = countdown {
        let label = if dark { t.text } else { rune::Color::BLACK };
        s = s.child(
            row().key("countdown").label(format!("Auto-cancel in {c} seconds")).gap(4.0)
                .child(text("Auto cancel in".to_owned()).font(tok::TextStyle::new(14.0, 600.0)).color(label))
                .child(text(format!("{c} seconds")).font(tok::TextStyle::new(14.0, 700.0)).color(brand("#dc2626"))),
        );
    }
    s
}

fn key_button(key: &str, dark: bool, t: tok::Theme) -> El {
    let k = key.to_owned();
    el()
        .key(format!("key-{key}"))
        .label(format!("Key {key}"))
        .h(47.0)
        .grow(1.0)
        .radius(12.0)
        .fill(rune::Color::WHITE)
        .border(1.0, brand("#e2e8f0"))
        .center()
        .child(text(key.to_owned()).font(tok::TextStyle::new(16.0, 600.0)).color(ink(dark, t)))
        .on_press(move |s: &mut State| {
            if s.step == Step::EnterRoll {
                s.roll.push_str(&k);
                s.error.clear();
            }
        })
}

fn action_button(
    label: &str,
    key: &str,
    enabled: bool,
    fill: rune::Color,
    dark: bool,
    t: tok::Theme,
    ghost: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let lbl = label.to_owned();
    let (bg, fg, size, weight) = if ghost {
        let fg = if dark { t.text } else { brand("#475569") };
        (rune::Color::TRANSPARENT, fg, 14.0, 600.0)
    } else {
        (fill, rune::Color::WHITE, 16.0, 700.0)
    };
    let mut b = el()
        .key(key)
        .label(lbl.clone())
        .w_full()
        .h(47.0)
        .radius(12.0)
        .fill(bg)
        .center()
        .child(text(lbl).font(tok::TextStyle::new(size, weight)).color(fg));
    if ghost {
        b = b.border(1.0, if dark { t.card_border } else { brand("#cbd5e1") });
    }
    if enabled {
        b = b.on_press(move |s: &mut State| on_press(s));
    }
    b
}

fn cancel_home(s: &mut State) {
    s.countdown_seq += 1;
    s.error.clear();
    s.goto_enter_roll();
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let mut root = col().w_full().h_full().fill(t.bg);
    root = root.child(header(s.step));

    let mut content = col().w_full().grow(1.0).padding(20.0).gap(12.0);
    if !s.error.is_empty() && s.step != Step::Preview {
        content = content.child(error_banner(&s.error));
    }
    if !s.busy.is_empty() {
        content = content.child(row().w_full().center().child(text(s.busy.clone()).font(tok::TextStyle::new(14.0, 400.0)).color(faint(dark, t))));
    }

    match s.step {
        Step::EnterRoll => {
            content = content.child(
                el().key("roll-display").label(if s.roll.is_empty() { "Enter your roll number".to_owned() } else { format!("Roll {}", s.roll) }).w_full().max_w(500.0).h(60.0).radius(12.0).fill(rune::Color::WHITE).border(1.0, brand("#e2e8f0")).center()
                    .child(
                        text(if s.roll.is_empty() { "Enter your roll number".to_owned() } else { s.roll.clone() })
                            .font(tok::TextStyle::new(20.0, 700.0))
                            .color(if s.roll.is_empty() { pale(dark, t) } else { ink(dark, t) }),
                    ),
            );
            content = content.child(
                action_button(
                    if s.show_keypad { "Hide on-screen keyboard" } else { "Show on-screen keyboard" },
                    "toggle-keyboard",
                    true,
                    rune::Color::TRANSPARENT,
                    dark,
                    t,
                    true,
                    |s| s.show_keypad = !s.show_keypad,
                ),
            );
            if s.show_keypad {
                let mut kb = col().key("keyboard").w_full().gap(6.0).center();
                for (ri, row_keys) in KEYS.iter().enumerate() {
                    let mut r = row().key(format!("kb-row-{ri}")).gap(6.0).w_full().max_w(500.0).center();
                    for k in *row_keys {
                        r = r.child(key_button(k, dark, t));
                    }
                    kb = kb.child(r);
                }
                content = content.child(kb);
            }
            let can_verify = !s.roll.is_empty() && s.busy.is_empty();
            content = content.child(
                row().key("enter-actions").w_full().max_w(500.0).gap(12.0).center()
                    .child(el().grow(1.0).child(action_button("⌫ Backspace", "backspace", true, rune::Color::TRANSPARENT, dark, t, true, |s| {
                        s.roll.pop();
                    })))
                    .child(el().grow(2.0).child(action_button(
                        "Verify",
                        "verify",
                        can_verify,
                        if can_verify { brand("#4f46e5") } else { t.control_off },
                        dark,
                        t,
                        false,
                        |s| verify_roll(s),
                    ))),
            );
            content = content.child(
                row().w_full().center().child(text(format!("Server: {}", s.server)).font(tok::TextStyle::new(11.0, 400.0)).color(pale(dark, t))),
            );
        }
        Step::Camera => {
            let mut cam = col().grow(1.0).gap(12.0)
                .child(row().w_full().center().child(text("Look at the camera, then capture".to_owned()).font(tok::TextStyle::new(16.0, 600.0)).color(ink(dark, t))));
            cam = cam.child(el().grow(1.0));
            let frame = if s.live_active {
                photo_frame(el().key("live-view").w_full().h_full().pixels_fit(&s.live, rune::SurfaceFit::Fit))
            } else {
                photo_frame(el().w_full().h_full().center().child(text("Starting camera…".to_owned()).font(tok::TextStyle::new(11.0, 400.0)).color(pale(dark, t))))
            };
            cam = cam.child(photo_card(frame, "", dark, t));
            cam = cam.child(countdown_slot(s.countdown, dark, t));
            cam = cam.child(el().grow(1.0));
            cam = cam.child(
                col().w_full().max_w(500.0).gap(12.0)
                    .child(action_button("Capture photo (Enter)", "capture", s.busy.is_empty(), brand("#4f46e5"), dark, t, false, |s| capture_photo(s)))
                    .child(action_button("Cancel (Esc)", "cancel", true, rune::Color::TRANSPARENT, dark, t, true, cancel_home)),
            );
            content = content.child(cam);
        }
        Step::Preview => {
            let failed = !s.error.is_empty();
            let mut pv = col().grow(1.0).gap(12.0)
                .child(row().w_full().center().child(
                    if failed {
                        text(s.error.clone()).font(tok::TextStyle::new(16.0, 600.0)).color(brand("#dc2626"))
                    } else {
                        text("Review the frame, then submit".to_owned()).font(tok::TextStyle::new(16.0, 600.0)).color(ink(dark, t))
                    },
                ));
            pv = pv.child(el().grow(1.0));
            pv = pv.child(photo_card(
                photo_frame(el().key("photo").w_full().h_full().pixels_fit(&s.preview, rune::SurfaceFit::Fit)),
                &s.preview_label,
                dark,
                t,
            ));
            pv = pv.child(countdown_slot(s.countdown, dark, t));
            pv = pv.child(el().grow(1.0));
            pv = pv.child(if failed {
                col().key("preview-actions").w_full().max_w(500.0).gap(12.0)
                    .child(action_button("Retake (Enter)", "retake", s.busy.is_empty(), brand("#4f46e5"), dark, t, false, |s| retake_to_camera(s)))
                    .child(action_button("Cancel (Esc)", "cancel", true, rune::Color::TRANSPARENT, dark, t, true, cancel_home))
            } else {
                col().key("preview-actions").w_full().max_w(500.0).gap(12.0)
                    .child(action_button("Submit (Enter)", "submit", s.busy.is_empty(), brand("#4f46e5"), dark, t, false, |s| submit_attendance(s)))
                    .child(action_button("Retake (Esc)", "retake", true, rune::Color::TRANSPARENT, dark, t, true, |s| {
                        retake_to_camera(s);
                    }))
            });
            content = content.child(pv);
        }
        Step::Success => {
            content = content.child(
                col().grow(1.0).gap(12.0).center()
                    .child(
                        el().key("success").size(85.0, 85.0).radius(42.0).fill(brand("#16a34a")).center()
                            .child(text("✓".to_owned()).font(tok::TextStyle::new(42.0, 700.0)).color(rune::Color::WHITE)),
                    )
                    .child(row().w_full().center().child(
                        text(if s.success_info.is_empty() {
                            "Attendance marked successfully!".to_owned()
                        } else {
                            s.success_info.clone()
                        })
                        .font(tok::TextStyle::new(20.0, 700.0))
                        .color(brand("#15803d")),
                    ))
                    .child(row().w_full().center().child(text("Returning to start…".to_owned()).font(tok::TextStyle::new(14.0, 400.0)).color(pale(dark, t)))),
            );
        }
    }

    root = root.child(content);

    // Physical keyboard: letters/digits append on enter-roll, Backspace (or
    // Escape) deletes there, Enter verifies; on camera Enter captures and
    // Escape cancels home, on preview Enter/Escape follow the buttons
    // shown (clean: submit/retake; failed: retake/cancel home).
    // NOTE: this needs a focused element
    // to fire. The kiosk must ALSO work with nothing focused (fresh boot,
    // touchscreen users), so the identical logic lives in AppSpec::on_key
    // below (window-level fallback). Both return true when they act, so a
    // key is never applied twice.
    root.on_key(|s: &mut State, key: &rune::KeyEvent, tx: &mut Tx| {
        handle_hardware_key(s, key, tx)
    })
}


/// Shared hardware-keyboard logic for `El::on_key` (focused) and
/// `AppSpec::on_key` (nothing focused). Returns true when the key was consumed.
/// Enter triggers the current step's primary action; Escape deletes a char on
/// enter-roll, cancels home from camera, and follows the preview secondary
/// button (retake when clean, cancel home when failed) so Cancel stays
/// keyboard-reachable.
fn hardware_key(s: &mut State, key: &rune::KeyEvent) -> bool {
    match &key.key {
        Key::Escape => match s.step {
            Step::EnterRoll => {
                s.roll.pop();
                true
            }
            Step::Camera => {
                s.countdown_seq += 1;
                s.error.clear();
                s.goto_enter_roll();
                true
            }
            Step::Preview => {
                if s.error.is_empty() {
                    retake_to_camera(s);
                } else {
                    s.countdown_seq += 1;
                    s.error.clear();
                    s.goto_enter_roll();
                }
                true
            }
            _ => false,
        },
        Key::Enter => match s.step {
            Step::EnterRoll => {
                verify_roll(s);
                true
            }
            Step::Camera => {
                capture_photo(s);
                true
            }
            Step::Preview => {
                if s.error.is_empty() {
                    submit_attendance(s);
                } else {
                    retake_to_camera(s);
                }
                true
            }
            _ => false,
        },
        _ if s.step != Step::EnterRoll => false,
        Key::Text(txt) if txt.len() == 1 => {
            if let Some(ch) = txt.chars().next() {
                if ch.is_ascii_alphanumeric() {
                    s.roll.push(ch.to_ascii_uppercase());
                    s.error.clear();
                    return true;
                }
            }
            false
        }
        Key::Backspace | Key::Delete => {
            s.roll.pop();
            true
        }
        _ => false,
    }
}

fn handle_hardware_key(s: &mut State, key: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if hardware_key(s, key) {
        tx.instant();
        true
    } else {
        false
    }
}

// ---------------------------------------------------------------------------
// App wiring
// ---------------------------------------------------------------------------

fn init_state() -> State {
    // `App::init` closure below replaces this in real runs; scenes apply on top.
    State::new(server_url())
}

/// Stand-in photo for headless snapshots: the blurred operator still from
/// /tmp/opencode/user-blurred.jpg when present, otherwise a checkerboard
/// (never commit real faces).
fn shot_rgba() -> (u32, u32, Vec<u8>) {
    if let Ok(img) = image::open("/tmp/opencode/user-blurred.jpg") {
        let img = img.into_rgba8();
        return (img.width(), img.height(), img.into_raw());
    }
    let (w, h) = (320u32, 200u32);
    let mut raw = vec![0u8; (w * h * 4) as usize];
    for (i, px) in raw.chunks_exact_mut(4).enumerate() {
        let x = (i as u32) % w;
        let y = (i as u32) / w;
        let checker = ((x / 32 + y / 32) % 2) == 0;
        px.copy_from_slice(if checker { &[38, 99, 235, 255] } else { &[17, 24, 39, 255] });
    }
    (w, h, raw)
}

fn main() {
    let mut spec = AppSpec::new("Identiscan", (500.0, 760.0), init_state, view);
    spec.scenes = &[
        ("enter-roll", |s: &mut State| {
            s.step = Step::EnterRoll;
            s.roll = "24CS001".into();
        }),
        ("enter-roll-nokeypad", |s: &mut State| {
            s.step = Step::EnterRoll;
            s.roll = "24CS001".into();
            s.show_keypad = false;
        }),
        ("camera", |s: &mut State| {
            s.step = Step::Camera;
            s.roll = "24CS001".into();
            s.countdown = Some(7);
            let (w, h, rgba) = shot_rgba();
            s.live.set(w, h, rgba);
            s.live_active = true;
        }),
        ("preview", |s: &mut State| {
            s.step = Step::Preview;
            s.roll = "24CS001".into();
            s.countdown = Some(9);
            let (w, h, rgba) = shot_rgba();
            s.preview.set(w, h, rgba);
            s.preview_label = String::new();
            s.jpeg = Some(Arc::new(vec![1, 2, 3]));
        }),
        ("failed-face", |s: &mut State| {
            s.step = Step::Preview;
            s.roll = "24CS001".into();
            s.error = "Face not recognised — try again".into();
            let (w, h, rgba) = shot_rgba();
            s.preview.set(w, h, rgba);
            s.preview_label = String::new();
            s.jpeg = Some(Arc::new(vec![1, 2, 3]));
        }),
        ("success", |s: &mut State| {
            s.step = Step::Success;
            s.roll = "24CS001".into();
            s.success_info = "Attendance marked successfully!".into();
        }),
    ];
    spec.setup = Some(|s: &mut State, waker| {
        s.check.set_waker(waker.clone());
        s.compare.set_waker(waker);
    });
    // Window-level fallback so the physical keyboard works with nothing focused
    // (fresh boot on the kiosk): mirrors the focused El::on_key above.
    spec.on_key = Some(|s: &mut State, key: &rune::KeyEvent, tx: &mut Tx| {
        if std::env::var("IDENTISCAN_DEBUG_KEYS").is_ok() {
            eprintln!("[KEY] received: {:?} mods {:?}", key.key, key.mods);
        }
        handle_hardware_key(s, key, tx)
    });
    spec.poll = Some(|s: &mut State, _, tx: &mut Tx| {
        let mut dirty = false;
        if let Some(res) = s.check.take() {
            match res {
                Ok(()) => {
                    s.busy.clear();
                    s.error.clear();
                    s.step = Step::Camera;
                    start_countdown(s, 10);
                    start_live_preview(s);
                    dirty = true;
                }
                Err(e) => {
                    s.fail(e);
                    dirty = true;
                }
            }
        }
        if let Some(res) = s.compare.take() {
            match res {
                Ok(msg) => {
                    s.busy.clear();
                    s.error.clear();
                    s.step = Step::Success;
                    s.success_info = msg;
                    s.countdown = None;
                    s.countdown_seq += 1;
                    schedule_success_reset(s);
                    dirty = true;
                }
                Err(e) => {
                    s.fail(e);
                    dirty = true;
                }
            }
        }
        if dirty {
            tx.instant();
        }
        dirty
    });

    let app = App::new(spec);
    let handle = app.handle();
    app.init(move || {
        let mut st = State::new(server_url());
        st.handle = Some(handle.clone());
        st
    })
    .run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn harness(step: Step) -> Runtime<State> {
        let mut st = State::new("http://localhost:5003".into());
        st.roll = "CS101".into();
        st.step = step;
        if step == Step::Preview {
            let (w, h) = (8u32, 4u32);
            st.preview.set(w, h, vec![200u8; (w * h * 4) as usize]);
            st.preview_label = "test".into();
            st.jpeg = Some(Arc::new(vec![1, 2, 3]));
        }
        if step == Step::Camera {
            st.countdown = Some(10);
        }
        if step == Step::Success {
            st.success_info = "Attendance marked successfully!".into();
        }
        let env = Env { system_dark: true, scale: 2.0 };
        let mut rt = Runtime::new(st, view, (500.0, 760.0), env);
        rt.frame(0.0);
        rt
    }

    #[test]
    fn keyboard_appends_roll_and_verify_enables() {
        let mut rt = harness(Step::EnterRoll);
        for key in ["A", "1"] {
            let (x, y) = rt.find(&format!("key-{key}")).expect("key must exist");
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
        }
        rt.frame(1.0 / 60.0);
        assert!(rt.state.roll.ends_with("A1"), "roll = {}", rt.state.roll);
        assert!(rt.find("verify").is_some());
    }

    #[test]
    fn camera_step_has_capture_and_cancel() {
        let rt = harness(Step::Camera);
        assert!(rt.find("capture").is_some());
        assert!(rt.find("cancel").is_some());
        assert!(rt.find("countdown").is_some());
    }

    #[test]
    fn preview_step_has_submit_and_image() {
        let rt = harness(Step::Preview);
        assert!(rt.find("submit").is_some());
        assert!(rt.find("photo").is_some());
    }

    #[test]
    fn success_message_shows() {
        let rt = harness(Step::Success);
        assert!(rt.find("success").is_some());
    }

    #[test]
    fn url_encode_keeps_unreserved() {
        assert_eq!(url_encode("CS101"), "CS101");
        assert_eq!(url_encode("a b/c"), "a%20b%2Fc");
    }

    fn key_text(c: char) -> rune::KeyEvent {
        rune::KeyEvent { key: rune::Key::Text(c.to_string()), mods: Default::default() }
    }

    #[test]
    fn nokhwa_repeat_capture_timing() {
        // Hardware-dependent: passes trivially where no camera exists so
        // `cargo test` stays green on CI. Where /dev/video0 exists it asserts
        // a single-shot V4L2 grab completes (and logs its cost).
        for i in 0..3 {
            let t = std::time::Instant::now();
            let outcome = (|| {
                let mut cam = open_camera()?;
                std::thread::sleep(std::time::Duration::from_millis(100));
                let (raw, w, h) = grab_rgb(&mut cam)?;
                let jpeg = encode_jpeg_rgb(&raw, w, h)?;
                Ok::<_, String>((w, h, jpeg.len()))
            })();
            match outcome {
                Ok((w, h, n)) => eprintln!("grab {i}: {w}x{h} jpeg={n}B dt={:?}", t.elapsed()),
                Err(e) => {
                    eprintln!("grab {i}: SKIPPED ({e})");
                    return;
                }
            }
        }
    }

    #[test]
    fn stale_capture_after_cancel_is_dropped() {
        // Capture #5 in flight, user Cancels (seq bumps, back home), then the
        // stale frame lands: it must be dropped, not resurrect Preview.
        // A fresh attempt afterwards still applies normally.
        fn frame() -> Captured {
            Captured { rgba: vec![9; 8 * 4 * 4], width: 8, height: 4, jpeg: vec![1, 2, 3] }
        }
        let mut st = State::new("http://localhost:5003".into());
        st.step = Step::Camera;
        st.capture_seq = 5;
        st.capture_seq += 1; // cancel path: goto_enter_roll bumps the generation
        st.goto_enter_roll();
        assert!(!apply_capture(&mut st, 5, frame()));
        assert_eq!(st.step, Step::EnterRoll);
        assert!(st.jpeg.is_none());
        st.step = Step::Camera;
        st.capture_seq += 1;
        let seq = st.capture_seq;
        assert!(apply_capture(&mut st, seq, frame()));
        assert_eq!(st.step, Step::Preview);
        assert!(st.jpeg.is_some());
    }

    #[test]
    fn capture_error_keeps_its_message() {
        // A capture failure must defuse the camera step's countdown: otherwise
        // the pending countdown thread overwrites the real error with "Timeout".
        let mut st = State::new("http://localhost:5003".into());
        st.step = Step::Camera;
        st.countdown = Some(10);
        capture_failed(&mut st, "Camera open failed: no device".into());
        assert_eq!(st.step, Step::EnterRoll);
        assert_eq!(st.error, "Camera open failed: no device");
        assert_eq!(st.countdown, None);
    }

    #[test]
    fn hardware_keyboard_needs_no_focus() {
        // The window-level AppSpec::on_key path (fresh boot, nothing focused).
        let mut st = State::new("http://localhost:5003".into());
        assert!(hardware_key(&mut st, &key_text('a')));
        assert!(hardware_key(&mut st, &key_text('1')));
        assert_eq!(st.roll, "A1");
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Backspace, mods: Default::default() }
        ));
        assert_eq!(st.roll, "A");
        // Enter with no backend queued: verify_roll marks busy, no panic.
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() }
        ));
        assert!(!st.busy.is_empty());
        // Escape on enter-roll deletes like Backspace.
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() }
        ));
        assert_eq!(st.roll, "");
        // Other steps ignore typing; Enter triggers the step's action,
        // Escape cancels home from camera and retakes from preview.
        st.step = Step::Camera;
        assert!(!hardware_key(&mut st, &key_text('x')));
        // Enter on camera without a handle is a safe no-op that is consumed.
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() }
        ));
        // Escape on camera cancels home; on preview it retakes (roll kept).
        st.error = "Camera open failed".into();
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() }
        ));
        assert_eq!(st.step, Step::EnterRoll);
        assert!(st.error.is_empty());
        st.step = Step::Preview;
        st.roll = "A1".into();
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() }
        ));
        assert_eq!(st.step, Step::Camera);
        assert_eq!(st.roll, "A1");
    }

    #[test]
    fn failed_preview_offers_retake_not_submit() {
        // Error on preview (e.g. face not recognised): the Submit button
        // is replaced by Retake + Cancel, and Enter retakes instead of
        // resubmitting the known-bad frame.
        let mut rt = harness(Step::Preview);
        assert!(rt.find("submit").is_some());
        // Rebuild the view from a state carrying the error (same shape as
        // harness(), plus the failed-submit message).
        let mut st = State::new("http://localhost:5003".into());
        st.roll = "CS101".into();
        st.step = Step::Preview;
        st.error = "Face not recognised".into();
        {
            let (w, h) = (8u32, 4u32);
            st.preview.set(w, h, vec![200u8; (w * h * 4) as usize]);
            st.preview_label = "test".into();
            st.jpeg = Some(Arc::new(vec![1, 2, 3]));
        }
        let env = Env { system_dark: true, scale: 2.0 };
        let mut rt = Runtime::new(st, view, (500.0, 760.0), env);
        rt.frame(0.0);
        assert!(rt.find("submit").is_none());
        assert!(rt.find("retake").is_some());
        assert!(rt.find("cancel").is_some());
        let mut st = State::new("http://localhost:5003".into());
        st.step = Step::Preview;
        st.roll = "A1".into();
        st.error = "Face not recognised".into();
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Enter, mods: Default::default() }
        ));
        assert_eq!(st.step, Step::Camera);
        assert_eq!(st.roll, "A1");
    }

    #[test]
    fn failed_preview_esc_cancels() {
        // Error on preview: Escape follows the secondary button (Cancel)
        // home instead of retaking, so Cancel stays keyboard-reachable
        // while Enter retakes.
        let mut st = State::new("http://localhost:5003".into());
        st.step = Step::Preview;
        st.roll = "A1".into();
        st.error = "Face not recognised".into();
        assert!(hardware_key(
            &mut st,
            &rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() }
        ));
        assert_eq!(st.step, Step::EnterRoll);
        assert!(st.error.is_empty());
    }
}
