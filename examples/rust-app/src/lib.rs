use std::sync::Arc;

use nsh_base::theme;
use nsh_camera::{Camera, CameraId, CameraInfo, CameraPosition, FakeBackend, PhotoOptions};
use nsh_core::element::desktop::window;
use nsh_core::prelude::*;

#[native_module("rust-app/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    window().id("main").content(|| screen(scripted_camera()))
}

pub fn scripted_camera() -> Camera {
    let backend = Arc::new(FakeBackend::new());
    backend.with_devices(vec![CameraInfo {
        id: CameraId("studio".to_string()),
        name: "Studio camera".to_string(),
        position: CameraPosition::Back,
    }]);
    backend.grant_permission();
    Camera::with_backend(backend)
}

pub fn screen(camera: Camera) -> impl IntoElement {
    let camera = Arc::new(camera);
    let status = signal("Ready".to_owned());
    let photo = signal("No photo yet".to_owned());

    let permission = {
        let camera = Arc::clone(&camera);
        move || match camera.request_permission() {
            Ok(state) => status.set(format!("permission {state:?}").to_lowercase()),
            Err(error) => status.set(error.code().to_owned()),
        }
    };

    let capture = {
        let camera = Arc::clone(&camera);
        move || match camera.open(&CameraId("studio".to_string())) {
            Ok(device) => match device.capture_photo(&PhotoOptions::default()) {
                Ok(captured) => {
                    photo.set(format!(
                        "{}x{} {}",
                        captured.resolution.width, captured.resolution.height, captured.mime
                    ));
                    status.set("Photo captured".to_owned());
                }
                Err(error) => status.set(error.code().to_owned()),
            },
            Err(error) => status.set(error.code().to_owned()),
        }
    };

    view()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_6()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(text("nsh-camera"))
        .child(text(move || status.get()))
        .child(text(move || photo.get()))
        .child(
            view()
                .test_id("permission")
                .role(AccessibilityRole::Button)
                .label("Permission")
                .on_press(permission)
                .child(text("Permission")),
        )
        .child(
            view()
                .test_id("capture")
                .role(AccessibilityRole::Button)
                .label("Capture")
                .on_press(capture)
                .child(text("Capture")),
        )
}
