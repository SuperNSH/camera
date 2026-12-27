use std::{
    ptr::NonNull,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
#[cfg(target_os = "macos")]
use objc2::sel;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
#[cfg(target_os = "macos")]
use objc2_av_foundation::AVCaptureDeviceTypeExternal;
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureAudioDataOutput, AVCaptureAudioDataOutputSampleBufferDelegate,
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDeviceFormat,
    AVCaptureDeviceInput, AVCaptureDevicePosition, AVCaptureDeviceType,
    AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureDeviceWasDisconnectedNotification,
    AVCaptureOutput, AVCapturePhoto, AVCapturePhotoCaptureDelegate, AVCapturePhotoOutput,
    AVCapturePhotoSettings, AVCaptureResolvedPhotoSettings, AVCaptureSession,
    AVCaptureSessionInterruptionEndedNotification, AVCaptureSessionRuntimeErrorNotification,
    AVCaptureSessionWasInterruptedNotification, AVCaptureVideoDataOutput,
    AVCaptureVideoDataOutputSampleBufferDelegate, AVError, AVMediaType, AVMediaTypeAudio,
    AVMediaTypeVideo, AVVideoCodecKey, AVVideoCodecTypeHEVC, AVVideoCodecTypeJPEG,
};
#[cfg(target_os = "ios")]
use objc2_av_foundation::{
    AVCaptureDeviceTypeBuiltInTelephotoCamera, AVCaptureDeviceTypeBuiltInUltraWideCamera,
};
use objc2_core_foundation::CFString;
use objc2_core_media::{
    CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions, kCMTimeInvalid,
};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, kCVReturnSuccess,
};
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSError, NSNotification, NSNotificationCenter,
    NSNotificationName, NSNumber, NSString,
};

#[cfg(target_os = "ios")]
use super::rotation;
use super::{
    AvFoundationLink, LinkFailure, LinkPermission, pixels, position_of, writer::Mp4Writer,
};
use crate::options::{
    CameraId, CameraInfo, CameraPosition, Frame, Orientation, Photo, PhotoOptions, Recording,
    RecordingOptions, Resolution,
};

const FRAME_WAIT: Duration = Duration::from_secs(1);
const START_WAIT: Duration = Duration::from_secs(3);
const SHOT_WAIT: Duration = Duration::from_secs(10);
const ANSWER_WAIT: Duration = Duration::from_secs(60);
const SETTLE_FRAMES: u64 = 8;
const TURNS: bool = cfg!(target_os = "ios");

#[derive(Default)]
struct Feed {
    frames: u64,
    width: u32,
    height: u32,
    previews: u32,
    frame: Option<Frame>,
    recorder: Option<Mp4Writer>,
    requested: Option<Orientation>,
    pinned: Option<Orientation>,
    applied: Option<Orientation>,
    broken: bool,
    interrupted: bool,
    disconnected: bool,
    closed: bool,
}

impl Feed {
    fn stopped(&self) -> Result<(), LinkFailure> {
        if self.closed {
            Err(LinkFailure::Closed)
        } else if self.disconnected {
            Err(LinkFailure::Missing)
        } else if self.interrupted {
            Err(LinkFailure::Interrupted)
        } else {
            Ok(())
        }
    }

    fn break_recording(&mut self) {
        self.broken |= self.recorder.is_some();
    }
}

#[derive(Default)]
struct Shared {
    feed: Mutex<Feed>,
    changed: Condvar,
}

impl Shared {
    fn feed(&self) -> MutexGuard<'_, Feed> {
        self.feed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait(&self, limit: Duration, ready: impl Fn(&Feed) -> bool) -> MutexGuard<'_, Feed> {
        let waiting = |feed: &mut Feed| !ready(feed) && feed.stopped().is_ok();
        self.changed
            .wait_timeout_while(self.feed(), limit, waiting)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    fn change(&self, change: impl FnOnce(&mut Feed)) {
        change(&mut self.feed());
        self.changed.notify_all();
    }

    fn video(&self, sample: &CMSampleBuffer, connection: &AVCaptureConnection) {
        // SAFETY: the sample buffer is valid for the length of the callback.
        let Some(buffer) = (unsafe { sample.image_buffer() }) else {
            return;
        };
        let mut feed = self.feed();
        feed.width = CVPixelBufferGetWidth(&buffer) as u32;
        feed.height = CVPixelBufferGetHeight(&buffer) as u32;
        feed.frames += 1;
        if feed.previews > 0
            && let Some(data) = rgba(&buffer)
        {
            feed.frame = Some(Frame {
                data,
                resolution: Resolution {
                    width: feed.width,
                    height: feed.height,
                },
                orientation: feed.applied.unwrap_or_else(held),
            });
        }
        let size = (feed.width, feed.height);
        if let Some(recorder) = feed.recorder.as_mut()
            && recorder.size() == size
        {
            recorder.append_video(sample);
        }
        orient(&mut feed, connection);
        drop(feed);
        self.changed.notify_all();
    }

