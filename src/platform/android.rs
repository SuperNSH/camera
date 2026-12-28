use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(test)]
use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(any(target_os = "android", test))]
mod convert;
#[cfg(target_os = "android")]
mod host;
#[cfg(any(target_os = "android", test))]
mod wait;
#[cfg(any(target_os = "android", test))]
mod wire;

#[cfg(target_os = "android")]
pub use host::HostLink;

use crate::backend::{Backend, DeviceBackend, PreviewBackend, RecordingBackend};
use crate::error::{CameraError, ErrorKind};
use crate::options::{
    CameraId, CameraInfo, Frame, Orientation, PermissionState, Photo, PhotoOptions, Recording,
    RecordingOptions, Resolution,
};

pub trait CameraLink: Send + Sync {
    fn permission_probe(&self) -> LinkPermission;
    fn request_permission(&self) -> LinkPermission;
    fn mic_permission_probe(&self) -> LinkPermission;
    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure>;
    fn open_device(&self, id: &CameraId) -> Result<(), LinkFailure>;
    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, LinkFailure>;
    fn start_preview(&self) -> Result<(), LinkFailure>;
    fn next_frame(&self) -> Result<Frame, LinkFailure>;
    fn stop_preview(&self) -> Result<(), LinkFailure>;
    fn start_recording(&self, options: &RecordingOptions) -> Result<(), LinkFailure>;
    fn recording_orientation(&self) -> Orientation;
    fn stop_recording(&self) -> Result<Recording, LinkFailure>;
    fn cancel_recording(&self) -> Result<(), LinkFailure>;
    fn close_device(&self) -> Result<(), LinkFailure>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkPermission {
    Granted,
    NotDetermined,
    DeclinedOnce,
    DeclinedPermanently,
    Restricted,
    Failed,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkFailure {
    Busy,
    Missing,
    AudioPermission,
    Format,
    Orientation,
    Interrupted,
    Permission,
    Failed,
    Unavailable,
}

pub struct NullLink;

impl CameraLink for NullLink {
    fn permission_probe(&self) -> LinkPermission {
        LinkPermission::Unavailable
    }

    fn request_permission(&self) -> LinkPermission {
        LinkPermission::Unavailable
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        LinkPermission::Unavailable
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn open_device(&self, _id: &CameraId) -> Result<(), LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn capture_photo(&self, _options: &PhotoOptions) -> Result<Photo, LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn start_preview(&self) -> Result<(), LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn next_frame(&self) -> Result<Frame, LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn stop_preview(&self) -> Result<(), LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn start_recording(&self, _options: &RecordingOptions) -> Result<(), LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn recording_orientation(&self) -> Orientation {
        Orientation::PortraitUp
    }

    fn stop_recording(&self) -> Result<Recording, LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn cancel_recording(&self) -> Result<(), LinkFailure> {
        Err(LinkFailure::Unavailable)
    }

    fn close_device(&self) -> Result<(), LinkFailure> {
        Err(LinkFailure::Unavailable)
    }
}

#[cfg(test)]
pub struct ScriptedLink {
    state: Arc<Mutex<ScriptedState>>,
}

#[cfg(test)]
#[derive(Default)]
struct ScriptedState {
    permission_probe: Option<LinkPermission>,
    request_permission: Option<LinkPermission>,
    mic_permission: Option<LinkPermission>,
    device_list: Option<Result<Vec<CameraInfo>, LinkFailure>>,
    open_device: Option<Result<(), LinkFailure>>,
    capture_photo: Option<Result<Photo, LinkFailure>>,
    start_preview: Option<Result<(), LinkFailure>>,
    next_frame: Option<Result<Frame, LinkFailure>>,
    start_recording: Option<Result<(), LinkFailure>>,
    recording_orientation: Option<Orientation>,
    stop_recording: Option<Result<Recording, LinkFailure>>,
    cancel_recording: Option<Result<(), LinkFailure>>,
    close_device: Option<Result<(), LinkFailure>>,
    released: Vec<&'static str>,
}

#[cfg(test)]
impl ScriptedLink {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ScriptedState::default())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ScriptedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_permission_probe(&self, permission: LinkPermission) {
        self.lock().permission_probe = Some(permission);
    }

    pub fn set_request_permission(&self, permission: LinkPermission) {
        self.lock().request_permission = Some(permission);
    }

    #[cfg(feature = "microphone")]
    pub fn set_mic_permission(&self, permission: LinkPermission) {
        self.lock().mic_permission = Some(permission);
    }

    pub fn set_device_list(&self, devices: Vec<CameraInfo>) {
        self.lock().device_list = Some(Ok(devices));
    }

    pub fn fail_device_list(&self, failure: LinkFailure) {
        self.lock().device_list = Some(Err(failure));
    }

    pub fn set_open_device(&self) {
        self.lock().open_device = Some(Ok(()));
    }

    pub fn fail_open_device(&self, failure: LinkFailure) {
        self.lock().open_device = Some(Err(failure));
    }

    pub fn set_capture_photo(&self, photo: Photo) {
        self.lock().capture_photo = Some(Ok(photo));
    }

    pub fn fail_capture_photo(&self, failure: LinkFailure) {
        self.lock().capture_photo = Some(Err(failure));
    }

    pub fn fail_start_preview(&self, failure: LinkFailure) {
        self.lock().start_preview = Some(Err(failure));
    }

    pub fn set_next_frame(&self, frame: Frame) {
        self.lock().next_frame = Some(Ok(frame));
    }

    pub fn fail_next_frame(&self, failure: LinkFailure) {
        self.lock().next_frame = Some(Err(failure));
    }

    pub fn fail_start_recording(&self, failure: LinkFailure) {
        self.lock().start_recording = Some(Err(failure));
    }

    pub fn set_recording_orientation(&self, orientation: Orientation) {
        self.lock().recording_orientation = Some(orientation);
    }

    pub fn set_stop_recording(&self, recording: Recording) {
        self.lock().stop_recording = Some(Ok(recording));
    }

    pub fn fail_stop_recording(&self, failure: LinkFailure) {
        self.lock().stop_recording = Some(Err(failure));
    }

    pub fn set_cancel_recording(&self) {
        self.lock().cancel_recording = Some(Ok(()));
    }

    pub fn set_start_preview(&self) {
        self.lock().start_preview = Some(Ok(()));
    }

    pub fn set_start_recording(&self) {
        self.lock().start_recording = Some(Ok(()));
    }

    pub fn released(&self) -> Vec<&'static str> {
        self.lock().released.clone()
    }
}

#[cfg(test)]
impl Default for ScriptedLink {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl CameraLink for ScriptedLink {
    fn permission_probe(&self) -> LinkPermission {
        self.lock()
            .permission_probe
            .unwrap_or(LinkPermission::Unavailable)
    }

