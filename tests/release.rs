use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use nsh_camera::{
    Backend, Camera, CameraError, CameraId, CameraInfo, DeviceBackend, ErrorKind, Frame,
    Orientation, PermissionState, Photo, PhotoOptions, PreviewBackend, Recording, RecordingBackend,
    RecordingOptions,
};

#[derive(Default)]
struct Released {
    devices: AtomicU32,
    previews: AtomicU32,
    recordings: AtomicU32,
}

impl Released {
    fn counts(&self) -> (u32, u32, u32) {
        (
            self.devices.load(Ordering::SeqCst),
            self.previews.load(Ordering::SeqCst),
            self.recordings.load(Ordering::SeqCst),
        )
    }
}

struct Counting(Arc<Released>);

impl Backend for Counting {
    fn permission(&self) -> Result<PermissionState, CameraError> {
        Ok(PermissionState::Granted)
    }

    fn request_permission(&self) -> Result<PermissionState, CameraError> {
        Ok(PermissionState::Granted)
    }

    fn devices(&self) -> Result<Vec<CameraInfo>, CameraError> {
        Ok(Vec::new())
    }

    fn open_device(&self, _id: &CameraId) -> Result<Box<dyn DeviceBackend>, CameraError> {
        Ok(Box::new(Counting(Arc::clone(&self.0))))
    }
}

impl DeviceBackend for Counting {
    fn capture_photo(&self, _options: &PhotoOptions) -> Result<Photo, CameraError> {
        Err(CameraError::new(ErrorKind::NotAvailable))
    }

    fn start_preview(&self) -> Result<Box<dyn PreviewBackend>, CameraError> {
        Ok(Box::new(Counting(Arc::clone(&self.0))))
    }

    fn start_recording(
        &self,
        _options: &RecordingOptions,
    ) -> Result<Box<dyn RecordingBackend>, CameraError> {
        Ok(Box::new(Counting(Arc::clone(&self.0))))
    }

    fn close(&self) -> Result<(), CameraError> {
        self.0.devices.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

impl PreviewBackend for Counting {
    fn next_frame(&self) -> Result<Frame, CameraError> {
        Err(CameraError::new(ErrorKind::NotAvailable))
    }

    fn close(&self) -> Result<(), CameraError> {
        self.0.previews.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

impl RecordingBackend for Counting {
    fn orientation(&self) -> Orientation {
        Orientation::PortraitUp
    }

    fn stop(&self) -> Result<Recording, CameraError> {
        Err(CameraError::new(ErrorKind::Interrupted))
    }

    fn cancel(&self) -> Result<(), CameraError> {
        self.0.recordings.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

fn open(released: &Arc<Released>) -> nsh_camera::CameraDevice {
    Camera::with_backend(Arc::new(Counting(Arc::clone(released))))
        .open(&CameraId("any".to_owned()))
        .expect("the device opens")
}

#[test]
fn dropping_without_closing_releases_the_hardware() {
    let released = Arc::new(Released::default());
    let device = open(&released);
    let preview = device.start_preview().expect("the preview starts");
    let session = device
        .start_recording(&RecordingOptions::default())
        .expect("the recording starts");
    drop(preview);
    assert_eq!(released.counts(), (0, 1, 0));
    drop(device);
    assert_eq!(released.counts(), (0, 1, 0));
    drop(session);
    assert_eq!(released.counts(), (1, 1, 1));
}

#[test]
fn closed_and_resolved_handles_are_not_released_twice() {
    let released = Arc::new(Released::default());
    let device = open(&released);
    let preview = device.start_preview().expect("the preview starts");
    let session = device
        .start_recording(&RecordingOptions::default())
        .expect("the recording starts");
    preview.close().expect("the preview closes");
    session.cancel().expect("the recording cancels");
    device.close().expect("the device closes");
    drop((preview, session, device));
    assert_eq!(released.counts(), (1, 1, 1));
}

#[test]
fn a_dropped_session_frees_the_device_for_the_next_recording() {
    let released = Arc::new(Released::default());
    let device = open(&released);
    drop(
        device
            .start_recording(&RecordingOptions::default())
            .expect("the first recording starts"),
    );
    device
        .start_recording(&RecordingOptions::default())
        .expect("the second recording starts");
}