    fn audio(&self, sample: &CMSampleBuffer) {
        if let Some(recorder) = self.feed().recorder.as_mut() {
            recorder.append_audio(sample);
        }
    }
}

fn rgba(buffer: &CVPixelBuffer) -> Option<Vec<u8>> {
    if CVPixelBufferGetPixelFormatType(buffer) != kCVPixelFormatType_32BGRA {
        return None;
    }
    // SAFETY: the buffer is locked for reading here and unlocked below.
    let locked = unsafe { CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    if locked != kCVReturnSuccess {
        return None;
    }
    let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
    let stride = CVPixelBufferGetBytesPerRow(buffer);
    let width = CVPixelBufferGetWidth(buffer);
    let height = CVPixelBufferGetHeight(buffer);
    let data = (!base.is_null())
        .then(|| {
            // SAFETY: a locked, non-planar buffer is stride * height bytes long.
            unsafe { std::slice::from_raw_parts(base, stride * height) }
        })
        .and_then(|bytes| pixels::rgba_from_bgra(bytes, width, height, stride));
    // SAFETY: pairs with the lock above.
    unsafe { CVPixelBufferUnlockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly) };
    data
}

#[cfg(target_os = "ios")]
fn held() -> Orientation {
    rotation::current()
}

#[cfg(target_os = "macos")]
fn held() -> Orientation {
    Orientation::LandscapeLeft
}

#[cfg(target_os = "ios")]
fn orient(feed: &mut Feed, connection: &AVCaptureConnection) {
    let wanted = feed.pinned.unwrap_or_else(held);
    if feed.applied != Some(wanted) && rotation::apply(connection, wanted) {
        feed.applied = Some(wanted);
    }
}

#[cfg(target_os = "macos")]
fn orient(_feed: &mut Feed, _connection: &AVCaptureConnection) {}

struct SampleIvars {
    shared: Arc<Shared>,
    audio: bool,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "NshCameraSamples"]
    #[ivars = SampleIvars]
    struct Samples;

    unsafe impl NSObjectProtocol for Samples {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Samples {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn sample(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            connection: &AVCaptureConnection,
        ) {
            let ivars = self.ivars();
            if ivars.audio {
                ivars.shared.audio(sample);
            } else {
                ivars.shared.video(sample, connection);
            }
        }
    }

    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for Samples {}
);

impl Samples {
    fn new(shared: Arc<Shared>, audio: bool) -> Retained<Self> {
        let this = Self::alloc().set_ivars(SampleIvars { shared, audio });
        // SAFETY: NSObject's init takes no arguments and returns the object.
        unsafe { msg_send![super(this), init] }
    }
}

struct Still {
    data: Vec<u8>,
    width: u32,
    height: u32,
}

enum ShotEvent {
    Photo(Result<Still, LinkFailure>),
    Done(Option<LinkFailure>),
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "NshCameraShot"]
    #[ivars = mpsc::Sender<ShotEvent>]
    struct Shot;

    unsafe impl NSObjectProtocol for Shot {}

    unsafe impl AVCapturePhotoCaptureDelegate for Shot {
        #[unsafe(method(captureOutput:didFinishProcessingPhoto:error:))]
        fn processed(
            &self,
            _output: &AVCapturePhotoOutput,
            photo: &AVCapturePhoto,
            error: Option<&NSError>,
        ) {
            let still = match error {
                Some(error) => Err(failure(error)),
                None => still(photo),
            };
            let _ = self.ivars().send(ShotEvent::Photo(still));
        }

        #[unsafe(method(captureOutput:didFinishCaptureForResolvedSettings:error:))]
        fn finished(
            &self,
            _output: &AVCapturePhotoOutput,
            _settings: &AVCaptureResolvedPhotoSettings,
            error: Option<&NSError>,
        ) {
            let _ = self.ivars().send(ShotEvent::Done(error.map(failure)));
        }
    }
);

impl Shot {
    fn new(events: mpsc::Sender<ShotEvent>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(events);
        // SAFETY: NSObject's init takes no arguments and returns the object.
        unsafe { msg_send![super(this), init] }
    }
}

fn still(photo: &AVCapturePhoto) -> Result<Still, LinkFailure> {
    // SAFETY: the photo is the one handed to the delegate.
    let (data, dimensions) = unsafe {
        (
            photo.fileDataRepresentation(),
            photo.resolvedSettings().photoDimensions(),
        )
    };
    Ok(Still {
        data: data.ok_or(LinkFailure::Failed(0))?.to_vec(),
        width: dimensions.width.max(0) as u32,
        height: dimensions.height.max(0) as u32,
    })
}

fn failure(error: &NSError) -> LinkFailure {
    let code = AVError(error.code());
    if code == AVError::ApplicationIsNotAuthorized
        || code == AVError::ApplicationIsNotAuthorizedToUseDevice
    {
        LinkFailure::Permission
    } else if code == AVError::DeviceAlreadyUsedByAnotherSession
        || code == AVError::DeviceInUseByAnotherApplication
        || code == AVError::DeviceLockedForConfigurationByAnotherProcess
    {
        LinkFailure::Busy
    } else if code == AVError::DeviceWasDisconnected || code == AVError::DeviceNotConnected {
        LinkFailure::Missing
    } else {
        LinkFailure::Failed(error.code() as i64)
    }
}