    fn request_permission(&self) -> LinkPermission {
        self.lock()
            .request_permission
            .unwrap_or(LinkPermission::Unavailable)
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        self.lock()
            .mic_permission
            .unwrap_or(LinkPermission::Unavailable)
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        self.lock()
            .device_list
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn open_device(&self, _id: &CameraId) -> Result<(), LinkFailure> {
        self.lock()
            .open_device
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn capture_photo(&self, _options: &PhotoOptions) -> Result<Photo, LinkFailure> {
        self.lock()
            .capture_photo
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn start_preview(&self) -> Result<(), LinkFailure> {
        self.lock()
            .start_preview
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn next_frame(&self) -> Result<Frame, LinkFailure> {
        self.lock()
            .next_frame
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn stop_preview(&self) -> Result<(), LinkFailure> {
        self.lock().released.push("preview");
        Ok(())
    }

    fn start_recording(&self, _options: &RecordingOptions) -> Result<(), LinkFailure> {
        self.lock()
            .start_recording
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn recording_orientation(&self) -> Orientation {
        self.lock()
            .recording_orientation
            .unwrap_or(Orientation::PortraitUp)
    }

    fn stop_recording(&self) -> Result<Recording, LinkFailure> {
        self.lock()
            .stop_recording
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn cancel_recording(&self) -> Result<(), LinkFailure> {
        self.lock().released.push("recording");
        self.lock()
            .cancel_recording
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn close_device(&self) -> Result<(), LinkFailure> {
        self.lock().released.push("device");
        self.lock()
            .close_device
            .unwrap_or(Err(LinkFailure::Unavailable))
    }
}

pub struct AndroidBackend<L: CameraLink> {
    link: Arc<L>,
}

impl AndroidBackend<NullLink> {
    pub fn new() -> Self {
        Self {
            link: Arc::new(NullLink),
        }
    }
}

impl Default for AndroidBackend<NullLink> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "android")]
impl AndroidBackend<HostLink> {
    pub fn system() -> Self {
        Self::with_link(Arc::new(HostLink::new()))
    }
}

impl<L: CameraLink> AndroidBackend<L> {
    pub fn with_link(link: Arc<L>) -> Self {
        Self { link }
    }
}

fn error_of(failure: LinkFailure) -> CameraError {
    CameraError::new(match failure {
        LinkFailure::Busy => ErrorKind::DeviceBusy,
        LinkFailure::Missing | LinkFailure::Unavailable => ErrorKind::NotAvailable,
        LinkFailure::AudioPermission => ErrorKind::MicPermissionDenied,
        LinkFailure::Format => ErrorKind::FormatUnsupported,
        LinkFailure::Orientation => ErrorKind::OrientationUnsupported,
        LinkFailure::Interrupted => ErrorKind::Interrupted,
        LinkFailure::Permission => ErrorKind::PermissionDenied,
        LinkFailure::Failed => ErrorKind::Backend,
    })
}

fn deliverable(resolution: Option<&Resolution>) -> Result<(), CameraError> {
    let fits = |side: u32| i32::try_from(side).is_ok_and(|side| side > 0);
    match resolution {
        Some(size) if !(fits(size.width) && fits(size.height)) => {
            Err(CameraError::new(ErrorKind::FormatUnsupported))
        }
        _ => Ok(()),
    }
}

fn known_mime(mime: Option<&str>, known: &[&str]) -> Result<(), CameraError> {
    match mime {
        Some("") => Err(CameraError::new(ErrorKind::InvalidArgument)),
        Some(mime) if !known.contains(&mime) => Err(CameraError::new(ErrorKind::FormatUnsupported)),
        _ => Ok(()),
    }
}

impl<L: CameraLink + 'static> Backend for AndroidBackend<L> {
    fn permission(&self) -> Result<PermissionState, CameraError> {
        match self.link.permission_probe() {
            LinkPermission::Granted => Ok(PermissionState::Granted),
            LinkPermission::NotDetermined => Ok(PermissionState::NotDetermined),
            LinkPermission::DeclinedOnce
            | LinkPermission::DeclinedPermanently
            | LinkPermission::Restricted => Ok(PermissionState::Denied),
            LinkPermission::Failed => Err(CameraError::new(ErrorKind::Backend)),
            LinkPermission::Unavailable => Err(CameraError::new(ErrorKind::NotAvailable)),
        }
    }

    fn request_permission(&self) -> Result<PermissionState, CameraError> {
        match self.link.request_permission() {
            LinkPermission::Granted => Ok(PermissionState::Granted),
            LinkPermission::NotDetermined => Ok(PermissionState::NotDetermined),
            LinkPermission::DeclinedOnce => Err(CameraError::new(ErrorKind::PermissionDenied)),
            LinkPermission::DeclinedPermanently => {
                Err(CameraError::new(ErrorKind::PermissionPermanentlyDenied))
            }
            LinkPermission::Restricted => Err(CameraError::new(ErrorKind::PermissionRestricted)),
            LinkPermission::Failed => Err(CameraError::new(ErrorKind::Backend)),
            LinkPermission::Unavailable => Err(CameraError::new(ErrorKind::NotAvailable)),
        }
    }

    fn devices(&self) -> Result<Vec<CameraInfo>, CameraError> {
        self.link.device_list().map_err(error_of)
    }

    fn open_device(&self, id: &CameraId) -> Result<Box<dyn DeviceBackend>, CameraError> {
        self.link.open_device(id).map_err(error_of)?;
        Ok(Box::new(AndroidDevice::new(Arc::clone(&self.link))))
    }
}

pub struct AndroidDevice<L: CameraLink> {
    link: Arc<L>,
    closed: Arc<AtomicBool>,
}

impl<L: CameraLink> AndroidDevice<L> {
    fn new(link: Arc<L>) -> Self {
        Self {
            link,
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    fn open(&self) -> Result<(), CameraError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        Ok(())
    }
}

impl<L: CameraLink + 'static> DeviceBackend for AndroidDevice<L> {
    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, CameraError> {
        self.open()?;
        known_mime(options.mime, &["image/jpeg", "image/heif"])?;
        deliverable(options.resolution.as_ref())?;
        self.link.capture_photo(options).map_err(error_of)
    }

    fn start_preview(&self) -> Result<Box<dyn PreviewBackend>, CameraError> {
        self.open()?;
        self.link.start_preview().map_err(error_of)?;
        Ok(Box::new(AndroidPreview {
            link: Arc::clone(&self.link),
            device_closed: Arc::clone(&self.closed),
        }))
    }

    fn start_recording(
        &self,
        options: &RecordingOptions,
    ) -> Result<Box<dyn RecordingBackend>, CameraError> {
        self.open()?;
        known_mime(options.mime, &["video/mp4"])?;
        deliverable(options.resolution.as_ref())?;
        if options.fps == Some(0) {
            return Err(CameraError::new(ErrorKind::InvalidArgument));
        }
        if options.audio {
            match self.link.mic_permission_probe() {
                LinkPermission::Granted => Ok(()),
                LinkPermission::NotDetermined
                | LinkPermission::DeclinedOnce
                | LinkPermission::DeclinedPermanently
                | LinkPermission::Restricted => {
                    Err(CameraError::new(ErrorKind::MicPermissionDenied))
                }
                LinkPermission::Failed => Err(CameraError::new(ErrorKind::Backend)),
                LinkPermission::Unavailable => Err(CameraError::new(ErrorKind::NotAvailable)),
            }?;
        }
        self.link.start_recording(options).map_err(error_of)?;
        Ok(Box::new(AndroidRecording {
            link: Arc::clone(&self.link),
            device_closed: Arc::clone(&self.closed),
        }))
    }

    fn close(&self) -> Result<(), CameraError> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        self.link.close_device().map_err(error_of)
    }
}

pub struct AndroidPreview<L: CameraLink> {
    link: Arc<L>,
    device_closed: Arc<AtomicBool>,
}

impl<L: CameraLink> PreviewBackend for AndroidPreview<L> {
    fn next_frame(&self) -> Result<Frame, CameraError> {
        if self.device_closed.load(Ordering::SeqCst) {
            return Err(CameraError::new(ErrorKind::AlreadyResolved));
        }
        self.link.next_frame().map_err(error_of)
    }

    fn close(&self) -> Result<(), CameraError> {
        if self.device_closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.link.stop_preview().map_err(error_of)
    }
}

pub struct AndroidRecording<L: CameraLink> {
    link: Arc<L>,
    device_closed: Arc<AtomicBool>,
}

impl<L: CameraLink> RecordingBackend for AndroidRecording<L> {
    fn orientation(&self) -> Orientation {
        self.link.recording_orientation()
    }

    fn stop(&self) -> Result<Recording, CameraError> {
        if self.device_closed.load(Ordering::SeqCst) {
            return Err(CameraError::new(ErrorKind::Interrupted));
        }
        self.link.stop_recording().map_err(error_of)
    }

    fn cancel(&self) -> Result<(), CameraError> {
        if self.device_closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.link.cancel_recording().map_err(error_of)
    }
}

#[cfg(target_os = "android")]
pub(crate) fn default_backend() -> Arc<dyn Backend> {
    Arc::new(AndroidBackend::system())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera;
    use crate::options::CameraPosition;

    fn err_kind<T>(result: Result<T, CameraError>) -> Option<ErrorKind> {
        result.err().map(|err| err.kind())
    }

    fn scripted_camera() -> (Arc<ScriptedLink>, Camera) {
        let link = Arc::new(ScriptedLink::new());
        let backend = AndroidBackend::with_link(Arc::clone(&link));
        (Arc::clone(&link), Camera::with_backend(Arc::new(backend)))
    }

    #[test]
    fn null_link_resolves_not_available_everywhere() {
        let camera = Camera::with_backend(Arc::new(AndroidBackend::new()));
        assert_eq!(err_kind(camera.permission()), Some(ErrorKind::NotAvailable));
        assert_eq!(
            err_kind(camera.request_permission()),
            Some(ErrorKind::NotAvailable)
        );
        assert_eq!(err_kind(camera.devices()), Some(ErrorKind::NotAvailable));
        assert_eq!(
            err_kind(camera.open(&CameraId("0".into()))),
            Some(ErrorKind::NotAvailable)
        );
    }

    #[test]
    fn granted_probes_report_granted() {
        let (link, camera) = scripted_camera();
        link.set_permission_probe(LinkPermission::Granted);
        link.set_request_permission(LinkPermission::Granted);
        assert_eq!(camera.permission().ok(), Some(PermissionState::Granted));
        assert_eq!(
            camera.request_permission().ok(),
            Some(PermissionState::Granted)
        );
    }

    #[test]
    fn declined_once_reports_denied_and_permission_denied() {
        let (link, camera) = scripted_camera();
        link.set_permission_probe(LinkPermission::DeclinedOnce);
        link.set_request_permission(LinkPermission::DeclinedOnce);
        assert_eq!(camera.permission().ok(), Some(PermissionState::Denied));
        assert_eq!(
            err_kind(camera.request_permission()),
            Some(ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn declined_permanently_maps_to_permanently_denied() {
        let (link, camera) = scripted_camera();
        link.set_permission_probe(LinkPermission::DeclinedPermanently);
        link.set_request_permission(LinkPermission::DeclinedPermanently);
        assert_eq!(camera.permission().ok(), Some(PermissionState::Denied));
        assert_eq!(
            err_kind(camera.request_permission()),
            Some(ErrorKind::PermissionPermanentlyDenied)
        );
    }

    #[test]
    fn restricted_probe_maps_to_permission_restricted() {
        let (link, camera) = scripted_camera();
        link.set_permission_probe(LinkPermission::Restricted);
        link.set_request_permission(LinkPermission::Restricted);
        assert_eq!(camera.permission().ok(), Some(PermissionState::Denied));
        assert_eq!(
            err_kind(camera.request_permission()),
            Some(ErrorKind::PermissionRestricted)
        );
    }

    #[cfg(feature = "microphone")]
    #[test]
    fn declined_mic_probe_fails_audio_recording() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_mic_permission(LinkPermission::DeclinedOnce);
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        let options = RecordingOptions {
            audio: true,
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.start_recording(&options)),
            Some(ErrorKind::MicPermissionDenied)
        );
    }

    #[cfg(feature = "microphone")]
    #[test]
    fn audio_permission_failure_maps_to_mic_permission_denied() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_mic_permission(LinkPermission::Granted);
        link.fail_start_recording(LinkFailure::AudioPermission);
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        let options = RecordingOptions {
            audio: true,
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.start_recording(&options)),
            Some(ErrorKind::MicPermissionDenied)
        );
    }

    #[test]
    fn device_list_busy_maps_to_device_busy() {
        let (link, camera) = scripted_camera();
        link.fail_device_list(LinkFailure::Busy);
        assert_eq!(err_kind(camera.devices()), Some(ErrorKind::DeviceBusy));
    }

    #[test]
    fn device_list_missing_maps_to_not_available() {
        let (link, camera) = scripted_camera();
        link.fail_device_list(LinkFailure::Missing);
        assert_eq!(err_kind(camera.devices()), Some(ErrorKind::NotAvailable));
    }

    #[test]
    fn device_list_returns_scripted_devices() {
        let (link, camera) = scripted_camera();
        link.set_device_list(vec![CameraInfo {
            id: CameraId("0".into()),
            name: "Back".into(),
            position: CameraPosition::Back,
        }]);
        let devices = camera.devices().expect("scripted list resolves");
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id.0, "0");
    }

    #[test]
    fn open_busy_failure_maps_to_device_busy() {
        let (link, camera) = scripted_camera();
        link.fail_open_device(LinkFailure::Busy);
        assert_eq!(
            err_kind(camera.open(&CameraId("0".into()))),
            Some(ErrorKind::DeviceBusy)
        );
    }

    #[test]
    fn capture_format_failure_maps_to_format_unsupported() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.fail_capture_photo(LinkFailure::Format);
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        assert_eq!(
            err_kind(device.capture_photo(&PhotoOptions::default())),
            Some(ErrorKind::FormatUnsupported)
        );
    }

    #[test]
    fn capture_returns_the_scripted_photo() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        let scripted = Photo {
            data: vec![7, 7, 7],
            mime: "image/heif",
            resolution: Resolution {
                width: 1280,
                height: 720,
            },
            orientation: Orientation::PortraitDown,
        };
        link.set_capture_photo(scripted.clone());
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        assert_eq!(device.capture_photo(&PhotoOptions::default()), Ok(scripted));
    }

