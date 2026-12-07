use crate::{
    error::CameraError,
    options::{
        CameraId, CameraInfo, Frame, Orientation, PermissionState, Photo, PhotoOptions, Recording,
        RecordingOptions,
    },
};

pub trait Backend: Send + Sync {
    fn permission(&self) -> Result<PermissionState, CameraError>;

    fn request_permission(&self) -> Result<PermissionState, CameraError>;

    fn devices(&self) -> Result<Vec<CameraInfo>, CameraError>;

    fn open_device(&self, id: &CameraId) -> Result<Box<dyn DeviceBackend>, CameraError>;
}

pub trait DeviceBackend: Send + Sync {
    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, CameraError>;

    fn start_preview(&self) -> Result<Box<dyn PreviewBackend>, CameraError>;

    fn start_recording(
        &self,
        options: &RecordingOptions,
    ) -> Result<Box<dyn RecordingBackend>, CameraError>;

    fn close(&self) -> Result<(), CameraError>;
}

pub trait PreviewBackend: Send + Sync {
    fn next_frame(&self) -> Result<Frame, CameraError>;

    fn close(&self) -> Result<(), CameraError>;
}

pub trait RecordingBackend: Send + Sync {
    fn orientation(&self) -> Orientation;

    fn stop(&self) -> Result<Recording, CameraError>;

    fn cancel(&self) -> Result<(), CameraError>;
}