fn video_type() -> Result<&'static AVMediaType, LinkFailure> {
    // SAFETY: a constant string exported by AVFoundation.
    unsafe { AVMediaTypeVideo }.ok_or(LinkFailure::Unavailable)
}

fn audio_type() -> Result<&'static AVMediaType, LinkFailure> {
    // SAFETY: a constant string exported by AVFoundation.
    unsafe { AVMediaTypeAudio }.ok_or(LinkFailure::Unavailable)
}

fn status(media: &AVMediaType) -> AVAuthorizationStatus {
    // SAFETY: the media type is video or audio.
    unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) }
}

fn permission_of(status: AVAuthorizationStatus) -> LinkPermission {
    match status {
        AVAuthorizationStatus::Authorized => LinkPermission::Granted,
        AVAuthorizationStatus::Denied => LinkPermission::DeclinedPermanently,
        AVAuthorizationStatus::Restricted => LinkPermission::Restricted,
        AVAuthorizationStatus::NotDetermined => LinkPermission::NotDetermined,
        _ => LinkPermission::Unavailable,
    }
}

fn declares(key: &str) -> bool {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_none()
        || bundle
            .objectForInfoDictionaryKey(&NSString::from_str(key))
            .is_some()
}

fn ask(media: Result<&AVMediaType, LinkFailure>, usage: &str) -> LinkPermission {
    let Ok(media) = media else {
        return LinkPermission::Unavailable;
    };
    let current = status(media);
    if current != AVAuthorizationStatus::NotDetermined {
        return permission_of(current);
    }
    // why: the system ends an app that asks without a usage description.
    if !declares(usage) {
        return LinkPermission::Unavailable;
    }
    let (sender, receiver) = mpsc::channel();
    let answered = RcBlock::new(move |granted: Bool| {
        let _ = sender.send(granted.as_bool());
    });
    // SAFETY: the media type is video or audio, and the block is copied by the system.
    unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &answered) };
    if MainThreadMarker::new().is_some() {
        return LinkPermission::NotDetermined;
    }
    match receiver.recv_timeout(ANSWER_WAIT) {
        Ok(true) => LinkPermission::Granted,
        Ok(false) if status(media) == AVAuthorizationStatus::Restricted => {
            LinkPermission::Restricted
        }
        Ok(false) => LinkPermission::DeclinedOnce,
        Err(_) => LinkPermission::NotDetermined,
    }
}

#[cfg(any(test, target_os = "ios"))]
const EXTERNAL: &str = "AVCaptureDeviceTypeExternal";

#[cfg(target_os = "macos")]
fn device_types() -> Retained<NSArray<AVCaptureDeviceType>> {
    // why: an iPhone used as a Mac camera is listed under these without an extra Info.plist key.
    // SAFETY: constant strings exported by AVFoundation on every macOS NSH runs on.
    let types = unsafe {
        [
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeExternal,
        ]
    };
    NSArray::from_slice(&types)
}

#[cfg(target_os = "ios")]
fn device_types() -> Retained<NSArray<AVCaptureDeviceType>> {
    // why: the external type is newer than iOS 15, so it is named by value and links no symbol.
    let external = NSString::from_str(EXTERNAL);
    // SAFETY: constant strings exported by AVFoundation on every iOS NSH runs on.
    let types = unsafe {
        [
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeBuiltInUltraWideCamera,
            AVCaptureDeviceTypeBuiltInTelephotoCamera,
            &*external,
        ]
    };
    NSArray::from_slice(&types)
}

fn discover(media: &AVMediaType) -> Retained<NSArray<AVCaptureDevice>> {
    // SAFETY: the device types are AVFoundation's own names.
    unsafe {
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &device_types(),
            Some(media),
            AVCaptureDevicePosition::Unspecified,
        )
        .devices()
    }
}

fn info(device: &AVCaptureDevice) -> CameraInfo {
    // SAFETY: reading properties of a live device.
    let (id, name, position, kind) = unsafe {
        (
            device.uniqueID().to_string(),
            device.localizedName().to_string(),
            device.position(),
            device.deviceType().to_string(),
        )
    };
    let side = match position {
        AVCaptureDevicePosition::Front => Some(CameraPosition::Front),
        AVCaptureDevicePosition::Back => Some(CameraPosition::Back),
        _ => None,
    };
    let built_in = !TURNS && kind == "AVCaptureDeviceTypeBuiltInWideAngleCamera";
    CameraInfo {
        id: CameraId(id),
        name,
        position: position_of(side, built_in, is_continuity(device)),
    }
}

