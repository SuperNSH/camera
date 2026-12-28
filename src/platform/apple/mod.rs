#[cfg(any(test, target_os = "macos", target_os = "ios"))]
mod pixels;
#[cfg(target_os = "ios")]
mod rotation;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod system;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod writer;

use std::sync::Arc;

#[cfg(test)]
use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub use system::SystemLink;

#[cfg(any(test, target_os = "macos", target_os = "ios"))]
use crate::options::CameraPosition;
use crate::{
    backend::{Backend, DeviceBackend, PreviewBackend, RecordingBackend},
    error::{CameraError, ErrorKind},
    options::{
        CameraId, CameraInfo, Frame, Orientation, PermissionState, Photo, PhotoOptions, Recording,
        RecordingOptions,
    },
};

pub trait AvFoundationLink: Send + Sync {
    fn for_device(self: &Arc<Self>) -> Arc<Self> {
        Arc::clone(self)
    }
    fn permission_probe(&self) -> LinkPermission;
    fn request_permission(&self) -> LinkPermission;
    fn mic_permission_probe(&self) -> LinkPermission;
    fn request_mic_permission(&self) -> LinkPermission;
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
    NotDetermined,
    Granted,
    DeclinedOnce,
    DeclinedPermanently,
    Restricted,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LinkFailure {
    Busy,
    Missing,
    AudioPermission,
    Permission,
    Restricted,
    Format,
    Orientation,
    Interrupted,
    Closed,
    Failed(i64),
    Unavailable,
}

fn coded(failure: LinkFailure) -> CameraError {
    CameraError::new(match failure {
        LinkFailure::Busy => ErrorKind::DeviceBusy,
        LinkFailure::Missing | LinkFailure::Unavailable => ErrorKind::NotAvailable,
        LinkFailure::AudioPermission => ErrorKind::MicPermissionDenied,
        LinkFailure::Permission => ErrorKind::PermissionDenied,
        LinkFailure::Restricted => ErrorKind::PermissionRestricted,
        LinkFailure::Format => ErrorKind::FormatUnsupported,
        LinkFailure::Orientation => ErrorKind::OrientationUnsupported,
        LinkFailure::Interrupted => ErrorKind::Interrupted,
        LinkFailure::Closed => ErrorKind::AlreadyResolved,
        LinkFailure::Failed(status) => {
            return CameraError::new(ErrorKind::Backend).with_status(status);
        }
    })
}

#[cfg(any(test, target_os = "macos", target_os = "ios"))]
fn position_of(side: Option<CameraPosition>, built_in: bool, continuity: bool) -> CameraPosition {
    match side {
        _ if continuity => CameraPosition::External,
        Some(side) => side,
        None if built_in => CameraPosition::Front,
        None => CameraPosition::External,
    }
}

pub struct NullLink;

impl AvFoundationLink for NullLink {
    fn permission_probe(&self) -> LinkPermission {
        LinkPermission::Unavailable
    }

    fn request_permission(&self) -> LinkPermission {
        LinkPermission::Unavailable
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        LinkPermission::Unavailable
    }

