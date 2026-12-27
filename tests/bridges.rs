use std::sync::Arc;

use nsh_camera::{
    AndroidBackend, AppleBackend, Camera, CameraId, LinuxBackend, UnsupportedBackend,
    WindowsBackend,
};

fn assert_unwired_reports_not_available(camera: &Camera) {
    let error = camera
        .permission()
        .expect_err("permission through an unwired link");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");

    let error = camera
        .request_permission()
        .expect_err("permission request through an unwired link");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");

    let error = camera
        .devices()
        .expect_err("device list through an unwired link");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");

    let error = camera
        .open(&CameraId("any".to_string()))
        .err()
        .expect("open through an unwired link");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
}

#[test]
fn apple_bridge_reports_not_available() {
    let camera = Camera::with_backend(Arc::new(AppleBackend::new()));
    assert_unwired_reports_not_available(&camera);
}

#[test]
fn android_bridge_reports_not_available() {
    let camera = Camera::with_backend(Arc::new(AndroidBackend::new()));
    assert_unwired_reports_not_available(&camera);
}

#[cfg(not(windows))]
#[test]
fn windows_bridge_reports_not_available() {
    let camera = Camera::with_backend(Arc::new(WindowsBackend::new()));
    assert_unwired_reports_not_available(&camera);
}

#[cfg(windows)]
#[test]
fn windows_bridge_answers_every_call_on_a_machine_without_that_camera() {
    let camera = Camera::with_backend(Arc::new(WindowsBackend::new()));

    camera
        .permission()
        .expect("the privacy setting can be read");
    let devices = camera.devices().expect("cameras can be listed");
    assert!(devices.iter().all(|info| !info.id.0.is_empty()));

    let error = camera
        .open(&CameraId("no such camera".to_string()))
        .err()
        .expect("open an unknown id");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
}

#[test]
fn linux_bridge_reports_not_available() {
    let camera = Camera::with_backend(Arc::new(LinuxBackend::new()));
    assert_unwired_reports_not_available(&camera);
}

#[test]
fn unsupported_backend_reports_not_available() {
    let camera = Camera::with_backend(Arc::new(UnsupportedBackend));

    let error = camera
        .permission()
        .expect_err("permission through the default backend");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");

    let error = camera
        .request_permission()
        .expect_err("permission request through the default backend");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");

    let error = camera
        .devices()
        .expect_err("device list through the default backend");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");

    let error = camera
        .open(&CameraId("x".into()))
        .err()
        .expect("open through the default backend");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
}