#[cfg(target_os = "macos")]
fn is_continuity(device: &AVCaptureDevice) -> bool {
    // why: isContinuityCamera arrived in macOS 13, and older systems raise on an unknown selector.
    // SAFETY: the property is read only where the device answers its selector.
    device.respondsToSelector(sel!(isContinuityCamera)) && unsafe { device.isContinuityCamera() }
}

#[cfg(target_os = "ios")]
fn is_continuity(_device: &AVCaptureDevice) -> bool {
    false
}

static IN_USE: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Claim(String);

impl Claim {
    fn take(id: &str) -> Result<Self, LinkFailure> {
        let mut in_use = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
        if in_use.iter().any(|held| held == id) {
            return Err(LinkFailure::Busy);
        }
        in_use.push(id.to_owned());
        Ok(Self(id.to_owned()))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        IN_USE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|held| held != &self.0);
    }
}

fn size_of(format: &AVCaptureDeviceFormat) -> (u32, u32) {
    // SAFETY: a video device format describes video.
    let size = unsafe { CMVideoFormatDescriptionGetDimensions(&format.formatDescription()) };
    (size.width.max(0) as u32, size.height.max(0) as u32)
}

fn duration_for(format: &AVCaptureDeviceFormat, fps: u32) -> Option<CMTime> {
    // SAFETY: reading the frame rate ranges of a live format.
    let ranges = unsafe { format.videoSupportedFrameRateRanges() };
    ranges.iter().find_map(|range| {
        // SAFETY: reading a live range; the timescale is positive.
        unsafe {
            let choice = pixels::frame_duration(fps, range.minFrameRate(), range.maxFrameRate())?;
            Some(match choice {
                pixels::FrameDuration::Exact => CMTime::new(1, fps as i32),
                pixels::FrameDuration::Shortest => range.minFrameDuration(),
                pixels::FrameDuration::Longest => range.maxFrameDuration(),
            })
        }
    })
}

type Audio = (
    Retained<AVCaptureDeviceInput>,
    Retained<AVCaptureAudioDataOutput>,
    Retained<Samples>,
);

type Observer = Retained<ProtocolObject<dyn NSObjectProtocol>>;

type Chosen = Option<(Retained<AVCaptureDeviceFormat>, Option<CMTime>)>;

struct Session {
    device: Retained<AVCaptureDevice>,
    session: Retained<AVCaptureSession>,
    video: Retained<AVCaptureVideoDataOutput>,
    photo: Retained<AVCapturePhotoOutput>,
    audio: Option<Audio>,
    queue: DispatchRetained<DispatchQueue>,
    observers: Vec<Observer>,
    _samples: Retained<Samples>,
    unfinished_shots: Vec<Retained<Shot>>,
    paced: bool,
    _claim: Claim,
}

// SAFETY: capture objects may be used from any thread, and every use goes through one mutex.
unsafe impl Send for Session {}

