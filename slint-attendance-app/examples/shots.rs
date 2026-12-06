//! Offscreen screenshots of the Slint kiosk UI (all four steps) for design review.
//!
//! Uses MinimalSoftwareWindow + SoftwareRenderer: no display server needed.
//! Run: `cargo run --offline --example shots`
//! Output: /tmp/opencode/slint-<step>.png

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
    let img = image::open(path).expect("preview jpeg").into_rgba8();
    let (w, h) = (img.width(), img.height());
    let buf = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        img.as_raw(),
        w,
        h,
    );
    slint::Image::from_rgba8(buf)
}

fn main() -> Result<(), slint::PlatformError> {
    let w: u32 = std::env::var("SHOT_W").ok().and_then(|v| v.parse().ok()).unwrap_or(500);
    let h: u32 = std::env::var("SHOT_H").ok().and_then(|v| v.parse().ok()).unwrap_or(760);
    let tag = std::env::var("SHOT_TAG").unwrap_or_default();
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
    ui.set_preview_label(SharedString::from("Review the frame, then submit"));
    ui.set_countdown(9);
    shoot(&msw, &ui, &out("preview"));

    // 4. success step.
    ui.set_step(SharedString::from("success"));
    ui.set_success_text(SharedString::from("Attendance marked successfully!"));
    ui.set_preview_image(slint::Image::default());
    shoot(&msw, &ui, &out("success"));

    Ok(())
}
