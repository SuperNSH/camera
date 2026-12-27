use nsh_core::prelude::*;

#[cfg(target_os = "android")]
mod check;

#[native_module("camera-check/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    #[cfg(target_os = "android")]
    check::start();
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .child(text("nsh-camera check: read adb logcat -s nsh"))
}