impl Session {
    fn start(
        device: Retained<AVCaptureDevice>,
        claim: Claim,
        shared: &Arc<Shared>,
    ) -> Result<Self, LinkFailure> {
        // SAFETY: the objects are new, and an input or output is added only when the session takes it.
        unsafe {
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
                .map_err(|error| failure(&error))?;
            let session = AVCaptureSession::new();
            let video = AVCaptureVideoDataOutput::new();
            let photo = AVCapturePhotoOutput::new();
            let key: &CFString = kCVPixelBufferPixelFormatTypeKey;
            // SAFETY: CFString and NSString are toll-free bridged.
            let key: &NSString = &*(std::ptr::from_ref(key).cast::<NSString>());
            let bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
            let value: &AnyObject = &bgra;
            video.setVideoSettings(Some(&NSDictionary::from_slices(&[key], &[value])));
            video.setAlwaysDiscardsLateVideoFrames(true);
            let queue = DispatchQueue::new("dev.supernsh.camera.samples", None);
            let samples = Samples::new(Arc::clone(shared), false);
            video.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*samples)),
                Some(&queue),
            );

            session.beginConfiguration();
            let mut added = session.canAddInput(&input);
            if added {
                session.addInput(&input);
                added = session.canAddOutput(&video);
            }
            if added {
                session.addOutput(&video);
                added = session.canAddOutput(&photo);
            }
            if added {
                session.addOutput(&photo);
            }
            session.commitConfiguration();
            if !added {
                return Err(LinkFailure::Busy);
            }

            let observers = observe(&session, &device, shared);
            start_orientation();
            let opened = Self {
                device,
                session,
                video,
                photo,
                audio: None,
                queue,
                observers,
                _samples: samples,
                unfinished_shots: Vec::new(),
                paced: false,
                _claim: claim,
            };
            opened.orient(&mut shared.feed());
            opened.session.startRunning();
            if !opened.session.isRunning() {
                return Err(LinkFailure::Failed(0));
            }
            Ok(opened)
        }
    }

    fn orient(&self, feed: &mut Feed) {
        // SAFETY: a constant media type, read from an output of this session.
        let connection = video_type()
            .ok()
            .and_then(|media| unsafe { self.video.connectionWithMediaType(media) });
        if let Some(connection) = connection {
            orient(feed, &connection);
        }
    }

    fn choose(
        &self,
        resolution: Option<&Resolution>,
        fps: Option<u32>,
    ) -> Result<Chosen, LinkFailure> {
        if resolution.is_none() && fps.is_none() {
            return Ok(None);
        }
        // SAFETY: reading the formats of a live device.
        let (active, all) = unsafe { (self.device.activeFormat(), self.device.formats()) };
        let fitting = |format: &AVCaptureDeviceFormat| {
            resolution.is_none_or(|wanted| {
                let (width, height) = size_of(format);
                pixels::fits(wanted, width, height, TURNS)
            })
        };
        let mut candidates = Vec::new();
        if fitting(&active) {
            candidates.push(active);
        }
        if resolution.is_some() {
            candidates.extend(all.iter().filter(|format| fitting(format)));
        }
        candidates
            .into_iter()
            .find_map(|format| match fps {
                None => Some((format, None)),
                Some(fps) => duration_for(&format, fps).map(|duration| (format, Some(duration))),
            })
            .map(Some)
            .ok_or(LinkFailure::Format)
    }

    fn apply(
        &mut self,
        format: &AVCaptureDeviceFormat,
        duration: Option<CMTime>,
    ) -> Result<(), LinkFailure> {
        // SAFETY: the format is one of this device's, the duration is inside its ranges, and the
        // device is locked while both change.
        unsafe {
            self.device
                .lockForConfiguration()
                .map_err(|_| LinkFailure::Busy)?;
            self.session.beginConfiguration();
            self.device.setActiveFormat(format);
            if let Some(duration) = duration {
                self.device.setActiveVideoMinFrameDuration(duration);
                self.device.setActiveVideoMaxFrameDuration(duration);
                self.paced = true;
            }
            self.session.commitConfiguration();
            self.device.unlockForConfiguration();
        }
        Ok(())
    }

    fn add_audio(&mut self, shared: &Arc<Shared>) -> Result<(), LinkFailure> {
        // SAFETY: the input and output are added only when the session takes them.
        unsafe {
            let microphone = AVCaptureDevice::defaultDeviceWithMediaType(audio_type()?)
                .ok_or(LinkFailure::Missing)?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&microphone).map_err(
                |error| match failure(&error) {
                    LinkFailure::Permission => LinkFailure::AudioPermission,
                    other => other,
                },
            )?;
            let output = AVCaptureAudioDataOutput::new();
            let samples = Samples::new(Arc::clone(shared), true);
            output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*samples)),
                Some(&self.queue),
            );
            self.session.beginConfiguration();
            let mut added = self.session.canAddInput(&input);
            if added {
                self.session.addInput(&input);
                added = self.session.canAddOutput(&output);
                if added {
                    self.session.addOutput(&output);
                } else {
                    self.session.removeInput(&input);
                }
            }
            self.session.commitConfiguration();
            if !added {
                return Err(LinkFailure::Busy);
            }
            self.audio = Some((input, output, samples));
        }
        Ok(())
    }

    fn restore(&mut self, shared: &Shared) {
        shared.change(|feed| {
            feed.requested = None;
            feed.pinned = None;
        });
        // SAFETY: only what this session added or paced is undone.
        unsafe {
            if let Some((input, output, _)) = self.audio.take() {
                self.session.beginConfiguration();
                self.session.removeOutput(&output);
                self.session.removeInput(&input);
                self.session.commitConfiguration();
            }
            if self.paced && self.device.lockForConfiguration().is_ok() {
                self.device.setActiveVideoMinFrameDuration(kCMTimeInvalid);
                self.device.setActiveVideoMaxFrameDuration(kCMTimeInvalid);
                self.device.unlockForConfiguration();
                self.paced = false;
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        // SAFETY: the observers came from this center, and stopping a session is always allowed.
        unsafe {
            for observer in &self.observers {
                let observer: &ProtocolObject<dyn NSObjectProtocol> = observer;
                center.removeObserver(observer.as_ref());
            }
            self.session.stopRunning();
            self.video.setSampleBufferDelegate_queue(None, None);
        }
        stop_orientation();
    }
}

fn observe(
    session: &AVCaptureSession,
    device: &AVCaptureDevice,
    shared: &Arc<Shared>,
) -> Vec<Observer> {
    let watch = |name: &NSNotificationName, object: &AnyObject, change: fn(&mut Feed)| {
        let shared = Arc::clone(shared);
        let block = RcBlock::new(move |_: NonNull<NSNotification>| shared.change(change));
        // SAFETY: the block only touches state behind a mutex, so any posting thread is fine.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(name),
                Some(object),
                None,
                &block,
            )
        }
    };
    // SAFETY: constant names exported by AVFoundation.
    let (interrupted, resumed, failed, unplugged) = unsafe {
        (
            AVCaptureSessionWasInterruptedNotification,
            AVCaptureSessionInterruptionEndedNotification,
            AVCaptureSessionRuntimeErrorNotification,
            AVCaptureDeviceWasDisconnectedNotification,
        )
    };
    let lost = |feed: &mut Feed| {
        feed.interrupted = true;
        feed.break_recording();
    };
    vec![
        watch(interrupted, session, lost),
        watch(resumed, session, |feed| feed.interrupted = false),
        watch(failed, session, lost),
        watch(unplugged, device, |feed| {
            feed.disconnected = true;
            feed.break_recording();
        }),
    ]
}