    #[test]
    fn start_preview_missing_maps_to_not_available() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.fail_start_preview(LinkFailure::Missing);
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        assert_eq!(
            err_kind(device.start_preview()),
            Some(ErrorKind::NotAvailable)
        );
    }

    #[test]
    fn frames_forward_to_the_link() {
        let (link, _camera) = scripted_camera();
        let stream = AndroidPreview {
            link: Arc::clone(&link),
            device_closed: Arc::default(),
        };
        let scripted = Frame {
            data: vec![9],
            resolution: Resolution {
                width: 64,
                height: 64,
            },
            orientation: Orientation::PortraitUp,
        };
        link.set_next_frame(scripted.clone());
        assert_eq!(stream.next_frame(), Ok(scripted));
        link.fail_next_frame(LinkFailure::Missing);
        assert_eq!(err_kind(stream.next_frame()), Some(ErrorKind::NotAvailable));
    }

    #[test]
    fn recording_orientation_failure_maps_to_orientation_unsupported() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.fail_start_recording(LinkFailure::Orientation);
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        let options = RecordingOptions {
            orientation: Some(Orientation::PortraitUp),
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.start_recording(&options)),
            Some(ErrorKind::OrientationUnsupported)
        );
    }

    #[test]
    fn interrupted_stop_maps_to_interrupted() {
        let (link, _camera) = scripted_camera();
        link.fail_stop_recording(LinkFailure::Interrupted);
        let session = AndroidRecording {
            link: Arc::clone(&link),
            device_closed: Arc::default(),
        };
        assert_eq!(err_kind(session.stop()), Some(ErrorKind::Interrupted));
    }

    #[test]
    fn stop_returns_the_scripted_recording() {
        let (link, _camera) = scripted_camera();
        let session = AndroidRecording {
            link: Arc::clone(&link),
            device_closed: Arc::default(),
        };
        let scripted = Recording {
            data: vec![4, 5],
            mime: "video/mp4",
            resolution: Resolution {
                width: 1920,
                height: 1080,
            },
        };
        link.set_stop_recording(scripted.clone());
        assert_eq!(session.stop(), Ok(scripted));
    }

    #[test]
    fn cancel_and_orientation_forward_to_the_link() {
        let (link, _camera) = scripted_camera();
        link.set_recording_orientation(Orientation::LandscapeLeft);
        let session = AndroidRecording {
            link: Arc::clone(&link),
            device_closed: Arc::default(),
        };
        assert_eq!(session.orientation(), Orientation::LandscapeLeft);
        assert_eq!(err_kind(session.cancel()), Some(ErrorKind::NotAvailable));
        link.set_cancel_recording();
        assert_eq!(session.cancel().ok(), Some(()));
    }

    #[test]
    fn invalid_arguments_never_reach_the_link() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        assert_eq!(
            err_kind(camera.open(&CameraId(String::new()))),
            Some(ErrorKind::InvalidArgument)
        );
        let device = camera
            .open(&CameraId("0".into()))
            .expect("scripted open resolves");
        let options = RecordingOptions {
            mime: Some(""),
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.start_recording(&options)),
            Some(ErrorKind::InvalidArgument)
        );
    }
    #[test]
    fn an_undetermined_permission_is_not_an_error() {
        let (link, camera) = scripted_camera();
        link.set_permission_probe(LinkPermission::NotDetermined);
        link.set_request_permission(LinkPermission::NotDetermined);
        assert_eq!(
            camera.permission().ok(),
            Some(PermissionState::NotDetermined)
        );
        assert_eq!(
            camera.request_permission().ok(),
            Some(PermissionState::NotDetermined)
        );
    }

    #[test]
    fn a_failed_permission_service_is_a_backend_error() {
        let (link, camera) = scripted_camera();
        link.set_permission_probe(LinkPermission::Failed);
        link.set_request_permission(LinkPermission::Failed);
        assert_eq!(err_kind(camera.permission()), Some(ErrorKind::Backend));
        assert_eq!(
            err_kind(camera.request_permission()),
            Some(ErrorKind::Backend)
        );
    }

    #[cfg(feature = "microphone")]
    #[test]
    fn an_undetermined_microphone_starts_no_recording_with_audio() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_start_recording();
        link.set_mic_permission(LinkPermission::NotDetermined);
        let device = camera.open(&CameraId("0".into())).expect("open");
        let options = RecordingOptions {
            audio: true,
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.start_recording(&options)),
            Some(ErrorKind::MicPermissionDenied)
        );
    }

    #[test]
    fn each_link_failure_has_one_code() {
        let codes = [
            (LinkFailure::Busy, ErrorKind::DeviceBusy),
            (LinkFailure::Missing, ErrorKind::NotAvailable),
            (LinkFailure::Unavailable, ErrorKind::NotAvailable),
            (LinkFailure::AudioPermission, ErrorKind::MicPermissionDenied),
            (LinkFailure::Format, ErrorKind::FormatUnsupported),
            (LinkFailure::Orientation, ErrorKind::OrientationUnsupported),
            (LinkFailure::Interrupted, ErrorKind::Interrupted),
            (LinkFailure::Permission, ErrorKind::PermissionDenied),
            (LinkFailure::Failed, ErrorKind::Backend),
        ];
        for (failure, kind) in codes {
            let (link, camera) = scripted_camera();
            link.fail_open_device(failure);
            assert_eq!(err_kind(camera.open(&CameraId("0".into()))), Some(kind));
        }
    }

    #[test]
    fn a_format_android_cannot_write_is_refused_before_the_link() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_start_recording();
        let device = camera.open(&CameraId("0".into())).expect("open");
        let photo = PhotoOptions {
            mime: Some("image/png"),
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.capture_photo(&photo)),
            Some(ErrorKind::FormatUnsupported)
        );
        let empty = PhotoOptions {
            resolution: Some(Resolution {
                width: 0,
                height: 480,
            }),
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.capture_photo(&empty)),
            Some(ErrorKind::FormatUnsupported)
        );
        let video = RecordingOptions {
            mime: Some("video/webm"),
            ..Default::default()
        };
        assert_eq!(
            err_kind(device.start_recording(&video)),
            Some(ErrorKind::FormatUnsupported)
        );
    }

    #[test]
    fn dropping_without_closing_releases_the_hardware() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_start_preview();
        link.set_start_recording();
        let device = camera.open(&CameraId("0".into())).expect("open");
        drop(device.start_preview().expect("preview"));
        drop(
            device
                .start_recording(&RecordingOptions::default())
                .expect("recording"),
        );
        drop(device);
        assert_eq!(link.released(), ["preview", "recording", "device"]);
    }

    #[test]
    fn a_resolved_handle_releases_nothing_again() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_start_preview();
        link.set_start_recording();
        let device = camera.open(&CameraId("0".into())).expect("open");
        let preview = device.start_preview().expect("preview");
        let recording = device
            .start_recording(&RecordingOptions::default())
            .expect("recording");
        let _ = preview.close();
        let _ = recording.cancel();
        let _ = device.close();
        drop((preview, recording, device));
        assert_eq!(link.released(), ["preview", "recording", "device"]);
    }

    #[test]
    fn closing_the_device_ends_its_preview_and_recording() {
        let (link, camera) = scripted_camera();
        link.set_open_device();
        link.set_start_preview();
        link.set_start_recording();
        let device = camera.open(&CameraId("0".into())).expect("open");
        let preview = device.start_preview().expect("preview");
        let recording = device
            .start_recording(&RecordingOptions::default())
            .expect("recording");
        let _ = device.close();
        assert_eq!(
            err_kind(preview.next_frame()),
            Some(ErrorKind::AlreadyResolved)
        );
        assert_eq!(err_kind(recording.stop()), Some(ErrorKind::Interrupted));
        drop((preview, recording));
        assert_eq!(link.released(), ["device"]);
    }
}
