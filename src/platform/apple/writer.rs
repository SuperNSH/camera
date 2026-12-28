use std::{
    fs,
    path::PathBuf,
    process,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};

#[cfg(test)]
use std::path::Path;

use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_av_foundation::{
    AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus, AVFileTypeMPEG4, AVMediaType,
    AVMediaTypeAudio, AVMediaTypeVideo, AVVideoCodecKey, AVVideoCodecTypeH264, AVVideoHeightKey,
    AVVideoWidthKey,
};
use objc2_core_media::CMSampleBuffer;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

use super::LinkFailure;

const FINISH_WAIT: Duration = Duration::from_secs(20);
const MPEG4_AAC: u32 = u32::from_be_bytes(*b"aac ");

type Settings = NSDictionary<NSString, AnyObject>;

struct TempFile(PathBuf);

impl TempFile {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "nsh-camera-{}-{}.mp4",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let file = Self(std::env::temp_dir().join(name));
        let _ = fs::remove_file(&file.0);
        file
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) struct Mp4Writer {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    audio: Option<Retained<AVAssetWriterInput>>,
    file: TempFile,
    width: u32,
    height: u32,
    frames: u64,
    started: bool,
}

// SAFETY: AVAssetWriter and its inputs are not tied to a thread, and the owner serializes every use.
unsafe impl Send for Mp4Writer {}

impl Mp4Writer {
    pub(super) fn new(width: u32, height: u32, audio: bool) -> Result<Self, LinkFailure> {
        // SAFETY: these are constant strings exported by AVFoundation.
        let (file_type, video_type, audio_type) =
            unsafe { (AVFileTypeMPEG4, AVMediaTypeVideo, AVMediaTypeAudio) };
        let (Some(file_type), Some(video_type), Some(audio_type)) =
            (file_type, video_type, audio_type)
        else {
            return Err(LinkFailure::Unavailable);
        };
        let file = TempFile::new();
        let path = file.0.to_str().ok_or(LinkFailure::Failed(0))?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        // SAFETY: the URL is a file URL with nothing at it.
        let writer = unsafe { AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type) }
            .map_err(|error| LinkFailure::Failed(error.code() as i64))?;
        let settings = video_settings(width, height)?;
        let video = input(&writer, video_type, &settings)?;
        let audio = match audio {
            true => Some(input(&writer, audio_type, &audio_settings())?),
            false => None,
        };
        // SAFETY: every input has been added and writing has not started.
        if !unsafe { writer.startWriting() } {
            return Err(failure_of(&writer));
        }
        Ok(Self {
            writer,
            video,
            audio,
            file,
            width,
            height,
            frames: 0,
            started: false,
        })
    }

    pub(super) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn frames(&self) -> u64 {
        self.frames
    }

    #[cfg(test)]
    pub(super) fn path(&self) -> &Path {
        &self.file.0
    }

    pub(super) fn append_video(&mut self, sample: &CMSampleBuffer) {
        // SAFETY: the writer is writing, and the session starts once, at the first frame's time.
        unsafe {
            if !self.started {
                self.writer
                    .startSessionAtSourceTime(sample.presentation_time_stamp());
                self.started = true;
            }
            if self.video.isReadyForMoreMediaData() && self.video.appendSampleBuffer(sample) {
                self.frames += 1;
            }
        }
    }

    pub(super) fn append_audio(&mut self, sample: &CMSampleBuffer) {
        let Some(audio) = &self.audio else {
            return;
        };
        if !self.started {
            return;
        }
        // SAFETY: the writer is writing and its session has started.
        unsafe {
            if audio.isReadyForMoreMediaData() {
                audio.appendSampleBuffer(sample);
            }
        }
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, LinkFailure> {
        if self.frames == 0 {
            return Err(failure_of(&self.writer));
        }
        let (sender, receiver) = mpsc::channel();
        let done = RcBlock::new(move || {
            let _ = sender.send(());
        });
        // SAFETY: the writer is writing, and nothing is appended after the inputs finish.
        unsafe {
            self.video.markAsFinished();
            if let Some(audio) = &self.audio {
                audio.markAsFinished();
            }
            self.writer.finishWritingWithCompletionHandler(&done);
        }
        receiver
            .recv_timeout(FINISH_WAIT)
            .map_err(|_| LinkFailure::Failed(0))?;
        // SAFETY: reading the status of a live writer.
        if unsafe { self.writer.status() } != AVAssetWriterStatus::Completed {
            return Err(failure_of(&self.writer));
        }
        fs::read(&self.file.0).map_err(|_| LinkFailure::Failed(0))
    }
}

impl Drop for Mp4Writer {
    fn drop(&mut self) {
        // SAFETY: cancelWriting is allowed while the writer is writing.
        unsafe {
            if self.writer.status() == AVAssetWriterStatus::Writing {
                self.writer.cancelWriting();
            }
        }
    }
}

fn failure_of(writer: &AVAssetWriter) -> LinkFailure {
    // SAFETY: reading the error of a live writer.
    let status = unsafe { writer.error() }.map_or(0, |error| error.code() as i64);
    LinkFailure::Failed(status)
}

fn input(
    writer: &AVAssetWriter,
    media: &AVMediaType,
    settings: &Settings,
) -> Result<Retained<AVAssetWriterInput>, LinkFailure> {
    // SAFETY: the settings are checked against the writer before an input is made from them.
    unsafe {
        if !writer.canApplyOutputSettings_forMediaType(Some(settings), media) {
            return Err(LinkFailure::Format);
        }
        let input =
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(media, Some(settings));
        input.setExpectsMediaDataInRealTime(true);
        if !writer.canAddInput(&input) {
            return Err(LinkFailure::Format);
        }
        writer.addInput(&input);
        Ok(input)
    }
}

fn video_settings(width: u32, height: u32) -> Result<Retained<Settings>, LinkFailure> {
    // SAFETY: these are constant strings exported by AVFoundation.
    let keys = unsafe {
        (
            AVVideoCodecKey,
            AVVideoCodecTypeH264,
            AVVideoWidthKey,
            AVVideoHeightKey,
        )
    };
    let (Some(codec_key), Some(codec), Some(width_key), Some(height_key)) = keys else {
        return Err(LinkFailure::Unavailable);
    };
    let width = NSNumber::new_u32(width);
    let height = NSNumber::new_u32(height);
    let values: [&AnyObject; 3] = [codec, &width, &height];
    Ok(Settings::from_slices(
        &[codec_key, width_key, height_key],
        &values,
    ))
}

fn audio_settings() -> Retained<Settings> {
    let format = NSNumber::new_u32(MPEG4_AAC);
    let rate = NSNumber::new_u32(44_100);
    let channels = NSNumber::new_u32(1);
    let keys = [
        NSString::from_str("AVFormatIDKey"),
        NSString::from_str("AVSampleRateKey"),
        NSString::from_str("AVNumberOfChannelsKey"),
    ];
    let values: [&AnyObject; 3] = [&format, &rate, &channels];
    Settings::from_slices(&[&*keys[0], &*keys[1], &*keys[2]], &values)
}

#[cfg(all(test, target_os = "macos"))]
#[path = "writer_tests.rs"]
mod tests;