#[cfg(target_os = "ios")]
fn start_orientation() {
    rotation::start();
}

#[cfg(target_os = "ios")]
fn stop_orientation() {
    rotation::stop();
}

#[cfg(target_os = "macos")]
fn start_orientation() {}

#[cfg(target_os = "macos")]
fn stop_orientation() {}

pub struct SystemLink {
    session: Mutex<Option<Session>>,
    shared: Arc<Shared>,
}

impl SystemLink {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(None),
            shared: Arc::default(),
        }
    }

    fn session(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take_recorder(&self) -> (Option<Mp4Writer>, bool) {
        let mut feed = self.shared.feed();
        (feed.recorder.take(), std::mem::take(&mut feed.broken))
    }

    fn record(&self, session: &mut Session, options: &RecordingOptions) -> Result<(), LinkFailure> {
        if let Some((format, duration)) =
            session.choose(options.resolution.as_ref(), options.fps)?
        {
            session.apply(&format, duration)?;
        }
        let mark = {
            let mut feed = self.shared.feed();
            feed.requested = options.orientation;
            feed.pinned = TURNS.then(|| options.orientation.unwrap_or_else(held));
            session.orient(&mut feed);
            feed.frames
        };
        if options.audio {
            session.add_audio(&self.shared)?;
        }
        let fitting = |feed: &Feed| {
            options
                .resolution
                .as_ref()
                .is_none_or(|wanted| pixels::fits(wanted, feed.width, feed.height, TURNS))
        };
        // why: frames still in flight have the old size, so wait for two new ones.
        let fresh =
            |feed: &Feed| feed.frames >= mark + 2 && feed.applied == feed.pinned && fitting(feed);
        let (width, height) = {
            let feed = self.shared.wait(START_WAIT, fresh);
            feed.stopped()?;
            if !fresh(&feed) {
                return Err(if fitting(&feed) {
                    LinkFailure::Failed(0)
                } else {
                    LinkFailure::Format
                });
            }
            (feed.width, feed.height)
        };
        let writer = Mp4Writer::new(width, height, options.audio)?;
        self.shared.change(|feed| {
            feed.broken = false;
            feed.recorder = Some(writer);
        });
        Ok(())
    }
}

impl Default for SystemLink {
    fn default() -> Self {
        Self::new()
    }
}

impl AvFoundationLink for SystemLink {
    fn for_device(self: &Arc<Self>) -> Arc<Self> {
        Arc::new(Self::new())
    }

    fn permission_probe(&self) -> LinkPermission {
        video_type().map_or(LinkPermission::Unavailable, |media| {
            permission_of(status(media))
        })
    }

    fn request_permission(&self) -> LinkPermission {
        ask(video_type(), "NSCameraUsageDescription")
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        audio_type().map_or(LinkPermission::Unavailable, |media| {
            permission_of(status(media))
        })
    }

    fn request_mic_permission(&self) -> LinkPermission {
        ask(audio_type(), "NSMicrophoneUsageDescription")
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        Ok(discover(video_type()?)
            .iter()
            .map(|device| info(&device))
            .collect())
    }

