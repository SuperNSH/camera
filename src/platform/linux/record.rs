use std::{
    fs::{self, DirBuilder},
    io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gstreamer::{self as gst, prelude::*};
use gstreamer_app as gst_app;

use super::{
    LinkFailure,
    capture::{Monitor, STALLED, Shared, element, installed, launch, watch},
    modes::{Mode, Rate},
};
use crate::options::{Orientation, Recording, RecordingOptions, Resolution};

const STARTED: Duration = Duration::from_secs(8);
const FINISHED: Duration = Duration::from_secs(10);
const HEARD: Duration = Duration::from_secs(3);
const MICROPHONES: [&str; 2] = ["pulsesrc", "alsasrc"];
const AAC_ENCODERS: [&str; 3] = ["avenc_aac", "voaacenc", "fdkaacenc"];

#[derive(Debug, Clone, Copy)]
struct H264 {
    element: &'static str,
    pixels: &'static str,
}

const H264_ENCODERS: [H264; 6] = [
    H264 {
        element: "x264enc",
        pixels: "I420",
    },
    H264 {
        element: "openh264enc",
        pixels: "I420",
    },
    H264 {
        element: "vah264enc",
        pixels: "NV12",
    },
    H264 {
        element: "vah264lpenc",
        pixels: "NV12",
    },
    H264 {
        element: "vaapih264enc",
        pixels: "NV12",
    },
    H264 {
        element: "v4l2h264enc",
        pixels: "NV12",
    },
];

// why: an audio clock advances in steps, and h264parse drops the PTS of a frame that repeats one.
fn stamp(last: Option<gst::ClockTime>, now: gst::ClockTime) -> gst::ClockTime {
    last.map_or(now, |last| now.max(last + gst::ClockTime::MSECOND))
}

pub(super) struct Feed {
    source: gst_app::AppSrc,
    last: Mutex<Option<gst::ClockTime>>,
}

impl Feed {
    pub(super) fn push(&self, sample: &gst::Sample) {
        let (Some(buffer), Some(now)) = (sample.buffer(), self.source.current_running_time())
        else {
            return;
        };
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let time = stamp(*last, now);
        *last = Some(time);
        let mut buffer = buffer.copy();
        {
            let buffer = buffer.make_mut();
            buffer.set_pts(time);
            buffer.set_dts(None);
            buffer.set_duration(None);
        }
        let _ = self.source.push_buffer(buffer);
    }
}

#[derive(Default)]
struct Progress {
    picture: bool,
    sound: bool,
    finished: bool,
    failure: Option<LinkFailure>,
}

struct Folder {
    path: PathBuf,
}

impl Folder {
    fn new() -> io::Result<Self> {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "nsh-camera-{}-{time}-{}",
            std::process::id(),
            MADE.fetch_add(1, Ordering::Relaxed)
        ));
        DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path })
    }

    fn file(&self) -> PathBuf {
        self.path.join("recording.mp4")
    }

    fn remove(&self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        self.remove();
    }
}

pub struct Recorder {
    pipeline: gst::Pipeline,
    feed: Arc<Feed>,
    microphone: Option<gst::Element>,
    progress: Arc<Monitor<Progress>>,
    camera: Arc<Shared>,
    node: String,
    folder: Folder,
    resolution: Resolution,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.end();
    }
}

impl Recorder {
    fn detach(&self) {
        self.camera.update(|frames| {
            if frames
                .feed
                .as_ref()
                .is_some_and(|feed| Arc::ptr_eq(feed, &self.feed))
            {
                frames.feed = None;
            }
        });
    }

    fn end(&self) {
        self.detach();
        let _ = self.pipeline.set_state(gst::State::Null);
    }

    pub(super) fn cancel(&self) {
        self.end();
        self.folder.remove();
    }

    pub(super) fn stop(&self) -> Result<Recording, LinkFailure> {
        let answer = self.finish();
        self.cancel();
        answer
    }

    fn finish(&self) -> Result<Recording, LinkFailure> {
        self.detach();
        let delivering = {
            let frames = self.camera.lock();
            !frames.closed && frames.failure.is_none() && frames.seen.elapsed() <= STALLED
        };
        if !delivering || !Path::new(&self.node).exists() {
            return Err(LinkFailure::Interrupted);
        }
        if let Some(failure) = self.progress.lock().failure {
            return Err(failure);
        }
        self.feed
            .source
            .end_of_stream()
            .map_err(|_| LinkFailure::Failed)?;
        if let Some(microphone) = &self.microphone {
            microphone.send_event(gst::event::Eos::new());
        }
        self.progress
            .wait_for(FINISHED, |progress| match progress.failure {
                Some(failure) => Some(Err(failure)),
                None => progress.finished.then_some(Ok(())),
            })
            .unwrap_or(Err(LinkFailure::Failed))?;
        let _ = self.pipeline.set_state(gst::State::Null);
        let data = fs::read(self.folder.file()).map_err(|_| LinkFailure::Failed)?;
        if data.is_empty() {
            return Err(LinkFailure::Failed);
        }
        Ok(Recording {
            data,
            mime: "video/mp4",
            resolution: self.resolution.clone(),
        })
    }
}