    fn request_mic_permission(&self) -> LinkPermission {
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
struct ScriptedState {
    permission_probe: LinkPermission,
    request_permission: LinkPermission,
    mic_permission: LinkPermission,
    requested_mic_permission: LinkPermission,
    stopped_previews: u32,
    device_list: Result<Vec<CameraInfo>, LinkFailure>,
    open_device: Result<(), LinkFailure>,
    capture_photo: Option<Result<Photo, LinkFailure>>,
    start_preview: Result<(), LinkFailure>,
    next_frame: Option<Result<Frame, LinkFailure>>,
    start_recording: Result<(), LinkFailure>,
    recording_orientation: Orientation,
    stop_recording: Option<Result<Recording, LinkFailure>>,
    cancel_recording: Result<(), LinkFailure>,
    close_device: Result<(), LinkFailure>,
}

#[cfg(test)]
impl ScriptedState {
    fn new() -> Self {
        Self {
            permission_probe: LinkPermission::Unavailable,
            request_permission: LinkPermission::Unavailable,
            mic_permission: LinkPermission::Unavailable,
            requested_mic_permission: LinkPermission::Unavailable,
            stopped_previews: 0,
            device_list: Err(LinkFailure::Unavailable),
            open_device: Err(LinkFailure::Unavailable),
            capture_photo: None,
            start_preview: Err(LinkFailure::Unavailable),
            next_frame: None,
            start_recording: Err(LinkFailure::Unavailable),
            recording_orientation: Orientation::PortraitUp,
            stop_recording: None,
            cancel_recording: Err(LinkFailure::Unavailable),
            close_device: Err(LinkFailure::Unavailable),
        }
    }
}

#[cfg(test)]
impl Default for ScriptedLink {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl ScriptedLink {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ScriptedState::new())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ScriptedState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_permission_probe(&self, permission: LinkPermission) {
        self.lock().permission_probe = permission;
    }

    pub fn set_request_permission(&self, permission: LinkPermission) {
        self.lock().request_permission = permission;
    }

    #[cfg(feature = "microphone")]
    pub fn set_mic_permission(&self, permission: LinkPermission) {
        self.lock().mic_permission = permission;
    }

    #[cfg(feature = "microphone")]
    pub fn set_requested_mic_permission(&self, permission: LinkPermission) {
        self.lock().requested_mic_permission = permission;
    }

    pub fn stopped_previews(&self) -> u32 {
        self.lock().stopped_previews
    }

    pub fn set_start_preview(&self) {
        self.lock().start_preview = Ok(());
    }

    pub fn set_device_list(&self, devices: Vec<CameraInfo>) {
        self.lock().device_list = Ok(devices);
    }

    pub fn fail_device_list(&self, failure: LinkFailure) {
        self.lock().device_list = Err(failure);
    }

    pub fn set_open_device(&self) {
        self.lock().open_device = Ok(());
    }

    pub fn fail_open_device(&self, failure: LinkFailure) {
        self.lock().open_device = Err(failure);
    }

    pub fn set_capture_photo(&self, photo: Photo) {
        self.lock().capture_photo = Some(Ok(photo));
    }

    pub fn fail_capture_photo(&self, failure: LinkFailure) {
        self.lock().capture_photo = Some(Err(failure));
    }

    pub fn fail_start_preview(&self, failure: LinkFailure) {
        self.lock().start_preview = Err(failure);
    }

    pub fn set_next_frame(&self, frame: Frame) {
        self.lock().next_frame = Some(Ok(frame));
    }

    pub fn fail_next_frame(&self, failure: LinkFailure) {
        self.lock().next_frame = Some(Err(failure));
    }

    pub fn fail_start_recording(&self, failure: LinkFailure) {
        self.lock().start_recording = Err(failure);
    }

    pub fn set_recording_orientation(&self, orientation: Orientation) {
        self.lock().recording_orientation = orientation;
    }

    pub fn set_stop_recording(&self, recording: Recording) {
        self.lock().stop_recording = Some(Ok(recording));
    }

    pub fn fail_stop_recording(&self, failure: LinkFailure) {
        self.lock().stop_recording = Some(Err(failure));
    }

    pub fn set_cancel_recording(&self) {
        self.lock().cancel_recording = Ok(());
    }
}

#[cfg(test)]
impl AvFoundationLink for ScriptedLink {
    fn permission_probe(&self) -> LinkPermission {
        self.lock().permission_probe
    }

    fn request_permission(&self) -> LinkPermission {
        self.lock().request_permission
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        self.lock().mic_permission
    }

    fn request_mic_permission(&self) -> LinkPermission {
        self.lock().requested_mic_permission
    }

    fn stop_preview(&self) -> Result<(), LinkFailure> {
        self.lock().stopped_previews += 1;
        Ok(())
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        self.lock().device_list.clone()
    }

    fn open_device(&self, _id: &CameraId) -> Result<(), LinkFailure> {
        self.lock().open_device
    }

    fn capture_photo(&self, _options: &PhotoOptions) -> Result<Photo, LinkFailure> {
        self.lock()
            .capture_photo
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn start_preview(&self) -> Result<(), LinkFailure> {
        self.lock().start_preview
    }

    fn next_frame(&self) -> Result<Frame, LinkFailure> {
        self.lock()
            .next_frame
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn start_recording(&self, _options: &RecordingOptions) -> Result<(), LinkFailure> {
        self.lock().start_recording
    }

    fn recording_orientation(&self) -> Orientation {
        self.lock().recording_orientation
    }

    fn stop_recording(&self) -> Result<Recording, LinkFailure> {
        self.lock()
            .stop_recording
            .clone()
            .unwrap_or(Err(LinkFailure::Unavailable))
    }

    fn cancel_recording(&self) -> Result<(), LinkFailure> {
        self.lock().cancel_recording
    }

    fn close_device(&self) -> Result<(), LinkFailure> {
        self.lock().close_device
    }
}

pub struct AppleBackend<L: AvFoundationLink> {
    link: Arc<L>,
}

impl AppleBackend<NullLink> {
    pub fn new() -> Self {
        Self {
            link: Arc::new(NullLink),
        }
    }
}

impl Default for AppleBackend<NullLink> {
    fn default() -> Self {
        Self::new()
    }
}

impl<L: AvFoundationLink> AppleBackend<L> {
    pub fn with_link(link: Arc<L>) -> Self {
        Self { link }
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
impl AppleBackend<SystemLink> {
    pub fn system() -> Self {
        Self::with_link(Arc::new(SystemLink::new()))
    }
}

impl<L: AvFoundationLink + 'static> Backend for AppleBackend<L> {
    fn permission(&self) -> Result<PermissionState, CameraError> {
        match self.link.permission_probe() {
            LinkPermission::NotDetermined => Ok(PermissionState::NotDetermined),
            LinkPermission::Granted => Ok(PermissionState::Granted),
            LinkPermission::DeclinedOnce
            | LinkPermission::DeclinedPermanently
            | LinkPermission::Restricted => Ok(PermissionState::Denied),
            LinkPermission::Unavailable => Err(CameraError::new(ErrorKind::NotAvailable)),
        }
    }

    fn request_permission(&self) -> Result<PermissionState, CameraError> {
        match self.link.request_permission() {
            LinkPermission::NotDetermined => Ok(PermissionState::NotDetermined),
            LinkPermission::Granted => Ok(PermissionState::Granted),
            LinkPermission::DeclinedOnce => Err(CameraError::new(ErrorKind::PermissionDenied)),
            LinkPermission::DeclinedPermanently => {
                Err(CameraError::new(ErrorKind::PermissionPermanentlyDenied))
            }
            LinkPermission::Restricted => Err(CameraError::new(ErrorKind::PermissionRestricted)),
            LinkPermission::Unavailable => Err(CameraError::new(ErrorKind::NotAvailable)),
        }
    }

    fn devices(&self) -> Result<Vec<CameraInfo>, CameraError> {
        self.link.device_list().map_err(coded)
    }

    fn open_device(&self, id: &CameraId) -> Result<Box<dyn DeviceBackend>, CameraError> {
        let link = self.link.for_device();
        link.open_device(id).map_err(coded)?;
        Ok(Box::new(AppleDevice { link }))
    }
}

pub struct AppleDevice<L: AvFoundationLink> {
    link: Arc<L>,
}

impl<L: AvFoundationLink + 'static> DeviceBackend for AppleDevice<L> {
    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, CameraError> {
        self.link.capture_photo(options).map_err(coded)
    }

    fn start_preview(&self) -> Result<Box<dyn PreviewBackend>, CameraError> {
        self.link.start_preview().map_err(coded)?;
        Ok(Box::new(ApplePreview {
            link: Arc::clone(&self.link),
        }))
    }

    fn start_recording(
        &self,
        options: &RecordingOptions,
    ) -> Result<Box<dyn RecordingBackend>, CameraError> {
        if options.audio {
            let mut microphone = self.link.mic_permission_probe();
            if microphone == LinkPermission::NotDetermined {
                microphone = self.link.request_mic_permission();
            }
            match microphone {
                LinkPermission::Granted => {}
                LinkPermission::NotDetermined
                | LinkPermission::DeclinedOnce
                | LinkPermission::DeclinedPermanently
                | LinkPermission::Restricted => {
                    return Err(CameraError::new(ErrorKind::MicPermissionDenied));
                }
                LinkPermission::Unavailable => {
                    return Err(CameraError::new(ErrorKind::NotAvailable));
                }
            }
        }
        self.link.start_recording(options).map_err(coded)?;
        Ok(Box::new(AppleRecording {
            link: Arc::clone(&self.link),
        }))
    }

    fn close(&self) -> Result<(), CameraError> {
        self.link.close_device().map_err(coded)
    }
}

pub struct ApplePreview<L: AvFoundationLink> {
    link: Arc<L>,
}

impl<L: AvFoundationLink> PreviewBackend for ApplePreview<L> {
    fn next_frame(&self) -> Result<Frame, CameraError> {
        self.link.next_frame().map_err(coded)
    }

    fn close(&self) -> Result<(), CameraError> {
        self.link.stop_preview().map_err(coded)
    }
}

pub struct AppleRecording<L: AvFoundationLink> {
    link: Arc<L>,
}

impl<L: AvFoundationLink> RecordingBackend for AppleRecording<L> {
    fn orientation(&self) -> Orientation {
        self.link.recording_orientation()
    }

    fn stop(&self) -> Result<Recording, CameraError> {
        self.link.stop_recording().map_err(coded)
    }

    fn cancel(&self) -> Result<(), CameraError> {
        self.link.cancel_recording().map_err(coded)
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) fn default_backend() -> Arc<dyn Backend> {
    Arc::new(AppleBackend::system())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, Resolution};

    fn camera_over(link: &Arc<ScriptedLink>) -> Camera {
        Camera::with_backend(Arc::new(AppleBackend::with_link(Arc::clone(link))))
    }

    fn back_camera_id() -> CameraId {
        CameraId("back".into())
    }

    fn recording_options(audio: bool, orientation: Option<Orientation>) -> RecordingOptions {
        RecordingOptions {
            resolution: None,
            fps: None,
            mime: None,
            audio,
            orientation,
        }
    }

    #[test]
    fn an_iphone_used_as_a_mac_camera_is_external() {
        use CameraPosition::{Back, External, Front};
        assert_eq!(position_of(None, true, true), External);
        assert_eq!(position_of(Some(Front), true, true), External);
        assert_eq!(position_of(Some(Back), false, true), External);
        assert_eq!(position_of(None, true, false), Front);
        assert_eq!(position_of(Some(Back), false, false), Back);
        assert_eq!(position_of(None, false, false), External);
    }

    #[test]
    fn null_link_resolves_not_available_everywhere() {
        let camera = Camera::with_backend(Arc::new(AppleBackend::new()));
        let probe = camera.permission().expect_err("probe fails");
        assert_eq!(probe.kind(), ErrorKind::NotAvailable);
        let request = camera.request_permission().expect_err("request fails");
        assert_eq!(request.kind(), ErrorKind::NotAvailable);
        let devices = camera.devices().expect_err("list fails");
        assert_eq!(devices.kind(), ErrorKind::NotAvailable);
        let open = camera.open(&back_camera_id()).err().expect("open fails");
        assert_eq!(open.kind(), ErrorKind::NotAvailable);
    }

    #[test]
    fn scripted_permission_probe_maps_per_table() {
        let denied = [
            LinkPermission::DeclinedOnce,
            LinkPermission::DeclinedPermanently,
            LinkPermission::Restricted,
        ];
        for scripted in denied {
            let link = Arc::new(ScriptedLink::new());
            link.set_permission_probe(scripted);
            let camera = camera_over(&link);
            let state = camera.permission().expect("state resolves");
            assert_eq!(state, PermissionState::Denied);
        }
        let link = Arc::new(ScriptedLink::new());
        link.set_permission_probe(LinkPermission::Granted);
        let camera = camera_over(&link);
        let state = camera.permission().expect("granted");
        assert_eq!(state, PermissionState::Granted);
    }

    #[test]
    fn scripted_request_permission_maps_per_table() {
        let cases = [
            (LinkPermission::Granted, Ok(PermissionState::Granted)),
            (
                LinkPermission::DeclinedOnce,
                Err(ErrorKind::PermissionDenied),
            ),
            (
                LinkPermission::DeclinedPermanently,
                Err(ErrorKind::PermissionPermanentlyDenied),
            ),
            (
                LinkPermission::Restricted,
                Err(ErrorKind::PermissionRestricted),
            ),
            (LinkPermission::Unavailable, Err(ErrorKind::NotAvailable)),
        ];
        for (scripted, expected) in cases {
            let link = Arc::new(ScriptedLink::new());
            link.set_request_permission(scripted);
            let camera = camera_over(&link);
            let answer = camera.request_permission();
            match expected {
                Ok(state) => assert_eq!(answer.expect("granted"), state),
                Err(kind) => assert_eq!(answer.expect_err("denied").kind(), kind),
            }
        }
    }

    #[cfg(feature = "microphone")]
    #[test]
    fn mic_probe_rides_only_on_audio_recordings() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.set_mic_permission(LinkPermission::DeclinedOnce);
        link.fail_start_recording(LinkFailure::Format);
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let err = device
            .start_recording(&recording_options(true, None))
            .err()
            .expect("audio recording refused");
        assert_eq!(err.kind(), ErrorKind::MicPermissionDenied);
        let err = device
            .start_recording(&recording_options(false, None))
            .err()
            .expect("silent path reaches the link");
        assert_eq!(err.kind(), ErrorKind::FormatUnsupported);
    }

    #[cfg(feature = "microphone")]
    #[test]
    fn start_recording_audio_permission_maps_to_mic_permission_denied() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.set_mic_permission(LinkPermission::Granted);
        link.fail_start_recording(LinkFailure::AudioPermission);
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let err = device
            .start_recording(&recording_options(true, None))
            .err()
            .expect("link reports audio permission");
        assert_eq!(err.kind(), ErrorKind::MicPermissionDenied);
    }

    #[test]
    fn device_list_failures_map_per_table() {
        let link = Arc::new(ScriptedLink::new());
        link.fail_device_list(LinkFailure::Busy);
        let camera = camera_over(&link);
        let busy = camera.devices().expect_err("busy fails");
        assert_eq!(busy.kind(), ErrorKind::DeviceBusy);
        link.fail_device_list(LinkFailure::Missing);
        let missing = camera.devices().expect_err("missing fails");
        assert_eq!(missing.kind(), ErrorKind::NotAvailable);
        link.set_device_list(Vec::new());
        let devices = camera.devices().expect("empty list resolves");
        assert!(devices.is_empty());
    }

    #[test]
    fn open_device_failures_map_per_table() {
        let link = Arc::new(ScriptedLink::new());
        link.fail_open_device(LinkFailure::Busy);
        let camera = camera_over(&link);
        let busy = camera.open(&back_camera_id()).err().expect("busy fails");
        assert_eq!(busy.kind(), ErrorKind::DeviceBusy);
        link.fail_open_device(LinkFailure::Missing);
        let missing = camera.open(&back_camera_id()).err().expect("missing fails");
        assert_eq!(missing.kind(), ErrorKind::NotAvailable);
    }

    #[test]
    fn scripted_open_then_capture_format_maps_to_format_unsupported() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.fail_capture_photo(LinkFailure::Format);
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let options = PhotoOptions {
            resolution: None,
            mime: None,
        };
        let err = device.capture_photo(&options).expect_err("format refused");
        assert_eq!(err.kind(), ErrorKind::FormatUnsupported);
    }

    #[test]
    fn scripted_capture_returns_the_scripted_photo() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.set_capture_photo(Photo {
            data: vec![7, 7],
            mime: "image/heif",
            resolution: Resolution {
                width: 1280,
                height: 720,
            },
            orientation: Orientation::PortraitDown,
        });
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let options = PhotoOptions {
            resolution: None,
            mime: None,
        };
        let photo = device.capture_photo(&options).expect("photo resolves");
        assert_eq!(photo.data, vec![7, 7]);
        assert_eq!(photo.mime, "image/heif");
        assert_eq!(photo.orientation, Orientation::PortraitDown);
    }