    fn open_device(&self, id: &CameraId) -> Result<(), LinkFailure> {
        let media = video_type()?;
        // SAFETY: looking a device up by id, then asking what it captures.
        let device = unsafe {
            AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(&id.0))
                .filter(|device| device.hasMediaType(media))
        }
        .ok_or(LinkFailure::Missing)?;
        match status(media) {
            AVAuthorizationStatus::Authorized => {}
            AVAuthorizationStatus::Restricted => return Err(LinkFailure::Restricted),
            _ => return Err(LinkFailure::Permission),
        }
        let claim = Claim::take(&id.0)?;
        let opened = Session::start(device, claim, &self.shared)?;
        *self.session() = Some(opened);
        Ok(())
    }

    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, LinkFailure> {
        let (mime, codec) = match options.mime {
            None | Some("image/jpeg") => ("image/jpeg", {
                // SAFETY: a constant string exported by AVFoundation.
                unsafe { AVVideoCodecTypeJPEG }
            }),
            Some("image/heif") => ("image/heif", {
                // SAFETY: a constant string exported by AVFoundation.
                unsafe { AVVideoCodecTypeHEVC }
            }),
            Some(_) => return Err(LinkFailure::Format),
        };
        // SAFETY: a constant string exported by AVFoundation.
        let (Some(codec), Some(codec_key)) = (codec, unsafe { AVVideoCodecKey }) else {
            return Err(LinkFailure::Format);
        };
        let mut guard = self.session();
        let session = guard.as_mut().ok_or(LinkFailure::Closed)?;
        let fitting = |width, height| {
            options
                .resolution
                .as_ref()
                .is_none_or(|wanted| pixels::fits(wanted, width, height, TURNS))
        };
        let (mark, recording) = {
            let feed = self.shared.feed();
            feed.stopped()?;
            let recording = feed.recorder.is_some();
            if recording && !fitting(feed.width, feed.height) {
                return Err(LinkFailure::Format);
            }
            (feed.frames, recording)
        };
        if !recording
            && let Some((format, duration)) = session.choose(options.resolution.as_ref(), None)?
        {
            session.apply(&format, duration)?;
        }
        // why: the first frames after a start are dark while exposure settles.
        let ready = |feed: &Feed| {
            feed.frames > mark && feed.frames >= SETTLE_FRAMES && fitting(feed.width, feed.height)
        };
        {
            let feed = self.shared.wait(START_WAIT, ready);
            feed.stopped()?;
            if feed.frames <= mark {
                return Err(LinkFailure::Failed(0));
            }
        }
        // SAFETY: the codec is checked against what the output offers before settings use it.
        let settings = unsafe {
            if !session
                .photo
                .availablePhotoCodecTypes()
                .containsObject(codec)
            {
                return Err(LinkFailure::Format);
            }
            let value: &AnyObject = codec;
            AVCapturePhotoSettings::photoSettingsWithFormat(Some(&NSDictionary::from_slices(
                &[codec_key],
                &[value],
            )))
        };
        let orientation = self.shared.feed().applied.unwrap_or_else(held);
        let (sender, events) = mpsc::channel();
        let shot = Shot::new(sender);
        // SAFETY: the output is in a running session, and the delegate lives until it is done.
        unsafe {
            let connection = session.photo.connectionWithMediaType(video_type()?);
            let connection = connection.ok_or(LinkFailure::Failed(0))?;
            turn_photo(&connection, orientation);
            session
                .photo
                .capturePhotoWithSettings_delegate(&settings, ProtocolObject::from_ref(&*shot));
        }
        let deadline = Instant::now() + SHOT_WAIT;
        let mut taken = None;
        let still = loop {
            match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(ShotEvent::Photo(still)) => taken = Some(still),
                Ok(ShotEvent::Done(error)) => {
                    break taken.unwrap_or(Err(error.unwrap_or(LinkFailure::Failed(0))));
                }
                Err(_) => {
                    session.unfinished_shots.push(shot);
                    break Err(LinkFailure::Failed(0));
                }
            }
        };
        let still = still.map_err(|failed| self.shared.feed().stopped().err().unwrap_or(failed))?;
        let (mut width, mut height) = (still.width, still.height);
        let upright = matches!(
            orientation,
            Orientation::PortraitUp | Orientation::PortraitDown
        );
        if TURNS && upright != (height > width) {
            std::mem::swap(&mut width, &mut height);
        }
        if !fitting(width, height) {
            return Err(LinkFailure::Format);
        }
        Ok(Photo {
            data: still.data,
            mime,
            resolution: Resolution { width, height },
            orientation,
        })
    }

    fn start_preview(&self) -> Result<(), LinkFailure> {
        if self.session().is_none() {
            return Err(LinkFailure::Closed);
        }
        let mut feed = self.shared.feed();
        if feed.disconnected {
            return Err(LinkFailure::Missing);
        }
        feed.previews += 1;
        feed.frame = None;
        Ok(())
    }

    fn next_frame(&self) -> Result<Frame, LinkFailure> {
        let mut feed = self.shared.wait(FRAME_WAIT, |feed| feed.frame.is_some());
        feed.stopped()?;
        feed.frame.take().ok_or(LinkFailure::Missing)
    }

    fn stop_preview(&self) -> Result<(), LinkFailure> {
        let mut feed = self.shared.feed();
        feed.previews = feed.previews.saturating_sub(1);
        if feed.previews == 0 {
            feed.frame = None;
        }
        Ok(())
    }

    fn start_recording(&self, options: &RecordingOptions) -> Result<(), LinkFailure> {
        if !matches!(options.mime, None | Some("video/mp4")) {
            return Err(LinkFailure::Format);
        }
        if !TURNS && options.orientation.is_some_and(|wanted| wanted != held()) {
            return Err(LinkFailure::Orientation);
        }
        let mut guard = self.session();
        let session = guard.as_mut().ok_or(LinkFailure::Closed)?;
        self.shared.feed().stopped()?;
        let started = self.record(session, options);
        if started.is_err() {
            session.restore(&self.shared);
        }
        started
    }

    fn recording_orientation(&self) -> Orientation {
        self.shared.feed().requested.unwrap_or_else(held)
    }

    fn stop_recording(&self) -> Result<Recording, LinkFailure> {
        let mut guard = self.session();
        drop(self.shared.wait(START_WAIT, |feed| {
            feed.broken
                || feed
                    .recorder
                    .as_ref()
                    .is_none_or(|recorder| recorder.frames() > 0)
        }));
        let (writer, broken) = self.take_recorder();
        if let Some(session) = guard.as_mut() {
            session.restore(&self.shared);
        }
        drop(guard);
        let writer = writer.ok_or(LinkFailure::Interrupted)?;
        if broken {
            return Err(LinkFailure::Interrupted);
        }
        let (width, height) = writer.size();
        Ok(Recording {
            data: writer.finish()?,
            mime: "video/mp4",
            resolution: Resolution { width, height },
        })
    }

    fn cancel_recording(&self) -> Result<(), LinkFailure> {
        let mut guard = self.session();
        let (writer, _) = self.take_recorder();
        if let Some(session) = guard.as_mut() {
            session.restore(&self.shared);
        }
        drop(writer);
        Ok(())
    }

    fn close_device(&self) -> Result<(), LinkFailure> {
        let session = self.session().take();
        self.shared.change(|feed| {
            feed.closed = true;
            feed.broken = true;
            feed.recorder = None;
            feed.frame = None;
        });
        drop(session);
        Ok(())
    }
}