fn video_encoders() -> Vec<H264> {
    H264_ENCODERS
        .into_iter()
        .filter(|encoder| installed(encoder.element))
        .collect()
}

fn audio_encoder() -> Option<&'static str> {
    AAC_ENCODERS.into_iter().find(|encoder| installed(encoder))
}

pub(super) fn check(options: &RecordingOptions) -> Result<(), LinkFailure> {
    if options.mime.is_some_and(|mime| mime != "video/mp4") {
        return Err(LinkFailure::Format);
    }
    if options
        .orientation
        .is_some_and(|orientation| orientation != Orientation::PortraitUp)
    {
        return Err(LinkFailure::Orientation);
    }
    let needed = ["appsrc", "videoconvert", "h264parse", "mp4mux", "filesink"];
    if !needed.into_iter().all(installed) {
        return Err(LinkFailure::Unavailable);
    }
    if video_encoders().is_empty() || (options.audio && audio_encoder().is_none()) {
        return Err(LinkFailure::Format);
    }
    Ok(())
}

fn microphone() -> Result<&'static str, LinkFailure> {
    let mut refused = false;
    for name in MICROPHONES.into_iter().filter(|name| installed(name)) {
        match listen(name) {
            Ok(()) => return Ok(name),
            Err(failure) => refused |= failure == LinkFailure::AudioPermission,
        }
    }
    Err(if refused {
        LinkFailure::AudioPermission
    } else {
        LinkFailure::Unavailable
    })
}

fn listen(name: &str) -> Result<(), LinkFailure> {
    let pipeline = launch(&format!("{name} name=microphone ! fakesink sync=false"))?;
    let progress = Arc::new(Monitor::new(Progress::default()));
    let failed = Arc::clone(&progress);
    watch(&pipeline, move |message| {
        if let gst::MessageView::Error(error) = message {
            let failure = match error.error().kind::<gst::ResourceError>() {
                Some(gst::ResourceError::NotAuthorized) => LinkFailure::AudioPermission,
                _ => LinkFailure::Unavailable,
            };
            failed.update(|progress| {
                progress.failure.get_or_insert(failure);
            });
        }
    })?;
    first_buffer(&element(&pipeline, "microphone")?, &progress, |progress| {
        progress.sound = true;
    })?;
    let heard = match pipeline.set_state(gst::State::Playing) {
        Ok(_) => progress.wait_for(HEARD, |progress| match progress.failure {
            Some(failure) => Some(Err(failure)),
            None => progress.sound.then_some(Ok(())),
        }),
        Err(_) => progress.lock().failure.map(Err),
    };
    let _ = pipeline.set_state(gst::State::Null);
    heard.unwrap_or(Err(LinkFailure::Unavailable))
}

fn first_buffer(
    element: &gst::Element,
    progress: &Arc<Monitor<Progress>>,
    mark: fn(&mut Progress),
) -> Result<(), LinkFailure> {
    let pad = element.static_pad("src").ok_or(LinkFailure::Unavailable)?;
    let progress = Arc::clone(progress);
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
        progress.update(mark);
        gst::PadProbeReturn::Remove
    });
    Ok(())
}

fn tune(encoder: &gst::Element, name: &str, mode: &Mode) {
    let pixels = u64::from(mode.resolution.width) * u64::from(mode.resolution.height);
    let fps = u64::from(mode.rate.map_or(30, Rate::per_second).max(1));
    let bits = (pixels * fps / 8).clamp(500_000, 20_000_000);
    let settings = match name {
        "x264enc" => vec![
            ("tune", "zerolatency".to_owned()),
            ("speed-preset", "veryfast".to_owned()),
            ("bitrate", (bits / 1000).to_string()),
        ],
        "openh264enc" => vec![("bitrate", bits.to_string())],
        _ => Vec::new(),
    };
    for (property, value) in settings {
        if encoder.has_property(property) {
            encoder.set_property_from_str(property, &value);
        }
    }
}

pub(super) fn start(
    camera: &Arc<Shared>,
    node: &str,
    mode: &Mode,
    sample: &gst::Sample,
    options: &RecordingOptions,
) -> Result<Recorder, LinkFailure> {
    let sound = if options.audio {
        Some((microphone()?, audio_encoder().ok_or(LinkFailure::Format)?))
    } else {
        None
    };
    let mut failure = LinkFailure::Format;
    for encoder in video_encoders() {
        match attempt(camera, node, mode, sample, encoder, sound) {
            Ok(recorder) => return Ok(recorder),
            Err(found) => failure = found,
        }
    }
    Err(failure)
}