    #[test]
    fn start_recording_orientation_maps_to_orientation_unsupported() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.fail_start_recording(LinkFailure::Orientation);
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let err = device
            .start_recording(&recording_options(false, Some(Orientation::LandscapeLeft)))
            .err()
            .expect("orientation refused");
        assert_eq!(err.kind(), ErrorKind::OrientationUnsupported);
    }

    #[test]
    fn stop_interrupted_maps_to_interrupted() {
        let link = Arc::new(ScriptedLink::new());
        link.fail_stop_recording(LinkFailure::Interrupted);
        let session = AppleRecording {
            link: Arc::clone(&link),
        };
        let err = session.stop().expect_err("interrupted");
        assert_eq!(err.kind(), ErrorKind::Interrupted);
    }

    #[test]
    fn scripted_stop_returns_the_recording_and_reports_orientation() {
        let link = Arc::new(ScriptedLink::new());
        link.set_recording_orientation(Orientation::LandscapeRight);
        link.set_stop_recording(Recording {
            data: vec![1, 2, 3],
            mime: "video/mp4",
            resolution: Resolution {
                width: 640,
                height: 480,
            },
        });
        let session = AppleRecording {
            link: Arc::clone(&link),
        };
        assert_eq!(session.orientation(), Orientation::LandscapeRight);
        let recording = session.stop().expect("stop resolves");
        assert_eq!(recording.data, vec![1, 2, 3]);
        assert_eq!(recording.mime, "video/mp4");
        assert_eq!(recording.resolution.width, 640);
    }

