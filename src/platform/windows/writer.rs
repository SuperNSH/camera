use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use windows::{
    Win32::Media::MediaFoundation::{
        IMFMediaType, IMFSample, IMFSinkWriter, MF_MT_ALL_SAMPLES_INDEPENDENT,
        MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT,
        MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE,
        MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
        MF_MT_PIXEL_ASPECT_RATIO, MF_SINK_WRITER_DISABLE_THROTTLING, MF_TRANSCODE_CONTAINERTYPE,
        MFAudioFormat_AAC, MFAudioFormat_PCM, MFCreateMemoryBuffer, MFCreateSample,
        MFCreateSinkWriterFromURL, MFMediaType_Audio, MFMediaType_Video,
        MFTranscodeContainerType_MPEG4, MFVideoFormat_H264, MFVideoFormat_RGB32,
        MFVideoInterlace_Progressive,
    },
    core::{HSTRING, Result},
};

use super::{
    logic::{TICKS_PER_SECOND, video_bitrate},
    media::{attributes, media_type, pack},
};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
pub const BLOCK_ALIGN: u32 = CHANNELS * 2;

struct TempFile(PathBuf);

impl TempFile {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!(
            "nsh-camera-{}-{time}-{}.mp4",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct Mp4Writer {
    writer: IMFSinkWriter,
    video: u32,
    audio: Option<u32>,
    file: TempFile,
}

fn video_type(subtype: &windows::core::GUID, size: (u32, u32), fps: u32) -> Result<IMFMediaType> {
    let kind = media_type(&MFMediaType_Video, subtype)?;
    // SAFETY: setters with valid static GUID pointers.
    unsafe {
        kind.SetUINT64(&MF_MT_FRAME_SIZE, pack(size.0, size.1))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    }
    Ok(kind)
}

fn audio_type(subtype: &windows::core::GUID, bytes_per_second: u32) -> Result<IMFMediaType> {
    let kind = media_type(&MFMediaType_Audio, subtype)?;
    // SAFETY: setters with valid static GUID pointers.
    unsafe {
        kind.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        kind.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
        kind.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS)?;
        kind.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_per_second)?;
    }
    Ok(kind)
}

fn sample(data: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
    let length = u32::try_from(data.len()).map_err(|_| windows::core::Error::empty())?;
    // SAFETY: the buffer is created with `length` bytes and locked while exactly that much is copied.
    unsafe {
        let buffer = MFCreateMemoryBuffer(length)?;
        let mut target = std::ptr::null_mut();
        buffer.Lock(&mut target, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), target, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(length)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(duration)?;
        Ok(sample)
    }
}

impl Mp4Writer {
    pub fn new(width: u32, height: u32, fps: u32, with_audio: bool) -> Result<Self> {
        let file = TempFile::new();
        let settings = attributes(2)?;
        // SAFETY: setters and writer creation with valid pointers.
        unsafe {
            settings.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            settings.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        }
        let url = HSTRING::from(file.0.as_os_str());
        // SAFETY: the URL outlives the call.
        let writer = unsafe { MFCreateSinkWriterFromURL(&url, None, &settings) }?;

        let target = video_type(&MFVideoFormat_H264, (width, height), fps)?;
        let source = video_type(&MFVideoFormat_RGB32, (width, height), fps)?;
        // SAFETY: media types are fully initialised before they are handed to the writer.
        let video = unsafe {
            target.SetUINT32(&MF_MT_AVG_BITRATE, video_bitrate(width, height, fps))?;
            source.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
            source.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            let video = writer.AddStream(&target)?;
            writer.SetInputMediaType(video, &source, None)?;
            video
        };
        let audio = if with_audio {
            let target = audio_type(&MFAudioFormat_AAC, 16_000)?;
            let source = audio_type(&MFAudioFormat_PCM, SAMPLE_RATE * BLOCK_ALIGN)?;
            // SAFETY: as above.
            unsafe {
                source.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, BLOCK_ALIGN)?;
                let audio = writer.AddStream(&target)?;
                writer.SetInputMediaType(audio, &source, None)?;
                Some(audio)
            }
        } else {
            None
        };
        // SAFETY: every stream has its input type.
        unsafe { writer.BeginWriting() }?;
        Ok(Self {
            writer,
            video,
            audio,
            file,
        })
    }

    pub fn write_video(&self, bgrx: &[u8], time: i64, duration: i64) -> Result<()> {
        let sample = sample(bgrx, time, duration)?;
        // SAFETY: the stream index came from AddStream.
        unsafe { self.writer.WriteSample(self.video, &sample) }
    }

    pub fn write_audio(&self, pcm: &[u8], time: i64) -> Result<i64> {
        let frames = pcm.len() as i64 / i64::from(BLOCK_ALIGN);
        let duration = frames * TICKS_PER_SECOND / i64::from(SAMPLE_RATE);
        if let Some(audio) = self.audio
            && frames > 0
        {
            let sample = sample(pcm, time, duration)?;
            // SAFETY: the stream index came from AddStream.
            unsafe { self.writer.WriteSample(audio, &sample) }?;
        }
        Ok(duration)
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        // SAFETY: finalising a writer that began writing.
        unsafe { self.writer.Finalize() }?;
        let Self { writer, file, .. } = self;
        drop(writer);
        fs::read(&file.0).map_err(|_| windows::core::Error::from_thread())
    }
}
