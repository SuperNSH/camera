use std::{
    collections::VecDeque,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::Media::MediaFoundation::{
        IMF2DBuffer, IMFMediaEvent, IMFMediaSource, IMFMediaType, IMFSample, IMFSourceReader,
        IMFSourceReaderCallback, IMFSourceReaderCallback_Impl, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_SOURCE_READER_ALL_STREAMS,
        MF_SOURCE_READER_ASYNC_CALLBACK, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
        MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM,
        MF_SOURCE_READERF_ERROR, MFCreateSourceReaderFromMediaSource, MFMediaType_Video,
        MFVideoFormat_RGB32,
    },
    core::{HRESULT, Interface, Ref, implement},
};

use super::{
    LinkFailure,
    audio::{self, Microphone},
    logic::{
        Mode, Pacer, TICKS_PER_SECOND, TIMED_OUT, bgrx_to_bgr, bgrx_to_rgba, choose_mode,
        failure_from_hresult, top_down,
    },
    media::{self, Runtime, attributes, media_type, pack, unpack},
    writer::Mp4Writer,
};
use crate::options::{
    Frame, Orientation, Photo, PhotoOptions, Recording, RecordingOptions, Resolution,
};

// why: a desktop camera gives a wide picture and does not turn, and the macOS backend reports this value for it.
pub const UPRIGHT: Orientation = Orientation::LandscapeLeft;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const WARM_UP_FRAMES: u32 = 8;
const FRAME_WAIT: Duration = Duration::from_secs(1);
const PHOTO_WAIT: Duration = Duration::from_secs(8);
const FIRST_FRAME_WAIT: Duration = Duration::from_secs(10);
const STALL: Duration = Duration::from_secs(3);
const DEAD: Duration = Duration::from_secs(15);

struct Agile<T>(T);

// SAFETY: Media Foundation samples are free-threaded, and each one is used by one thread at a time.
unsafe impl<T> Send for Agile<T> {}

pub struct Sample {
    status: i32,
    flags: u32,
    sample: Option<Agile<IMFSample>>,
}

pub enum Message {
    Sample(Sample),
    Audio(Result<Vec<u8>, LinkFailure>),
    Command(Command),
}

pub type Reply<T> = Sender<Result<T, LinkFailure>>;

pub enum Command {
    Check(Reply<()>),
    NextFrame(Reply<Frame>),
    Photo(PhotoOptions, Reply<Photo>),
    Record(RecordingOptions, Reply<()>),
    Stop(Reply<Recording>),
    Cancel(Reply<()>),
    Close(Reply<()>),
}

