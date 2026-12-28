use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{
    backend::{DeviceBackend, PreviewBackend, RecordingBackend},
    error::{CameraError, ErrorKind},
    options::{Frame, Orientation, Photo, PhotoOptions, Recording, RecordingOptions},
};

struct DeviceRules {
    closed: bool,
    recording_active: bool,
}

struct DeviceShared {
    backend: Box<dyn DeviceBackend>,
    rules: Mutex<DeviceRules>,
}

impl DeviceShared {
    fn rules(&self) -> MutexGuard<'_, DeviceRules> {
        self.rules.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for DeviceShared {
    fn drop(&mut self) {
        let closed = self.rules().closed;
        if !closed {
            let _ = self.backend.close();
        }
    }
}

pub struct CameraDevice {
    shared: Arc<DeviceShared>,
}

impl CameraDevice {
    pub(crate) fn new(backend: Box<dyn DeviceBackend>) -> Self {
        Self {
            shared: Arc::new(DeviceShared {
                backend,
                rules: Mutex::new(DeviceRules {
                    closed: false,
                    recording_active: false,
                }),
            }),
        }
    }

    pub fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, CameraError> {
        if options.mime == Some("") {
            return Err(CameraError::new(ErrorKind::InvalidArgument));
        }
        if self.shared.rules().closed {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        self.shared.backend.capture_photo(options)
    }

    pub fn start_preview(&self) -> Result<PreviewStream, CameraError> {
        if self.shared.rules().closed {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        Ok(PreviewStream {
            backend: self.shared.backend.start_preview()?,
            closed: Arc::new(Mutex::new(false)),
        })
    }

    pub fn start_recording(
        &self,
        options: &RecordingOptions,
    ) -> Result<RecordingSession, CameraError> {
        if options.mime == Some("") || options.fps == Some(0) {
            return Err(CameraError::new(ErrorKind::InvalidArgument));
        }
        {
            let mut rules = self.shared.rules();
            if rules.closed {
                return Err(CameraError::new(ErrorKind::AlreadyResolved));
            }
            if rules.recording_active {
                return Err(CameraError::new(ErrorKind::InProgress));
            }
            if options.audio && !cfg!(feature = "microphone") {
                return Err(CameraError::new(ErrorKind::NotAvailable));
            }
            rules.recording_active = true;
        }
        match self.shared.backend.start_recording(options) {
            Ok(recording) => Ok(RecordingSession {
                backend: recording,
                resolved: Arc::new(Mutex::new(false)),
                device: Arc::clone(&self.shared),
            }),
            Err(error) => {
                self.shared.rules().recording_active = false;
                Err(error)
            }
        }
    }

    pub fn close(&self) -> Result<(), CameraError> {
        {
            let mut rules = self.shared.rules();
            if rules.closed {
                return Err(CameraError::new(ErrorKind::AlreadyResolved));
            }
            rules.closed = true;
        }
        self.shared.backend.close()
    }
}

pub struct PreviewStream {
    backend: Box<dyn PreviewBackend>,
    closed: Arc<Mutex<bool>>,
}

impl PreviewStream {
    pub fn next_frame(&self) -> Result<Frame, CameraError> {
        if *self.closed.lock().unwrap_or_else(PoisonError::into_inner) {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        self.backend.next_frame()
    }

    pub fn close(&self) -> Result<(), CameraError> {
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        if *closed {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        *closed = true;
        drop(closed);
        self.backend.close()
    }
}

impl Drop for PreviewStream {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub struct RecordingSession {
    backend: Box<dyn RecordingBackend>,
    resolved: Arc<Mutex<bool>>,
    device: Arc<DeviceShared>,
}

impl RecordingSession {
    pub fn orientation(&self) -> Orientation {
        self.backend.orientation()
    }

    pub fn stop(&self) -> Result<Recording, CameraError> {
        self.resolve_once()?;
        self.backend.stop()
    }

    pub fn cancel(&self) -> Result<(), CameraError> {
        self.resolve_once()?;
        self.backend.cancel()
    }

    fn resolve_once(&self) -> Result<(), CameraError> {
        {
            let mut resolved = self.resolved.lock().unwrap_or_else(PoisonError::into_inner);
            if *resolved {
                return Err(CameraError::new(ErrorKind::AlreadyResolved));
            }
            *resolved = true;
        }
        self.device.rules().recording_active = false;
        Ok(())
    }
}

impl Drop for RecordingSession {
    fn drop(&mut self) {
        let _ = self.cancel();
    }
}