    #[test]
    fn scripted_cancel_resolves_ok() {
        let link = Arc::new(ScriptedLink::new());
        link.set_cancel_recording();
        let session = AppleRecording {
            link: Arc::clone(&link),
        };
        session.cancel().expect("cancel resolves");
    }

    #[test]
    fn preview_start_failure_maps_to_not_available() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.fail_start_preview(LinkFailure::Missing);
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let err = device.start_preview().err().expect("preview refused");
        assert_eq!(err.kind(), ErrorKind::NotAvailable);
    }

    #[test]
    fn preview_frames_resolve_then_run_out_to_not_available() {
        let link = Arc::new(ScriptedLink::new());
        link.set_next_frame(Frame {
            data: vec![9],
            resolution: Resolution {
                width: 320,
                height: 240,
            },
            orientation: Orientation::PortraitUp,
        });
        let preview = ApplePreview {
            link: Arc::clone(&link),
        };
        let frame = preview.next_frame().expect("frame resolves");
        assert_eq!(frame.data, vec![9]);
        link.fail_next_frame(LinkFailure::Missing);
        let err = preview.next_frame().expect_err("frames run out");
        assert_eq!(err.kind(), ErrorKind::NotAvailable);
    }

    #[test]
    fn invalid_arguments_never_reach_the_link() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.fail_capture_photo(LinkFailure::Format);
        let camera = camera_over(&link);
        let empty_id = camera
            .open(&CameraId(String::new()))
            .err()
            .expect("empty id refused");
        assert_eq!(empty_id.kind(), ErrorKind::InvalidArgument);
        let device = camera.open(&back_camera_id()).expect("valid id opens");
        let empty_mime = PhotoOptions {
            resolution: None,
            mime: Some(""),
        };
        let err = device
            .capture_photo(&empty_mime)
            .expect_err("empty mime refused");
        assert_eq!(err.kind(), ErrorKind::InvalidArgument);
        let valid = PhotoOptions {
            resolution: None,
            mime: Some("image/jpeg"),
        };
        let err = device.capture_photo(&valid).expect_err("format refused");
        assert_eq!(err.kind(), ErrorKind::FormatUnsupported);
    }

    #[test]
    fn an_unasked_permission_is_reported_not_determined() {
        let link = Arc::new(ScriptedLink::new());
        link.set_permission_probe(LinkPermission::NotDetermined);
        link.set_request_permission(LinkPermission::NotDetermined);
        let camera = camera_over(&link);
        assert_eq!(camera.permission(), Ok(PermissionState::NotDetermined));
        assert_eq!(
            camera.request_permission(),
            Ok(PermissionState::NotDetermined)
        );
    }

    #[cfg(feature = "microphone")]
    #[test]
    fn an_unasked_microphone_is_asked_before_recording_with_audio() {
        let cases = [
            (LinkPermission::Granted, ErrorKind::FormatUnsupported),
            (LinkPermission::DeclinedOnce, ErrorKind::MicPermissionDenied),
            (
                LinkPermission::NotDetermined,
                ErrorKind::MicPermissionDenied,
            ),
        ];
        for (answer, expected) in cases {
            let link = Arc::new(ScriptedLink::new());
            link.set_open_device();
            link.set_mic_permission(LinkPermission::NotDetermined);
            link.set_requested_mic_permission(answer);
            link.fail_start_recording(LinkFailure::Format);
            let camera = camera_over(&link);
            let device = camera.open(&back_camera_id()).expect("device opens");
            let err = device
                .start_recording(&recording_options(true, None))
                .err()
                .expect("nothing records");
            assert_eq!(err.kind(), expected);
        }
    }

    #[test]
    fn every_link_failure_has_one_code() {
        let cases = [
            (LinkFailure::Busy, ErrorKind::DeviceBusy),
            (LinkFailure::Missing, ErrorKind::NotAvailable),
            (LinkFailure::Unavailable, ErrorKind::NotAvailable),
            (LinkFailure::AudioPermission, ErrorKind::MicPermissionDenied),
            (LinkFailure::Permission, ErrorKind::PermissionDenied),
            (LinkFailure::Restricted, ErrorKind::PermissionRestricted),
            (LinkFailure::Format, ErrorKind::FormatUnsupported),
            (LinkFailure::Orientation, ErrorKind::OrientationUnsupported),
            (LinkFailure::Interrupted, ErrorKind::Interrupted),
            (LinkFailure::Closed, ErrorKind::AlreadyResolved),
            (LinkFailure::Failed(-11800), ErrorKind::Backend),
        ];
        for (failure, kind) in cases {
            assert_eq!(coded(failure).kind(), kind);
        }
        assert_eq!(coded(LinkFailure::Failed(-11800)).status(), Some(-11800));
    }

    #[test]
    fn a_preview_stops_its_link_once_when_closed_or_dropped() {
        let link = Arc::new(ScriptedLink::new());
        link.set_open_device();
        link.set_start_preview();
        let camera = camera_over(&link);
        let device = camera.open(&back_camera_id()).expect("device opens");
        let preview = device.start_preview().expect("preview starts");
        preview.close().expect("preview closes");
        drop(preview);
        assert_eq!(link.stopped_previews(), 1);
        drop(device.start_preview().expect("preview starts"));
        assert_eq!(link.stopped_previews(), 2);
    }
}
