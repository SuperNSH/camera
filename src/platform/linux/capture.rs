use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use gstreamer::{self as gst, glib, prelude::*};
use gstreamer_app as gst_app;
use gstreamer_video::{self as gst_video, prelude::*};

use super::{
    LinkFailure, LinkPermission, LinuxLink,
    modes::{self, Media, Mode, Offer, Rate, Rates, Span},
    record::{self, Feed, Recorder},
};
use crate::options::{
    CameraId, CameraInfo, CameraPosition, Frame, Orientation, Photo, PhotoOptions, Recording,
    RecordingOptions, Resolution,
};

const FIRST_PREVIEW_FRAME: Duration = Duration::from_secs(1);
const FRESH_FRAME: Duration = Duration::from_secs(5);
pub(super) const STALLED: Duration = Duration::from_secs(3);
// why: most webcams deliver dark frames until auto exposure has run for a few of them.
const WARM_UP_FRAMES: u64 = 4;

pub(super) struct Monitor<T> {
    state: Mutex<T>,
    changed: Condvar,
}

impl<T> Monitor<T> {
    pub(super) fn new(state: T) -> Self {
        Self {
            state: Mutex::new(state),
            changed: Condvar::new(),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, T> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn update<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        let answer = change(&mut self.lock());
        self.changed.notify_all();
        answer
    }

    pub(super) fn wait_for<R>(
        &self,
        timeout: Duration,
        mut ready: impl FnMut(&T) -> Option<R>,
    ) -> Option<R> {
        let deadline = Instant::now() + timeout;
        let mut state = self.lock();
        loop {
            if let Some(answer) = ready(&state) {
                return Some(answer);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

pub(super) struct Frames {
    pub(super) sample: Option<gst::Sample>,
    pub(super) count: u64,
    pub(super) seen: Instant,
    pub(super) failure: Option<LinkFailure>,
    pub(super) closed: bool,
    pub(super) feed: Option<Arc<Feed>>,
}

pub(super) type Shared = Monitor<Frames>;

struct Running {
    pipeline: gst::Pipeline,
    mode: Mode,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

pub struct GstDevice {
    path: String,
    offers: Vec<Offer>,
    shared: Arc<Shared>,
    camera: Mutex<Option<Running>>,
}

impl Drop for GstDevice {
    fn drop(&mut self) {
        self.close();
    }
}

impl GstDevice {
    fn camera(&self) -> MutexGuard<'_, Option<Running>> {
        self.camera.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        let running = self.camera().take();
        drop(running);
        self.shared.update(|frames| {
            frames.closed = true;
            frames.sample = None;
        });
    }

    fn start(&self, mode: Mode) -> Result<Running, LinkFailure> {
        self.shared.update(|frames| {
            frames.sample = None;
            frames.count = 0;
            frames.failure = None;
        });
        let running = Running {
            pipeline: pipeline(&self.path, &mode, &self.shared)?,
            mode,
        };
        if running.pipeline.set_state(gst::State::Playing).is_err() {
            return Err(self.shared.lock().failure.unwrap_or(LinkFailure::Failed));
        }
        self.fresh(0)?;
        Ok(running)
    }

    fn switch(&self, camera: &mut Option<Running>, mode: Mode) -> Result<(), LinkFailure> {
        let previous = camera.take().map(|running| running.mode.clone());
        match self.start(mode) {
            Ok(running) => {
                *camera = Some(running);
                Ok(())
            }
            Err(failure) => {
                *camera = previous.and_then(|mode| self.start(mode).ok());
                Err(failure)
            }
        }
    }

    fn fresh(&self, after: u64) -> Result<gst::Sample, LinkFailure> {
        self.shared
            .wait_for(FRESH_FRAME, |frames| {
                if let Some(failure) = frames.failure {
                    return Some(Err(failure));
                }
                if frames.closed {
                    return Some(Err(LinkFailure::Missing));
                }
                let warm = frames.count >= WARM_UP_FRAMES && frames.count > after;
                frames.sample.clone().filter(|_| warm).map(Ok)
            })
            .unwrap_or_else(|| {
                Err(if Path::new(&self.path).exists() {
                    LinkFailure::Failed
                } else {
                    LinkFailure::Missing
                })
            })
    }
}

fn pipeline(path: &str, mode: &Mode, shared: &Arc<Shared>) -> Result<gst::Pipeline, LinkFailure> {
    let decode = match mode.media {
        Media::Jpeg => "jpegdec !",
        Media::Raw(_) => "",
    };
    let pipeline = launch(&format!(
        "v4l2src name=source ! capsfilter name=filter ! {decode} videoconvert ! \
         video/x-raw,format=RGBA ! appsink name=sink sync=false max-buffers=1 drop=true"
    ))?;
    element(&pipeline, "source")?.set_property("device", path);
    element(&pipeline, "filter")?.set_property("caps", mode_caps(mode));

    let sink = element(&pipeline, "sink")?
        .downcast::<gst_app::AppSink>()
        .map_err(|_| LinkFailure::Unavailable)?;
    let latest = Arc::clone(shared);
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                let feed = latest.update(|frames| {
                    frames.sample = Some(sample.clone());
                    frames.count += 1;
                    frames.seen = Instant::now();
                    frames.feed.clone()
                });
                if let Some(feed) = feed {
                    feed.push(&sample);
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );

    let failed = Arc::clone(shared);
    let node = path.to_owned();
    watch(&pipeline, move |message| {
        let failure = match message {
            gst::MessageView::Error(error) => classify(&error.error(), Path::new(&node)),
            gst::MessageView::Eos(_) => LinkFailure::Missing,
            _ => return,
        };
        failed.update(|frames| {
            frames.failure.get_or_insert(failure);
        });
    })?;
    Ok(pipeline)
}

fn mode_caps(mode: &Mode) -> gst::Caps {
    let mut caps = match &mode.media {
        Media::Jpeg => gst::Caps::builder("image/jpeg"),
        Media::Raw(format) => gst::Caps::builder("video/x-raw").field("format", format.as_str()),
    }
    .field("width", signed(mode.resolution.width))
    .field("height", signed(mode.resolution.height));
    if let Some(rate) = mode.rate {
        caps = caps.field(
            "framerate",
            gst::Fraction::new(signed(rate.num), signed(rate.den)),
        );
    }
    caps.build()
}

fn signed(value: u32) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

pub(super) fn launch(description: &str) -> Result<gst::Pipeline, LinkFailure> {
    gst::parse::launch(description)
        .map_err(|_| LinkFailure::Unavailable)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| LinkFailure::Unavailable)
}

pub(super) fn element(pipeline: &gst::Pipeline, name: &str) -> Result<gst::Element, LinkFailure> {
    pipeline.by_name(name).ok_or(LinkFailure::Unavailable)
}

pub(super) fn watch(
    pipeline: &gst::Pipeline,
    seen: impl Fn(gst::MessageView<'_>) + Send + Sync + 'static,
) -> Result<(), LinkFailure> {
    let bus = pipeline.bus().ok_or(LinkFailure::Unavailable)?;
    bus.set_sync_handler(move |_, message| {
        seen(message.view());
        gst::BusSyncReply::Drop
    });
    Ok(())
}

pub(super) fn installed(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some()
}

fn classify(error: &glib::Error, node: &Path) -> LinkFailure {
    if access(node) == Access::Gone {
        return LinkFailure::Missing;
    }
    match error.kind::<gst::ResourceError>() {
        Some(gst::ResourceError::Busy) => LinkFailure::Busy,
        Some(gst::ResourceError::NotFound) => LinkFailure::Missing,
        Some(gst::ResourceError::NotAuthorized) => LinkFailure::Denied,
        Some(
            gst::ResourceError::OpenRead
            | gst::ResourceError::OpenWrite
            | gst::ResourceError::OpenReadWrite,
        ) if access(node) == Access::Refused => LinkFailure::Denied,
        Some(gst::ResourceError::Settings) => LinkFailure::Format,
        _ => LinkFailure::Failed,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Open,
    Refused,
    Gone,
    Other,
}

const ENXIO: i32 = 6;
const ENODEV: i32 = 19;

fn access(node: &Path) -> Access {
    match OpenOptions::new().read(true).write(true).open(node) {
        Ok(_) => Access::Open,
        Err(error) => refusal(&error),
    }
}

fn refusal(error: &io::Error) -> Access {
    match error.raw_os_error() {
        Some(ENXIO | ENODEV) => Access::Gone,
        _ if error.kind() == io::ErrorKind::NotFound => Access::Gone,
        _ if error.kind() == io::ErrorKind::PermissionDenied => Access::Refused,
        _ => Access::Other,
    }
}

fn node_number(path: &Path) -> Option<u32> {
    path.file_name()?
        .to_str()?
        .strip_prefix("video")?
        .parse()
        .ok()
}

fn video_nodes() -> Vec<PathBuf> {
    fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| node_number(path).is_some())
        .collect()
}

fn verdict(nodes: &[Access]) -> LinkPermission {
    if !nodes.contains(&Access::Open) && nodes.contains(&Access::Refused) {
        LinkPermission::DeclinedPermanently
    } else {
        LinkPermission::Granted
    }
}

fn permission() -> LinkPermission {
    let nodes: Vec<Access> = video_nodes().iter().map(|node| access(node)).collect();
    verdict(&nodes)
}

struct Found {
    info: CameraInfo,
    offers: Vec<Offer>,
}

fn discover() -> Result<Vec<Found>, LinkFailure> {
    gst::init().map_err(|_| LinkFailure::Unavailable)?;
    let needed = ["v4l2src", "videoconvert", "appsink"];
    if !needed.into_iter().all(installed) {
        return Err(LinkFailure::Unavailable);
    }
    let provider = gst::DeviceProviderFactory::find("v4l2deviceprovider")
        .and_then(|factory| factory.get())
        .ok_or(LinkFailure::Unavailable)?;
    let mut found: Vec<Found> = provider
        .devices()
        .iter()
        .filter_map(|device| {
            let path = device.properties()?.get::<String>("device.path").ok()?;
            Some(Found {
                info: CameraInfo {
                    id: CameraId(path),
                    name: device.display_name().to_string(),
                    position: CameraPosition::External,
                },
                offers: device.caps().map(|caps| offers(&caps)).unwrap_or_default(),
            })
        })
        .collect();
    found.sort_by_key(|found| node_number(Path::new(&found.info.id.0)));
    Ok(found)
}

fn offers(caps: &gst::Caps) -> Vec<Offer> {
    let mut offers = Vec::new();
    for (structure, features) in caps.iter_with_features() {
        if features.contains("memory:DMABuf") {
            continue;
        }
        let medias: Vec<Media> = match structure.name().as_str() {
            "image/jpeg" => vec![Media::Jpeg],
            "video/x-raw" => structure
                .value("format")
                .map(|value| formats(value))
                .unwrap_or_default(),
            _ => continue,
        };
        let spans = |field: &str| {
            structure
                .value(field)
                .map(|value| spans(value))
                .unwrap_or_default()
        };
        let rates = structure
            .value("framerate")
            .map(|value| rates(value))
            .unwrap_or_else(|_| Rates::List(Vec::new()));
        for media in &medias {
            for &width in &spans("width") {
                for &height in &spans("height") {
                    offers.push(Offer {
                        media: media.clone(),
                        width,
                        height,
                        rates: rates.clone(),
                    });
                }
            }
        }
    }
    offers
}

fn formats(value: &glib::Value) -> Vec<Media> {
    if let Ok(list) = value.get::<gst::List>() {
        return list.as_slice().iter().flat_map(|v| formats(v)).collect();
    }
    value
        .get::<String>()
        .ok()
        .filter(|format| format != "DMA_DRM")
        .map(Media::Raw)
        .into_iter()
        .collect()
}

fn spans(value: &glib::Value) -> Vec<Span> {
    let unsigned = |value: i32| u32::try_from(value).unwrap_or(0);
    if let Ok(size) = value.get::<i32>() {
        return vec![Span::fixed(unsigned(size))];
    }
    if let Ok(range) = value.get::<gst::IntRange<i32>>() {
        return vec![Span {
            min: unsigned(range.min()),
            max: unsigned(range.max()),
            step: unsigned(range.step()),
        }];
    }
    value
        .get::<gst::List>()
        .map(|list| list.as_slice().iter().flat_map(|v| spans(v)).collect())
        .unwrap_or_default()
}

fn rate(fraction: gst::Fraction) -> Rate {
    Rate {
        num: u32::try_from(fraction.numer()).unwrap_or(0),
        den: u32::try_from(fraction.denom()).unwrap_or(1),
    }
}

fn rates(value: &glib::Value) -> Rates {
    if let Ok(range) = value.get::<gst::FractionRange>() {
        return Rates::Range(rate(range.min()), rate(range.max()));
    }
    let listed = match value.get::<gst::List>() {
        Ok(list) => list
            .as_slice()
            .iter()
            .filter_map(|v| v.get::<gst::Fraction>().ok())
            .collect(),
        Err(_) => value
            .get::<gst::Fraction>()
            .ok()
            .into_iter()
            .collect::<Vec<_>>(),
    };
    Rates::List(
        listed
            .into_iter()
            .map(rate)
            .filter(|rate| rate.num > 0)
            .collect(),
    )
}

fn packed_rgba(sample: &gst::Sample) -> Option<(Vec<u8>, Resolution)> {
    let info = gst_video::VideoInfo::from_caps(sample.caps()?).ok()?;
    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let resolution = Resolution {
        width: info.width(),
        height: info.height(),
    };
    let row = usize::try_from(resolution.width).ok()? * 4;
    let rows = usize::try_from(resolution.height).ok()?;
    let stride = usize::try_from(*frame.plane_stride().first()?).ok()?;
    let mut data = Vec::with_capacity(row * rows);
    for line in frame.plane_data(0).ok()?.chunks(stride).take(rows) {
        data.extend_from_slice(line.get(..row)?);
    }
    (data.len() == row * rows).then_some((data, resolution))
}

fn jpeg(sample: &gst::Sample) -> Result<Photo, LinkFailure> {
    if !installed("jpegenc") {
        return Err(LinkFailure::Unavailable);
    }
    let encoded = gst_video::convert_sample(
        sample,
        &gst::Caps::builder("image/jpeg").build(),
        Some(gst::ClockTime::from_seconds(5)),
    )
    .map_err(|_| LinkFailure::Failed)?;
    let size = encoded
        .caps()
        .and_then(|caps| caps.structure(0))
        .and_then(|structure| {
            Some(Resolution {
                width: u32::try_from(structure.get::<i32>("width").ok()?).ok()?,
                height: u32::try_from(structure.get::<i32>("height").ok()?).ok()?,
            })
        })
        .ok_or(LinkFailure::Failed)?;
    let data = encoded
        .buffer()
        .and_then(|buffer| buffer.map_readable().ok().map(|map| map.to_vec()))
        .ok_or(LinkFailure::Failed)?;
    Ok(Photo {
        data,
        mime: "image/jpeg",
        resolution: size,
        orientation: Orientation::LandscapeLeft,
    })
}

pub struct GstLink;

impl LinuxLink for GstLink {
    type Device = GstDevice;
    type Recorder = Recorder;

    fn permission_probe(&self) -> LinkPermission {
        permission()
    }

    fn request_permission(&self) -> LinkPermission {
        permission()
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        LinkPermission::Granted
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        let found = discover()?;
        if found.is_empty() && permission() == LinkPermission::DeclinedPermanently {
            return Err(LinkFailure::Denied);
        }
        Ok(found.into_iter().map(|found| found.info).collect())
    }

    fn open_device(&self, id: &CameraId) -> Result<GstDevice, LinkFailure> {
        let Some(found) = discover()?.into_iter().find(|found| found.info.id == *id) else {
            let node = Path::new(&id.0);
            let refused =
                video_nodes().iter().any(|found| found == node) && access(node) == Access::Refused;
            return Err(if refused {
                LinkFailure::Denied
            } else {
                LinkFailure::Missing
            });
        };
        let mode = modes::choose(&found.offers, None, None).ok_or(LinkFailure::Format)?;
        let device = GstDevice {
            path: id.0.clone(),
            offers: found.offers,
            shared: Arc::new(Monitor::new(Frames {
                sample: None,
                count: 0,
                seen: Instant::now(),
                failure: None,
                closed: false,
                feed: None,
            })),
            camera: Mutex::new(None),
        };
        let running = device.start(mode)?;
        *device.camera() = Some(running);
        Ok(device)
    }

    fn capture_photo(
        &self,
        device: &GstDevice,
        options: &PhotoOptions,
    ) -> Result<Photo, LinkFailure> {
        if options.mime.is_some_and(|mime| mime != "image/jpeg") {
            return Err(LinkFailure::Format);
        }
        let mut camera = device.camera();
        let running = camera.as_ref().ok_or(LinkFailure::Missing)?;
        if let Some(wanted) = &options.resolution
            && *wanted != running.mode.resolution
        {
            if device.shared.lock().feed.is_some() {
                return Err(LinkFailure::Format);
            }
            let mode =
                modes::choose(&device.offers, Some(wanted), None).ok_or(LinkFailure::Format)?;
            device.switch(&mut camera, mode)?;
        }
        let after = device.shared.lock().count;
        jpeg(&device.fresh(after)?)
    }

    fn start_preview(&self, device: &GstDevice) -> Result<(), LinkFailure> {
        if device.camera().is_none() {
            return Err(LinkFailure::Missing);
        }
        device.shared.lock().failure.map_or(Ok(()), Err)
    }

    fn next_frame(&self, device: &GstDevice) -> Result<Frame, LinkFailure> {
        let sample = device
            .shared
            .wait_for(FIRST_PREVIEW_FRAME, |frames| {
                if let Some(failure) = frames.failure {
                    return Some(Err(failure));
                }
                if frames.closed || (frames.sample.is_some() && frames.seen.elapsed() > STALLED) {
                    return Some(Err(LinkFailure::Missing));
                }
                frames.sample.clone().map(Ok)
            })
            .unwrap_or(Err(LinkFailure::Missing))?;
        let (data, resolution) = packed_rgba(&sample).ok_or(LinkFailure::Failed)?;
        Ok(Frame {
            data,
            resolution,
            orientation: Orientation::LandscapeLeft,
        })
    }

    fn start_recording(
        &self,
        device: &GstDevice,
        options: &RecordingOptions,
    ) -> Result<Recorder, LinkFailure> {
        record::check(options)?;
        let mut camera = device.camera();
        let running = camera.as_ref().ok_or(LinkFailure::Missing)?;
        let current = running.mode.resolution.clone();
        let resized = options
            .resolution
            .as_ref()
            .is_some_and(|wanted| *wanted != current);
        let repaced = options
            .fps
            .is_some_and(|fps| running.mode.rate.map(Rate::per_second) != Some(fps));
        if resized || repaced {
            let mode = match &options.resolution {
                Some(wanted) => modes::choose(&device.offers, Some(wanted), options.fps),
                None => modes::choose(&device.offers, Some(&current), options.fps)
                    .or_else(|| modes::choose(&device.offers, None, options.fps)),
            }
            .ok_or(LinkFailure::Format)?;
            device.switch(&mut camera, mode)?;
        }
        let running = camera.as_ref().ok_or(LinkFailure::Missing)?;
        let sample = device.fresh(0)?;
        record::start(
            &device.shared,
            &device.path,
            &running.mode,
            &sample,
            options,
        )
    }

    fn recording_orientation(&self, _recorder: &Recorder) -> Orientation {
        Orientation::LandscapeLeft
    }

    fn stop_recording(&self, recorder: &Recorder) -> Result<Recording, LinkFailure> {
        recorder.stop()
    }

    fn cancel_recording(&self, recorder: &Recorder) -> Result<(), LinkFailure> {
        recorder.cancel();
        Ok(())
    }

    fn close_device(&self, device: &GstDevice) -> Result<(), LinkFailure> {
        device.close();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(kind: gst::ResourceError, node: &str) -> LinkFailure {
        classify(&glib::Error::new(kind, "scripted"), Path::new(node))
    }

    #[test]
    fn element_errors_map_to_the_link_failures() {
        let present = "/dev/null";
        assert_eq!(
            failure(gst::ResourceError::Busy, present),
            LinkFailure::Busy
        );
        assert_eq!(
            failure(gst::ResourceError::NotFound, present),
            LinkFailure::Missing
        );
        assert_eq!(
            failure(gst::ResourceError::NotAuthorized, present),
            LinkFailure::Denied
        );
        assert_eq!(
            failure(gst::ResourceError::Settings, present),
            LinkFailure::Format
        );
        assert_eq!(
            failure(gst::ResourceError::Read, present),
            LinkFailure::Failed
        );
    }

    #[test]
    fn any_error_from_an_unplugged_camera_is_missing() {
        assert_eq!(
            failure(gst::ResourceError::Read, "/dev/nsh-camera-unplugged"),
            LinkFailure::Missing
        );
    }

    #[test]
    fn a_node_that_is_gone_is_told_apart_from_a_refused_one() {
        let of = |code: i32| refusal(&io::Error::from_raw_os_error(code));
        assert_eq!(of(ENODEV), Access::Gone);
        assert_eq!(of(ENXIO), Access::Gone);
        assert_eq!(of(2), Access::Gone);
        assert_eq!(of(13), Access::Refused);
        assert_eq!(of(16), Access::Other);
    }

    #[test]
    fn permission_is_denied_only_when_every_camera_node_refuses() {
        assert_eq!(verdict(&[]), LinkPermission::Granted);
        assert_eq!(
            verdict(&[Access::Refused, Access::Open]),
            LinkPermission::Granted
        );
        assert_eq!(verdict(&[Access::Other]), LinkPermission::Granted);
        assert_eq!(
            verdict(&[Access::Refused, Access::Other]),
            LinkPermission::DeclinedPermanently
        );
    }

    #[test]
    fn only_video_nodes_are_numbered() {
        assert_eq!(node_number(Path::new("/dev/video12")), Some(12));
        assert_eq!(node_number(Path::new("/dev/videodev")), None);
        assert_eq!(node_number(Path::new("/dev/null")), None);
    }

    #[test]
    fn device_caps_become_offers() {
        gst::init().expect("GStreamer starts");
        let caps: gst::Caps = "video/x-raw, format=YUY2, width=640, height=480, \
             framerate={ 30/1, 15/1 }; image/jpeg, width=[ 160, 1920, 16 ], height=720, \
             framerate=[ 1/1, 60/1 ]; video/x-h264, width=640, height=480"
            .parse()
            .expect("caps parse");
        let found = offers(&caps);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].media, Media::Raw("YUY2".to_owned()));
        assert_eq!(found[0].width, Span::fixed(640));
        assert_eq!(
            found[0].rates,
            Rates::List(vec![Rate { num: 30, den: 1 }, Rate { num: 15, den: 1 }])
        );
        assert_eq!(found[1].media, Media::Jpeg);
        assert_eq!(
            found[1].width,
            Span {
                min: 160,
                max: 1920,
                step: 16
            }
        );
        assert_eq!(
            found[1].rates,
            Rates::Range(Rate { num: 1, den: 1 }, Rate { num: 60, den: 1 })
        );
    }
}