#[cfg(target_os = "ios")]
fn turn_photo(connection: &AVCaptureConnection, orientation: Orientation) {
    rotation::apply(connection, orientation);
}

#[cfg(target_os = "macos")]
fn turn_photo(_connection: &AVCaptureConnection, _orientation: Orientation) {}

#[cfg(test)]
mod tests {
    use objc2_core_foundation::CFRetained;
    use objc2_core_video::CVPixelBufferCreate;

    use super::*;
    use crate::{Camera, ErrorKind, platform::apple::AppleBackend};

    #[test]
    fn the_system_lists_cameras_and_reports_permission_without_asking() {
        let camera = Camera::with_backend(Arc::new(AppleBackend::system()));
        camera
            .devices()
            .expect("the list resolves, even when empty");
        camera.permission().expect("the status resolves");
    }

    #[test]
    fn an_id_no_camera_has_is_not_available() {
        let camera = Camera::new();
        let error = camera
            .open(&CameraId("no-such-camera".to_owned()))
            .err()
            .expect("nothing to open");
        assert_eq!(error.kind(), ErrorKind::NotAvailable);
    }

    #[test]
    fn a_link_that_never_opened_has_no_camera_to_use() {
        let link = SystemLink::new();
        assert_eq!(link.start_preview(), Err(LinkFailure::Closed));
        assert_eq!(
            link.start_recording(&RecordingOptions::default()),
            Err(LinkFailure::Closed)
        );
        assert_eq!(
            link.capture_photo(&PhotoOptions::default()),
            Err(LinkFailure::Closed)
        );
        assert_eq!(link.close_device(), Ok(()));
    }

    #[test]
    fn the_delegates_register_with_their_protocols() {
        let shared = Arc::new(Shared::default());
        drop(Samples::new(shared, false));
        drop(Shot::new(mpsc::channel().0));
    }

    #[test]
    fn a_padded_bgra_pixel_buffer_becomes_tightly_packed_rgba() {
        let mut made: *mut CVPixelBuffer = std::ptr::null_mut();
        // SAFETY: the out pointer is a live local, checked before use.
        let buffer = unsafe {
            let status = CVPixelBufferCreate(
                None,
                6,
                2,
                kCVPixelFormatType_32BGRA,
                None,
                NonNull::from(&mut made),
            );
            assert_eq!(status, kCVReturnSuccess);
            CFRetained::from_raw(NonNull::new(made).expect("a pixel buffer"))
        };
        // SAFETY: the buffer is locked while its second row is written.
        unsafe {
            let flags = CVPixelBufferLockFlags::empty();
            assert_eq!(
                CVPixelBufferLockBaseAddress(&buffer, flags),
                kCVReturnSuccess
            );
            let base = CVPixelBufferGetBaseAddress(&buffer).cast::<u8>();
            let second = base.add(CVPixelBufferGetBytesPerRow(&buffer));
            second.copy_from_nonoverlapping([1, 2, 3, 4].as_ptr(), 4);
            CVPixelBufferUnlockBaseAddress(&buffer, flags);
        }
        let data = rgba(&buffer).expect("a BGRA buffer converts");
        assert_eq!(data.len(), 6 * 2 * 4);
        assert_eq!(&data[6 * 4..6 * 4 + 4], &[3, 2, 1, 4]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_external_camera_type_is_named_as_the_system_names_it() {
        // SAFETY: a constant string exported by AVFoundation.
        let system = unsafe { AVCaptureDeviceTypeExternal };
        assert_eq!(system.to_string(), EXTERNAL);
    }

    #[test]
    fn a_camera_is_claimed_once_until_it_is_released() {
        let held = Claim::take("claimed").expect("free");
        assert_eq!(Claim::take("claimed").err(), Some(LinkFailure::Busy));
        drop(held);
        Claim::take("claimed").expect("free again");
    }
}
