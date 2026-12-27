use std::sync::Arc;

use nsh_camera::{
    Camera, CameraError, CameraId, CameraInfo, CameraPosition, FakeBackend, PhotoOptions,
};

pub fn capture_scripted_photo() -> Result<(u32, u32), CameraError> {
    let backend = Arc::new(FakeBackend::new());
    backend.with_devices(vec![CameraInfo {
        id: CameraId("studio".to_owned()),
        name: "Studio camera".to_owned(),
        position: CameraPosition::Back,
    }]);
    let camera = Camera::with_backend(backend);
    camera.request_permission()?;
    let device = camera.open(&CameraId("studio".to_owned()))?;
    let photo = device.capture_photo(&PhotoOptions::default())?;
    device.close()?;
    Ok((photo.resolution.width, photo.resolution.height))
}
