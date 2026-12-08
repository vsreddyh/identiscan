//! Offscreen screenshots of the Slint kiosk UI for design review.
//!
//! Uses MinimalSoftwareWindow + SoftwareRenderer: no display server needed.
//! Run from the crate dir:
//! `(cd slint-attendance-app && cargo run --offline --example shots)`
//! (--offline needs the locked deps already fetched; drop it on a
//! networked machine).
//! Output (8 PNGs): /tmp/opencode/slint-enter-roll.png,
//! slint-enter-roll-nokeypad.png, slint-camera.png, slint-preview.png,
//! slint-success.png, slint-failed-face.png, slint-failed.png,
//! slint-failed-countdown.png. SHOT_W/SHOT_H resize, SHOT_TAG adds an infix
//! (e.g. SHOT_TAG=-dark). /tmp/opencode/user-blurred.jpg is used as the
//! stand-in photo when present, otherwise an inline test pattern.

use identiscan_slint::AppWindow;
use slint::platform::{Platform, PlatformError, WindowAdapter};
use slint::{ComponentHandle, PhysicalSize, Rgb8Pixel, SharedPixelBuffer, SharedString};
use std::rc::Rc;

struct ShotPlatform {
    window: Rc<i_slint_renderer_software::MinimalSoftwareWindow>,
}

impl Platform for ShotPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

fn shoot(
    msw: &Rc<i_slint_renderer_software::MinimalSoftwareWindow>,
    ui: &AppWindow,
    path: &str,
) {
    eprintln!(
        "DBG msw.size={:?} win.size={:?} scale={}",
        msw.size(),
        ui.window().size(),
        ui.window().scale_factor()
    );
    ui.window().request_redraw();
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent).expect("shot output dir");
    }
    msw.draw_if_needed(|renderer| {
        let size = msw.size();
        let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(size.width, size.height);
        let stride = buffer.width() as usize;
        renderer.render(buffer.make_mut_slice(), stride);
        image::save_buffer(
            path,
            buffer.as_bytes(),
            size.width,
            size.height,
            image::ColorType::Rgb8,
        )
        .expect("png save");
    });
    println!("wrote {path}");
}

fn load_preview_jpeg(path: &str) -> slint::Image {
    // Optional stand-in photo for the camera/preview screens: use it when
    // present, otherwise fall back to an inline checkerboard so the example
    // never panics on a fresh checkout (never commit real faces).
    let rgba = match image::open(path) {
        Ok(img) => {
            let img = img.into_rgba8();
            (img.width(), img.height(), img.into_raw())
        }
        Err(_) => {
            let (w, h) = (320u32, 200u32);
            let mut raw = vec![0u8; (w * h * 4) as usize];
            for (i, px) in raw.chunks_exact_mut(4).enumerate() {
                let x = (i as u32) % w;
                let y = (i as u32) / w;
                let on = ((x / 32 + y / 32) % 2) == 0;
                px.copy_from_slice(if on { &[38, 99, 235, 255] } else { &[17, 24, 39, 255] });
            }
            (w, h, raw)
        }
    };
    let buf = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rgba.2, rgba.0, rgba.1);
    slint::Image::from_rgba8(buf)
}

fn main() -> Result<(), slint::PlatformError> {
    let w: u32 = std::env::var("SHOT_W").ok().and_then(|v| v.parse().ok()).unwrap_or(500);
    let h: u32 = std::env::var("SHOT_H").ok().and_then(|v| v.parse().ok()).unwrap_or(760);
    let tag = std::env::var("SHOT_TAG").unwrap_or_default();
    // Verbatim infix before `.png`, with a `-` separator added when the tag
    // doesn't already start with one: SHOT_TAG=-dark ->
    // slint-enter-roll-dark.png; empty tag keeps slint-enter-roll.png.
    let tag = if tag.is_empty() || tag.starts_with('-') || tag.starts_with('_') {
        tag
    } else {
        format!("-{tag}")
    };
    let msw = i_slint_renderer_software::MinimalSoftwareWindow::new(
        i_slint_renderer_software::RepaintBufferType::NewBuffer,
    );
    msw.set_size(PhysicalSize::new(w, h));
    slint::platform::set_platform(Box::new(ShotPlatform { window: msw.clone() }))
        .map_err(|e| e.to_string())?;

    let ui = AppWindow::new()?;
    let out = |n: &str| format!("/tmp/opencode/slint-{n}{tag}.png");

    // 1. enter-roll with a typed roll number.
    ui.set_roll(SharedString::from("24CS001"));
    ui.set_step(SharedString::from("enter-roll"));
    ui.set_error_text(SharedString::from(""));
    ui.set_busy_text(SharedString::from(""));
    ui.set_show_keypad(true);
    shoot(&msw, &ui, &out("enter-roll"));

    // 1b. enter-roll with the on-screen keypad hidden (external keyboard).
    ui.set_show_keypad(false);
    shoot(&msw, &ui, &out("enter-roll-nokeypad"));
    ui.set_show_keypad(true);

    // 2. camera step with countdown + live feed running.
    ui.set_roll(SharedString::from("24CS001"));
    ui.set_step(SharedString::from("camera"));
    ui.set_countdown(7);
    ui.set_live_image(load_preview_jpeg("/tmp/opencode/user-blurred.jpg"));
    ui.set_live_active(true);
    shoot(&msw, &ui, &out("camera"));

    // 3. preview step with a real frame.
    ui.set_step(SharedString::from("preview"));
    ui.set_preview_image(load_preview_jpeg("/tmp/opencode/user-blurred.jpg"));
    ui.set_preview_label(SharedString::from("")); // title carries the instruction; real captures show dimensions
    ui.set_countdown(9);
    shoot(&msw, &ui, &out("preview"));

    // 4. success step.
    ui.set_step(SharedString::from("success"));
    ui.set_success_text(SharedString::from("Attendance marked successfully!"));
    ui.set_preview_image(slint::Image::default());
    shoot(&msw, &ui, &out("success"));

    // 5. face not recognised (inline error on the preview step).
    ui.set_step(SharedString::from("preview"));
    ui.set_preview_image(load_preview_jpeg("/tmp/opencode/user-blurred.jpg"));
    ui.set_preview_label(SharedString::from("")); // title carries the instruction; real captures show dimensions
ui.set_countdown(30); // failed submit arms 30 s background; title shows the failure, slot stays empty down to 10 s
    ui.set_error_text(SharedString::from("Face not recognised — try again"));
    shoot(&msw, &ui, &out("failed-face"));
    ui.set_error_text(SharedString::from(""));

    // 6. roll not recognised (error banner on enter-roll).
    ui.set_step(SharedString::from("enter-roll"));
    ui.set_show_keypad(true);
    ui.set_error_text(SharedString::from("Verification failed — roll number not recognised"));
    shoot(&msw, &ui, &out("failed"));

    // 7. match failed, foregrounded phase (6.2): same failed screen, the
    // note is gone and the countdown owns the slot — Retake / Cancel stay.
    ui.set_step(SharedString::from("preview"));
    ui.set_preview_image(load_preview_jpeg("/tmp/opencode/user-blurred.jpg"));
    ui.set_preview_label(SharedString::from(""));
    ui.set_countdown(7);
    ui.set_error_text(SharedString::from("Face not recognised — try again"));
    shoot(&msw, &ui, &out("failed-countdown"));

    Ok(())
}
