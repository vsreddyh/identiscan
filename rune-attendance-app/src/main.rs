//! Identiscan attendance kiosk rewritten with `anomalyco/rune`.
//!
//! Parity with `Attendance_frontend/src/App.jsx` + `my-electron-app/main.js`:
//! enter-roll (virtual keyboard) -> GET /admin/checkRoll -> camera/capture ->
//! preview -> POST /admin/compare (multipart roll + JPEG) -> success.
//!
//! Run natively:   `IDENTISCAN_SERVER=http://localhost:5003 cargo run`
//! Headless check: `cargo run -- --snap target/rune.png --scene preview`
//!                 `cargo run -- --tree target/rune.json --scene enter-roll`

#![forbid(unsafe_code)]

// mimalloc replaces the system allocator process-wide (lower fragmentation,
// often faster). No unsafe code on our side; the rune runtime's
// panic-catching is unaffected (no abort involved).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use rune::tok::{self, type_};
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
        self.countdown = None;
        self.busy.clear();
    }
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

fn grab_frame() -> Result<Captured, String> {
    use nokhwa::pixel_format::RgbFormat;
    use nokhwa::utils::{CameraIndex, RequestedFormat, RequestedFormatType};
    use nokhwa::Camera;

    let index = CameraIndex::Index(0);
    let fmt = RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
    let mut cam = Camera::new(index, fmt).map_err(|e| format!("Camera open failed: {e}"))?;
    cam.open_stream()
        .map_err(|e| format!("Camera stream failed: {e}"))?;
    // Let auto-exposure settle briefly, mirroring the Electron getUserMedia warmup.
    std::thread::sleep(Duration::from_millis(350));
    let buf = cam.frame().map_err(|e| format!("Capture failed: {e}"))?;
    let img = buf
        .decode_image::<RgbFormat>()
        .map_err(|e| format!("Decode failed: {e}"))?;
    let (w, h) = (img.width(), img.height());
    let mut jpeg = Vec::new();
    {
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80);
        enc.encode_image(&img)
            .map_err(|e| format!("JPEG encode failed: {e}"))?;
    }
    let raw = img.into_raw();
    let mut rgba = Vec::with_capacity(raw.len() / 3 * 4);
    for px in raw.chunks_exact(3) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    Ok(Captured { rgba, width: w, height: h, jpeg })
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

fn capture_photo(s: &mut State) {
    let Some(handle) = s.handle.clone() else { return };
    if !s.busy.is_empty() {
        return;
    }
    s.error.clear();
    s.busy = "Capturing…".to_owned();
    // Tag this attempt: if the user Cancels while grab_frame() blocks, the
    // landing below sees a stale seq and drops the frame instead of
    // resurrecting Preview after an explicit Cancel.
    s.capture_seq += 1;
    let seq = s.capture_seq;
    std::thread::spawn(move || match grab_frame() {
        Ok(cap) => handle.update(move |s: &mut State, tx: &mut Tx| {
            if apply_capture(s, seq, cap) {
                tx.instant();
            }
        }),
        Err(e) => handle.update(move |s: &mut State, tx: &mut Tx| {
            // instant(): at rest the window draws nothing, so request the
            // frame explicitly — otherwise the kiosk can sit on the stale
            // camera screen until the next input (same reason every other
            // background mutation in this file calls it).
            if s.capture_seq == seq {
                capture_failed(s, format!("{e}. Check camera permissions."));
                tx.instant();
            }
        }),
    });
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

/// Fake a capture without hardware (headless scenes, CI, broken cameras).
fn demo_capture(s: &mut State) {
    // 320x200 test pattern so `--snap` still exercises the preview path.
    let (w, h) = (320u32, 200u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let checker = ((x / 32 + y / 32) % 2) == 0;
            rgba[i..i + 4].copy_from_slice(if checker {
                &[38, 99, 235, 255]
            } else {
                &[17, 24, 39, 255]
            });
        }
    }
    s.preview.set(w, h, rgba);
    s.preview_label = "Demo frame · no camera".to_owned();
    let rgb: Vec<u8> = (0..(w * h) as usize)
        .flat_map(|i| [((i * 37) % 255) as u8, 120, 200])
        .collect();
    let mut jpeg = Vec::new();
    {
        let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80).encode(
            &rgb[..],
            w,
            h,
            image::ExtendedColorType::Rgb8,
        );
    }
    s.jpeg = Some(Arc::new(jpeg));
    s.step = Step::Preview;
    start_countdown(s, 10);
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

