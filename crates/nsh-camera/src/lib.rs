mod backend;
mod camera;
mod device;
mod error;
mod fake;
mod native;
mod options;
mod platform;

use nsh_core::prelude::*;

pub use backend::{Backend, DeviceBackend, PreviewBackend, RecordingBackend};
pub use camera::Camera;
pub use device::{CameraDevice, PreviewStream, RecordingSession};
pub use error::{CameraError, ErrorKind};
pub use fake::FakeBackend;
pub use native::NativeCamera;
pub use options::{
    CameraId, CameraInfo, CameraPosition, Frame, Orientation, PermissionState, Photo, PhotoOptions,
    Recording, RecordingOptions, Resolution,
};
pub use platform::{
    AndroidBackend, AppleBackend, LinuxBackend, UnsupportedBackend, WindowsBackend,
};

#[native_module("nsh-camera/native")]
fn native(registry: &mut Registry) {
    registry.class::<NativeCamera>();
}
