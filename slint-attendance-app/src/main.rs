//! Identiscan attendance kiosk binary (thin entry point; all app code lives
//! in the `identiscan_slint` library so integration tests can drive it).
//!
//! Run: `IDENTISCAN_SERVER=http://localhost:5003 cargo run --release`

fn main() -> Result<(), slint::PlatformError> {
    use slint::ComponentHandle;
    let (ui, _state) = identiscan_slint::build_app()?;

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
            std::time::Duration::from_millis(500),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_refocus();
                }
            },
        );
        focus_timer
    };

    ui.run()
}