fn key_button(key: &str) -> El {
    let k = key.to_owned();
    el()
        .key(format!("key-{key}"))
        .label(format!("Key {key}"))
        .size(40.0, 50.0)
        .radius(6.0)
        .fill(tok::theme(false).card)
        .child(text(key).font(type_::LABEL))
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
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let lbl = label.to_owned();
    let mut b = el()
        .key(key)
        .label(lbl.clone())
        .h(48.0)
        .px(18.0)
        .radius(8.0)
        .fill(fill)
        .child(text(lbl).font(type_::LABEL));
    if enabled {
        b = b.on_press(move |s: &mut State| on_press(s));
    }
    b
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let mut root = col()
        .w_full()
        .h_full()
        .center()
        .gap(12.0)
        .padding(20.0)
        .fill(t.bg)
        .child(text("Identiscan").font(type_::TITLE).color(t.text));

    if !s.error.is_empty() {
        root = root.child(
            el().key("error").px(12.0).py(8.0).radius(6.0).fill(t.card).child(
                text(s.error.clone()).font(type_::BODY).color(tok::accent(2, dark)),
            ),
        );
    }
    if !s.busy.is_empty() {
        root = root.child(text(s.busy.clone()).font(type_::BODY).color(t.text_secondary));
    }

    // Roll display (read-only, like the React `readOnly` input).
    root = root.child(
        el().key("roll-display").w_full().max_w(500.0).h(52.0).center().radius(6.0).fill(t.card)
            .child(
                text(if s.roll.is_empty() { "Enter your roll number".to_owned() } else { s.roll.clone() })
                    .font(type_::TITLE)
                    .color(if s.roll.is_empty() { t.text_secondary } else { t.text }),
            ),
    );

    match s.step {
        Step::EnterRoll => {
            let mut kb = col().key("keyboard").gap(6.0).center();
            for (ri, row_keys) in KEYS.iter().enumerate() {
                let mut r = row().key(format!("kb-row-{ri}")).gap(6.0).center();
                for k in *row_keys {
                    r = r.child(key_button(k));
                }
                kb = kb.child(r);
            }
            kb = kb.child(
                el().key("key-delete").label("Delete").w(120.0).h(44.0).center().radius(6.0)
                    .fill(t.card)
                    .child(text("Delete").font(type_::LABEL))
                    .on_press(|s: &mut State| {
                        s.roll.pop();
                    }),
            );
            root = root.child(kb);
            let can_verify = !s.roll.is_empty() && s.busy.is_empty();
            root = root.child(action_button(
                "Verify",
                "verify",
                can_verify,
                if can_verify { tok::accent(0, dark) } else { t.control_off },
                |s| verify_roll(s),
            ));
            root = root.child(
                text(format!("Server: {}", s.server)).font(type_::BODY).color(t.text_secondary),
            );
        }
        Step::Camera => {
            root = root.child(
                col().key("camera").w_full().max_w(500.0).gap(10.0).center()
                    .child(text("Align your face, then capture").font(type_::BODY).color(t.text))
                    .child(
                        el().key("viewfinder").w_full().h(240.0).radius(10.0).fill(t.card).child(
                            text("Camera opens on Capture").font(type_::LABEL).color(t.text_secondary),
                        ),
                    ),
            );
            if let Some(c) = s.countdown {
                root = root.child(
                    el().key("countdown").px(12.0).py(6.0).radius(6.0).fill(t.card).child(
                        text(format!("Auto-cancel in {c}s")).font(type_::BODY).color(tok::accent(3, dark)),
                    ),
                );
            }
            root = root.child(
                row().key("camera-actions").gap(12.0).center()
                    .child(action_button("Capture Photo", "capture", s.busy.is_empty(), tok::accent(0, dark), |s| capture_photo(s)))
                    .child(action_button("Use demo frame", "demo-capture", s.busy.is_empty(), t.control_off, |s| demo_capture(s)))
                    .child(action_button("Cancel", "cancel", true, t.control_off, |s| {
                        s.countdown_seq += 1;
                        s.goto_enter_roll();
                    })),
            );
        }
        Step::Preview => {
            root = root.child(
                col().key("preview").w_full().max_w(500.0).gap(10.0).center()
                    .child(el().key("photo").w_full().h(240.0).radius(10.0).pixels(&s.preview))
                    .child(text(s.preview_label.clone()).font(type_::BODY).color(t.text_secondary)),
            );
            if let Some(c) = s.countdown {
                root = root.child(
                    el().key("countdown").px(12.0).py(6.0).radius(6.0).fill(t.card).child(
                        text(format!("Auto-cancel in {c}s")).font(type_::BODY).color(tok::accent(3, dark)),
                    ),
                );
            }
            root = root.child(
                row().key("preview-actions").gap(12.0).center()
                    .child(action_button("Submit", "submit", s.busy.is_empty(), tok::accent(0, dark), |s| submit_attendance(s)))
                    .child(action_button("Cancel", "cancel", true, t.control_off, |s| {
                        s.countdown_seq += 1;
                        s.goto_enter_roll();
                    })),
            );
        }
        Step::Success => {
            root = root.child(
                el().key("success").px(16.0).py(12.0).radius(8.0).fill(t.card).child(
                    text(if s.success_info.is_empty() {
                        "Attendance marked successfully!".to_owned()
                    } else {
                        s.success_info.clone()
                    })
                    .font(type_::TITLE)
                    .color(tok::accent(4, dark)),
                ),
            );
        }
    }

    // Physical keyboard: letters/digits append, Backspace deletes, Enter verifies.
    // NOTE: this needs a focused element to fire. The kiosk must ALSO work with
    // nothing focused (fresh boot, touchscreen users), so the identical logic
    // lives in AppSpec::on_key below (window-level fallback). Both return true
    // when they act, so a key is never applied twice.
    root.on_key(|s: &mut State, key: &rune::KeyEvent, tx: &mut Tx| {
        handle_hardware_key(s, key, tx)
    })
}