#[implement(IMFSourceReaderCallback)]
struct Callback {
    events: Sender<Message>,
}

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream: u32,
        flags: u32,
        _time: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        let _ = self.events.send(Message::Sample(Sample {
            status: status.0,
            flags,
            sample: sample.cloned().map(Agile),
        }));
        Ok(())
    }

    fn OnFlush(&self, _stream: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnEvent(&self, _stream: u32, _event: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

fn failure(error: &windows::core::Error) -> LinkFailure {
    failure_from_hresult(error.code().0)
}

struct Hardware {
    source: IMFMediaSource,
    reader: IMFSourceReader,
    modes: Vec<(Mode, IMFMediaType)>,
}

impl Drop for Hardware {
    fn drop(&mut self) {
        // SAFETY: shutting the source down releases the camera even with a read outstanding.
        let _ = unsafe { self.source.Shutdown() };
    }
}

impl Hardware {
    fn open(id: &str, events: Sender<Message>) -> Result<Self, LinkFailure> {
        let found = media::sources()
            .map_err(|e| failure(&e))?
            .into_iter()
            .find(|source| source.id == id)
            .ok_or(LinkFailure::Missing)?;
        // SAFETY: activating an enumerated video capture source.
        let source: IMFMediaSource =
            unsafe { found.activate.ActivateObject() }.map_err(|e| failure(&e))?;
        let reader = Self::reader(&source, events).inspect_err(|_| {
            // SAFETY: the source was activated above and nothing else uses it.
            let _ = unsafe { source.Shutdown() };
        });
        let reader = reader.map_err(|e| failure(&e))?;
        let mut hardware = Self {
            source,
            reader,
            modes: Vec::new(),
        };
        hardware.modes = hardware.native_modes();
        Ok(hardware)
    }

    fn reader(
        source: &IMFMediaSource,
        events: Sender<Message>,
    ) -> windows::core::Result<IMFSourceReader> {
        let callback: IMFSourceReaderCallback = Callback { events }.into();
        let settings = attributes(2)?;
        // SAFETY: valid GUID pointers and a live callback interface.
        unsafe {
            settings.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
            settings.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            MFCreateSourceReaderFromMediaSource(source, &settings)
        }
    }

    fn native_modes(&self) -> Vec<(Mode, IMFMediaType)> {
        let mut modes = Vec::new();
        for index in 0.. {
            // SAFETY: the reader ends the list with an error.
            let Ok(kind) = (unsafe { self.reader.GetNativeMediaType(VIDEO, index) }) else {
                break;
            };
            // SAFETY: valid GUID pointers.
            let (size, rate) = unsafe {
                (
                    kind.GetUINT64(&MF_MT_FRAME_SIZE),
                    kind.GetUINT64(&MF_MT_FRAME_RATE),
                )
            };
            if let (Ok(size), Ok(rate)) = (size, rate) {
                let (width, height) = unpack(size);
                let mode = Mode {
                    index,
                    width,
                    height,
                    rate: unpack(rate),
                };
                modes.push((mode, kind));
            }
        }
        modes
    }

    fn choose(&self, resolution: Option<&Resolution>, fps: Option<u32>) -> Option<Mode> {
        let modes: Vec<Mode> = self.modes.iter().map(|(mode, _)| *mode).collect();
        choose_mode(&modes, resolution, fps)
    }

    fn apply(&self, mode: Mode) -> windows::core::Result<i32> {
        let native = self
            .modes
            .iter()
            .find(|(candidate, _)| candidate.index == mode.index)
            .map(|(_, kind)| kind)
            .ok_or_else(windows::core::Error::empty)?;
        let output = media_type(&MFMediaType_Video, &MFVideoFormat_RGB32)?;
        // SAFETY: fully formed media types on a reader with no read outstanding.
        unsafe {
            self.reader.SetCurrentMediaType(VIDEO, None, native)?;
            output.SetUINT64(&MF_MT_FRAME_SIZE, pack(mode.width, mode.height))?;
            self.reader.SetCurrentMediaType(VIDEO, None, &output)?;
            let stride = self
                .reader
                .GetCurrentMediaType(VIDEO)?
                .GetUINT32(&MF_MT_DEFAULT_STRIDE);
            Ok(stride.map_or(-(mode.width as i32 * 4), |value| value as i32))
        }
    }

    fn select_video(&self) -> windows::core::Result<()> {
        // SAFETY: stream selection on a live reader.
        unsafe {
            self.reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            self.reader.SetStreamSelection(VIDEO, true)
        }
    }

    fn read(&self) -> windows::core::Result<()> {
        // SAFETY: an asynchronous reader takes no output pointers.
        unsafe { self.reader.ReadSample(VIDEO, 0, None, None, None, None) }
    }
}

fn pixels(sample: &IMFSample, mode: Mode, stride: i32) -> windows::core::Result<Vec<u8>> {
    let short = windows::core::Error::empty;
    let rows = mode.height as usize;
    let row = mode.width as usize * 4;
    // SAFETY: the sample is alive for the whole call.
    let single = unsafe { sample.GetBufferCount()? } == 1;
    if single {
        // SAFETY: index 0 exists.
        let buffer = unsafe { sample.GetBufferByIndex(0)? };
        if let Ok(flat) = buffer.cast::<IMF2DBuffer>() {
            let mut first = std::ptr::null_mut();
            let mut pitch = 0;
            // SAFETY: unlocked below on every path.
            unsafe { flat.Lock2D(&mut first, &mut pitch)? };
            let step = pitch.unsigned_abs() as usize;
            let packed = if step >= row && rows > 0 {
                let length = step * (rows - 1) + row;
                // SAFETY: a locked 2D buffer spans height rows of pitch bytes around scan line 0.
                let bytes = unsafe {
                    let start = if pitch < 0 {
                        first.offset((rows as isize - 1) * pitch as isize)
                    } else {
                        first
                    };
                    std::slice::from_raw_parts(start, length)
                };
                top_down(bytes, mode.width, mode.height, pitch)
            } else {
                None
            };
            // SAFETY: pairs the Lock2D above.
            unsafe { flat.Unlock2D()? };
            return packed.ok_or_else(short);
        }
    }
    // SAFETY: the contiguous buffer is unlocked before returning.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = std::ptr::null_mut();
        let mut length = 0;
        buffer.Lock(&mut data, None, Some(&mut length))?;
        let packed = top_down(
            std::slice::from_raw_parts(data, length as usize),
            mode.width,
            mode.height,
            stride,
        );
        buffer.Unlock()?;
        packed.ok_or_else(short)
    }
}

struct PhotoRequest {
    mode: Mode,
    mime: &'static str,
    after: u64,
    deadline: Instant,
    reply: Reply<Photo>,
}

struct Recorder {
    microphone: Option<Microphone>,
    writer: Option<Mp4Writer>,
    mode: Mode,
    pacer: Pacer,
    duration: i64,
    started: Instant,
    frames: u64,
    audio_time: Option<i64>,
    failed: Option<LinkFailure>,
    stop: Option<(Instant, Reply<Recording>)>,
}

impl Recorder {
    fn elapsed(&self) -> i64 {
        i64::try_from(self.started.elapsed().as_nanos() / 100).unwrap_or(i64::MAX)
    }

    fn video(&mut self, bgrx: &[u8]) {
        let time = self.elapsed();
        if self.failed.is_some() || !self.pacer.take(time) {
            return;
        }
        if let Some(writer) = &self.writer {
            match writer.write_video(bgrx, time, self.duration) {
                Ok(()) => self.frames += 1,
                Err(error) => self.fail(failure(&error)),
            }
        }
    }

    fn audio(&mut self, pcm: &[u8]) {
        let now = self.elapsed();
        let time = *self.audio_time.get_or_insert(now);
        if let Some(writer) = &self.writer {
            match writer.write_audio(pcm, time) {
                Ok(duration) => self.audio_time = Some(time + duration),
                Err(error) => self.fail(failure(&error)),
            }
        }
    }

    fn fail(&mut self, reason: LinkFailure) {
        self.failed = Some(reason);
        self.microphone = None;
        self.writer = None;
    }

    fn finish(mut self) -> Result<Recording, LinkFailure> {
        self.microphone = None;
        if let Some(reason) = self.failed {
            return Err(reason);
        }
        let writer = self.writer.take().filter(|_| self.frames > 0);
        let data = writer
            .ok_or(LinkFailure::Failed(TIMED_OUT))?
            .finish()
            .map_err(|e| failure(&e))?;
        Ok(Recording {
            data,
            mime: "video/mp4",
            resolution: self.mode.resolution(),
        })
    }
}

struct Device {
    id: String,
    events: Sender<Message>,
    hardware: Option<Hardware>,
    lost: LinkFailure,
    base: Mode,
    current: Mode,
    stride: i32,
    latest: Option<Vec<u8>>,
    total: u64,
    in_mode: u32,
    last_frame: Instant,
    last_check: Instant,
    opening: Option<Reply<()>>,
    frames: Vec<(Instant, Reply<Frame>)>,
    photos: VecDeque<PhotoRequest>,
    recorder: Option<Recorder>,
}

impl Device {
    fn start(id: String, events: Sender<Message>, opened: Reply<()>) -> Option<Self> {
        let ready = Hardware::open(&id, events.clone()).and_then(|hardware| {
            let mode = hardware.choose(None, None).ok_or(LinkFailure::Format)?;
            hardware.select_video().map_err(|e| failure(&e))?;
            let stride = hardware.apply(mode).map_err(|e| failure(&e))?;
            hardware.read().map_err(|e| failure(&e))?;
            Ok((hardware, mode, stride))
        });
        match ready {
            Ok((hardware, mode, stride)) => Some(Self {
                id,
                events,
                hardware: Some(hardware),
                lost: LinkFailure::Missing,
                base: mode,
                current: mode,
                stride,
                latest: None,
                total: 0,
                in_mode: 0,
                last_frame: Instant::now(),
                last_check: Instant::now(),
                opening: Some(opened),
                frames: Vec::new(),
                photos: VecDeque::new(),
                recorder: None,
            }),
            Err(reason) => {
                let _ = opened.send(Err(match reason {
                    LinkFailure::Interrupted => LinkFailure::Busy,
                    other => other,
                }));
                None
            }
        }
    }

    fn run(mut self, inbox: Receiver<Message>) {
        loop {
            match inbox.recv_timeout(Duration::from_millis(100)) {
                Ok(Message::Sample(sample)) => self.sample(sample),
                Ok(Message::Audio(Ok(pcm))) => {
                    if let Some(recorder) = &mut self.recorder {
                        recorder.audio(&pcm);
                    }
                }
                Ok(Message::Audio(Err(_))) => {
                    if let Some(recorder) = &mut self.recorder {
                        recorder.fail(LinkFailure::Interrupted);
                    }
                }
                Ok(Message::Command(Command::Close(reply))) => {
                    self.lose(LinkFailure::Missing);
                    self.recorder = None;
                    let _ = reply.send(Ok(()));
                    return;
                }
                Ok(Message::Command(command)) => self.command(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.expire();
        }
    }

    fn lose(&mut self, reason: LinkFailure) {
        if self.hardware.take().is_none() {
            return;
        }
        self.lost = reason;
        self.latest = None;
        if let Some(opened) = self.opening.take() {
            let _ = opened.send(Err(match reason {
                LinkFailure::Interrupted => LinkFailure::Busy,
                other => other,
            }));
        }
        for (_, reply) in self.frames.drain(..) {
            let _ = reply.send(Err(reason));
        }
        for photo in self.photos.drain(..) {
            let _ = photo.reply.send(Err(reason));
        }
        if let Some(recorder) = &mut self.recorder {
            recorder.fail(LinkFailure::Interrupted);
        }
        self.settle_stop(true);
    }

    fn sample(&mut self, sample: Sample) {
        if self.hardware.is_none() {
            return;
        }
        if sample.status < 0 {
            self.lose(failure_from_hresult(sample.status));
            return;
        }
        let ended = (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32;
        if sample.flags & ended != 0 {
            self.lose(LinkFailure::Missing);
            return;
        }
        if let Some(Agile(sample)) = sample.sample {
            match pixels(&sample, self.current, self.stride) {
                Ok(frame) => self.deliver(frame),
                Err(error) => {
                    self.lose(failure(&error));
                    return;
                }
            }
        }
        self.retune();
        if let Some(Err(error)) = self.hardware.as_ref().map(Hardware::read) {
            self.lose(failure(&error));
        }
    }

    fn deliver(&mut self, frame: Vec<u8>) {
        self.total += 1;
        self.in_mode = self.in_mode.saturating_add(1);
        self.last_frame = Instant::now();
        if let Some(opened) = self.opening.take() {
            let _ = opened.send(Ok(()));
        }
        if !self.frames.is_empty() {
            let answer = rgba(&frame, self.current);
            for (_, reply) in self.frames.drain(..) {
                let _ = reply.send(Ok(answer.clone()));
            }
        }
        if let Some(recorder) = &mut self.recorder
            && recorder.mode.resolution() == self.current.resolution()
        {
            recorder.video(&frame);
        }
        let ready = self.photos.front().is_some_and(|photo| {
            photo.mode.resolution() == self.current.resolution()
                && self.total > photo.after
                && self.in_mode >= WARM_UP_FRAMES
        });
        if ready && let Some(photo) = self.photos.pop_front() {
            let answer = media::still(
                photo.mime,
                &bgrx_to_bgr(&frame),
                self.current.width,
                self.current.height,
            )
            .map(|data| Photo {
                data,
                mime: photo.mime,
                resolution: self.current.resolution(),
                orientation: UPRIGHT,
            })
            .map_err(|e| {
                if photo.mime == media::HEIF {
                    LinkFailure::Format
                } else {
                    failure(&e)
                }
            });
            let _ = photo.reply.send(answer);
        }
        self.latest = Some(frame);
        self.settle_stop(false);
    }

    fn retune(&mut self) {
        let wanted = match (&self.recorder, self.photos.front()) {
            (Some(recorder), _) => recorder.mode,
            (None, Some(photo)) => photo.mode,
            (None, None) => self.base,
        };
        if wanted.index == self.current.index {
            return;
        }
        let Some(applied) = self
            .hardware
            .as_ref()
            .map(|hardware| hardware.apply(wanted))
        else {
            return;
        };
        match applied {
            Ok(stride) => {
                self.current = wanted;
                self.stride = stride;
                self.latest = None;
                self.in_mode = 0;
            }
            Err(error) => {
                let reason = failure(&error);
                if let Some(recorder) = &mut self.recorder {
                    recorder.fail(reason);
                } else if let Some(photo) = self.photos.pop_front() {
                    let _ = photo.reply.send(Err(reason));
                }
            }
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Check(reply) => {
                let _ = reply.send(match self.hardware {
                    Some(_) => Ok(()),
                    None => Err(self.lost),
                });
            }
            Command::NextFrame(reply) => match (&self.hardware, &self.latest) {
                (None, _) => {
                    let _ = reply.send(Err(self.lost));
                }
                (Some(_), Some(frame)) => {
                    let _ = reply.send(Ok(rgba(frame, self.current)));
                }
                (Some(_), None) => self.frames.push((Instant::now() + FRAME_WAIT, reply)),
            },
            Command::Photo(options, reply) => match self.photo_mode(&options) {
                Ok((mode, mime)) => self.photos.push_back(PhotoRequest {
                    mode,
                    mime,
                    after: self.total,
                    deadline: Instant::now() + PHOTO_WAIT,
                    reply,
                }),
                Err(reason) => {
                    let _ = reply.send(Err(reason));
                }
            },
            Command::Record(options, reply) => {
                let _ = reply.send(self.record(&options));
            }
            Command::Stop(reply) => match &mut self.recorder {
                Some(recorder) => {
                    recorder.stop = Some((Instant::now() + Duration::from_secs(3), reply));
                    self.settle_stop(false);
                }
                None => {
                    let _ = reply.send(Err(LinkFailure::Interrupted));
                }
            },
            Command::Cancel(reply) => {
                self.recorder = None;
                let _ = reply.send(Ok(()));
            }
            Command::Close(_) => {}
        }
    }

    fn photo_mode(&self, options: &PhotoOptions) -> Result<(Mode, &'static str), LinkFailure> {
        let hardware = self.hardware.as_ref().ok_or(self.lost)?;
        let mime = match options.mime {
            None | Some(media::JPEG) => media::JPEG,
            Some(media::HEIF) => media::HEIF,
            Some(_) => return Err(LinkFailure::Format),
        };
        let mode = match &options.resolution {
            None => self.recorder.as_ref().map_or(self.base, |r| r.mode),
            Some(wanted) => hardware
                .choose(Some(wanted), None)
                .ok_or(LinkFailure::Format)?,
        };
        match &self.recorder {
            Some(recorder) if recorder.mode.resolution() != mode.resolution() => {
                Err(LinkFailure::Format)
            }
            Some(recorder) => Ok((recorder.mode, mime)),
            None => Ok((mode, mime)),
        }
    }

    fn record(&mut self, options: &RecordingOptions) -> Result<(), LinkFailure> {
        let hardware = self.hardware.as_ref().ok_or(self.lost)?;
        if self.recorder.is_some() {
            return Err(LinkFailure::Busy);
        }
        if options.orientation.is_some_and(|wanted| wanted != UPRIGHT) {
            return Err(LinkFailure::Orientation);
        }
        if options.mime.is_some_and(|mime| mime != "video/mp4") {
            return Err(LinkFailure::Format);
        }
        let mode = match (&options.resolution, options.fps) {
            (None, None) => Some(self.base),
            (wanted, fps) => hardware.choose(
                Some(wanted.as_ref().unwrap_or(&self.base.resolution())),
                fps,
            ),
        }
        .ok_or(LinkFailure::Format)?;
        let fps = options.fps.unwrap_or_else(|| mode.fps().clamp(1, 60));
        let microphone = if options.audio {
            Some(audio::start(self.events.clone())?)
        } else {
            None
        };
        let writer =
            Mp4Writer::new(mode.width, mode.height, fps, options.audio).map_err(|e| failure(&e))?;
        self.recorder = Some(Recorder {
            microphone,
            writer: Some(writer),
            mode,
            pacer: Pacer::new(fps),
            duration: TICKS_PER_SECOND / i64::from(fps.max(1)),
            started: Instant::now(),
            frames: 0,
            audio_time: None,
            failed: None,
            stop: None,
        });
        Ok(())
    }

    fn settle_stop(&mut self, overdue: bool) {
        let due = self.recorder.as_ref().is_some_and(|recorder| {
            recorder.stop.as_ref().is_some_and(|(deadline, _)| {
                overdue
                    || recorder.frames > 0
                    || recorder.failed.is_some()
                    || Instant::now() >= *deadline
            })
        });
        if due
            && let Some(mut recorder) = self.recorder.take()
            && let Some((_, reply)) = recorder.stop.take()
        {
            let _ = reply.send(recorder.finish());
        }
    }

    fn expire(&mut self) {
        let now = Instant::now();
        self.frames.retain(|(deadline, reply)| {
            if now < *deadline {
                return true;
            }
            let _ = reply.send(Err(LinkFailure::Missing));
            false
        });
        while self
            .photos
            .front()
            .is_some_and(|photo| now >= photo.deadline)
        {
            if let Some(photo) = self.photos.pop_front() {
                let _ = photo.reply.send(Err(LinkFailure::Failed(TIMED_OUT)));
            }
        }
        self.settle_stop(false);
        let silent = self.last_frame.elapsed();
        if self.opening.is_some() && silent >= FIRST_FRAME_WAIT {
            self.lose(LinkFailure::Busy);
        } else if self.hardware.is_some()
            && silent >= STALL
            && self.last_check.elapsed() >= Duration::from_secs(1)
        {
            self.last_check = now;
            let gone =
                media::sources().is_ok_and(|found| found.iter().all(|source| source.id != self.id));
            if gone || silent >= DEAD {
                self.lose(LinkFailure::Missing);
            }
        }
    }
}

fn rgba(bgrx: &[u8], mode: Mode) -> Frame {
    Frame {
        data: bgrx_to_rgba(bgrx.to_vec()),
        resolution: mode.resolution(),
        orientation: UPRIGHT,
    }
}

pub fn open(id: String) -> Result<Sender<Message>, LinkFailure> {
    let (events, inbox) = mpsc::channel();
    let (opened, result) = mpsc::channel();
    let sender = events.clone();
    thread::Builder::new()
        .name("nsh-camera-windows".to_owned())
        .spawn(move || {
            let Ok(_runtime) = Runtime::start() else {
                let _ = opened.send(Err(LinkFailure::Unavailable));
                return;
            };
            if let Some(device) = Device::start(id, sender, opened) {
                device.run(inbox);
            }
        })
        .map_err(|_| LinkFailure::Failed(0))?;
    match result.recv_timeout(FIRST_FRAME_WAIT + Duration::from_secs(10)) {
        Ok(Ok(())) => Ok(events),
        Ok(Err(reason)) => {
            let (reply, _) = mpsc::channel();
            let _ = events.send(Message::Command(Command::Close(reply)));
            Err(reason)
        }
        Err(_) => {
            let (reply, _) = mpsc::channel();
            let _ = events.send(Message::Command(Command::Close(reply)));
            Err(LinkFailure::Failed(TIMED_OUT))
        }
    }
}
