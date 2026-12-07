use std::time::SystemTime;

use nsh_core::prelude::*;
use nsh_engine::{Clock, EngineConfig, Root};
use nsh_testing::Headless;

#[component]
pub fn TestApp() -> impl IntoElement {
    rust_app::screen(rust_app::scripted_camera())
}

#[test]
fn permission_and_capture_render_with_the_scripted_camera() -> Result<(), String> {
    let config = EngineConfig {
        clock: Clock::manual(SystemTime::UNIX_EPOCH),
        ..EngineConfig::new(Root::of::<TestApp>())
    };
    let mut app = Headless::start(config).map_err(|e| format!("the engine did not start: {e}"))?;
    app.wait_for("Ready")?;

    app.press("id:permission").map_err(|e| e.to_string())?;
    app.wait_for("permission granted")?;

    app.press("id:capture").map_err(|e| e.to_string())?;
    app.wait_for("1920x1080 image/jpeg")?;
    app.wait_for("Photo captured")?;
    Ok(())
}
