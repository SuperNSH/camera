use std::sync::Arc;

use crate::{
    backend::Backend,
    device::CameraDevice,
    error::{CameraError, ErrorKind},
    options::{CameraId, CameraInfo, PermissionState},
    platform::UnsupportedBackend,
};

pub struct Camera {
    backend: Arc<dyn Backend>,
}

impl Camera {
    pub fn new() -> Self {
        Self::with_backend(Arc::new(UnsupportedBackend))
    }

    pub fn with_backend(backend: Arc<dyn Backend>) -> Self {
        Self { backend }
    }

    pub fn permission(&self) -> Result<PermissionState, CameraError> {
        self.backend.permission()
    }

    pub fn request_permission(&self) -> Result<PermissionState, CameraError> {
        self.backend.request_permission()
    }

    pub fn devices(&self) -> Result<Vec<CameraInfo>, CameraError> {
        self.backend.devices()
    }

    pub fn open(&self, id: &CameraId) -> Result<CameraDevice, CameraError> {
        if id.0.is_empty() {
            return Err(CameraError::new(ErrorKind::InvalidArgument));
        }
        Ok(CameraDevice::new(self.backend.open_device(id)?))
    }
}

impl Default for Camera {
    fn default() -> Self {
        Self::new()
    }
}