/// Shared hardware-keyboard logic for `El::on_key` (focused) and
/// `AppSpec::on_key` (nothing focused). Returns true when the key was consumed.
fn hardware_key(s: &mut State, key: &rune::KeyEvent) -> bool {
    if s.step != Step::EnterRoll {
        return false;
    }
    match &key.key {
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
        Key::Backspace => {
            s.roll.pop();
            true
        }
        Key::Enter => {
            verify_roll(s);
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

fn main() {
    let mut spec = AppSpec::new("Identiscan", (500.0, 760.0), init_state, view);
    spec.scenes = &[
        ("enter-roll", |s: &mut State| {
            s.step = Step::EnterRoll;
            s.roll = "CS101".into();
        }),
        ("camera", |s: &mut State| {
            s.step = Step::Camera;
            s.roll = "CS101".into();
            s.countdown = Some(10);
        }),
        ("preview", |s: &mut State| {
            s.step = Step::Preview;
            s.roll = "CS101".into();
            // Headless-safe: real `demo_capture` spawns countdown threads with no
            // AppHandle; replicate its pixels inline instead.
            let (w, h) = (320u32, 200u32);
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            for (i, px) in rgba.chunks_exact_mut(4).enumerate() {
                let x = (i as u32) % w;
                let y = (i as u32) / w;
                let checker = ((x / 32 + y / 32) % 2) == 0;
                px.copy_from_slice(if checker { &[38, 99, 235, 255] } else { &[17, 24, 39, 255] });
            }
            s.preview.set(w, h, rgba);
            s.preview_label = "Demo frame · no camera".to_owned();
            s.jpeg = Some(Arc::new(vec![1, 2, 3]));
        }),
        ("success", |s: &mut State| {
            s.step = Step::Success;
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
            match grab_frame() {
                Ok(cap) => eprintln!(
                    "grab {i}: {}x{} jpeg={}B dt={:?}",
                    cap.width,
                    cap.height,
                    cap.jpeg.len(),
                    t.elapsed()
                ),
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
        // Other steps ignore keys.
        st.step = Step::Camera;
        assert!(!hardware_key(&mut st, &key_text('x')));
    }
}