fn attempt(
    camera: &Arc<Shared>,
    node: &str,
    mode: &Mode,
    sample: &gst::Sample,
    encoder: H264,
    sound: Option<(&str, &str)>,
) -> Result<Recorder, LinkFailure> {
    let folder = Folder::new().map_err(|_| LinkFailure::Failed)?;
    let audio = sound.map_or_else(String::new, |(microphone, aac)| {
        format!(
            "{microphone} name=microphone ! queue ! audioconvert ! audioresample ! {aac} ! \
             aacparse name=sound ! queue ! mux."
        )
    });
    let pipeline = launch(&format!(
        "mp4mux name=mux ! filesink name=file async=false \
         appsrc name=picture format=time is-live=true ! queue ! videoconvert ! \
         video/x-raw,format={} ! {} name=encoder ! h264parse name=coded ! queue ! mux. {audio}",
        encoder.pixels, encoder.element
    ))?;
    element(&pipeline, "file")?.set_property("location", folder.file());
    tune(&element(&pipeline, "encoder")?, encoder.element, mode);

    let source = element(&pipeline, "picture")?
        .downcast::<gst_app::AppSrc>()
        .map_err(|_| LinkFailure::Unavailable)?;
    source.set_caps(sample.caps().map(ToOwned::to_owned).as_ref());
    let frame = sample.buffer().map_or(0, gst::BufferRef::size);
    source.set_max_bytes(u64::try_from(frame).unwrap_or(0).saturating_mul(8));
    if source.has_property("leaky-type") {
        source.set_property_from_str("leaky-type", "downstream");
    }

    let progress = Arc::new(Monitor::new(Progress::default()));
    let seen = Arc::clone(&progress);
    watch(&pipeline, move |message| match message {
        gst::MessageView::Eos(_) => seen.update(|progress| progress.finished = true),
        gst::MessageView::Error(error) => {
            let from_microphone = error
                .src()
                .is_some_and(|source| source.name() == "microphone");
            seen.update(|progress| {
                progress.failure.get_or_insert(if from_microphone {
                    LinkFailure::Interrupted
                } else {
                    LinkFailure::Failed
                });
            });
        }
        _ => {}
    })?;
    first_buffer(&element(&pipeline, "coded")?, &progress, |progress| {
        progress.picture = true;
    })?;
    let microphone = match sound {
        Some(_) => {
            first_buffer(&element(&pipeline, "sound")?, &progress, |progress| {
                progress.sound = true;
            })?;
            Some(element(&pipeline, "microphone")?)
        }
        None => None,
    };

    let recorder = Recorder {
        pipeline,
        feed: Arc::new(Feed {
            source,
            last: Mutex::new(None),
        }),
        microphone,
        progress,
        camera: Arc::clone(camera),
        node: node.to_owned(),
        folder,
        resolution: mode.resolution.clone(),
    };
    recorder
        .pipeline
        .set_state(gst::State::Playing)
        .map_err(|_| LinkFailure::Failed)?;
    recorder
        .pipeline
        .state(gst::ClockTime::from_seconds(5))
        .0
        .map_err(|_| LinkFailure::Failed)?;
    camera.update(|frames| frames.feed = Some(Arc::clone(&recorder.feed)));
    let audio = recorder.microphone.is_some();
    recorder
        .progress
        .wait_for(STARTED, |progress| match progress.failure {
            Some(failure) => Some(Err(failure)),
            None => (progress.picture && (progress.sound || !audio)).then_some(Ok(())),
        })
        .unwrap_or(Err(LinkFailure::Failed))?;
    Ok(recorder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> RecordingOptions {
        RecordingOptions::default()
    }

    #[test]
    fn only_mp4_recordings_in_the_natural_orientation_are_accepted() {
        let webm = RecordingOptions {
            mime: Some("video/webm"),
            ..options()
        };
        assert_eq!(check(&webm), Err(LinkFailure::Format));
        let turned = RecordingOptions {
            orientation: Some(Orientation::LandscapeLeft),
            ..options()
        };
        assert_eq!(check(&turned), Err(LinkFailure::Orientation));
    }

    #[test]
    fn video_times_always_move_forward() {
        let at = gst::ClockTime::from_mseconds;
        assert_eq!(stamp(None, at(10)), at(10));
        assert_eq!(stamp(Some(at(10)), at(43)), at(43));
        assert_eq!(stamp(Some(at(10)), at(10)), at(11));
        assert_eq!(stamp(Some(at(10)), at(9)), at(11));
    }

    #[test]
    fn the_private_folder_is_removed_with_its_file() {
        let folder = Folder::new().expect("a folder");
        let path = folder.path.clone();
        fs::write(folder.file(), b"clip").expect("a file");
        drop(folder);
        assert!(!path.exists());
    }
}
