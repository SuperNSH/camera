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

#[cfg(test)]
mod tests {
    use windows::{
        Win32::Media::MediaFoundation::{
            IMF2DBuffer, MF_MT_SUBTYPE, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
            MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MF_SOURCE_READERF_ENDOFSTREAM, MFCreateSourceReaderFromURL,
        },
        core::Interface,
    };

    use super::*;
    use crate::platform::windows::media::{Runtime, unpack};

    #[test]
    fn a_recording_that_got_no_sound_is_still_a_movie() {
        let _runtime = Runtime::start().expect("Media Foundation");
        let writer = Mp4Writer::new(640, 480, 30, true).expect("writer");
        writer
            .write_video(&vec![0; 640 * 480 * 4], 0, TICKS_PER_SECOND / 30)
            .expect("video");
        let data = writer.finish().expect("finish");
        assert_eq!(&data[4..8], b"ftyp");
    }

    #[test]
    fn generated_frames_and_sound_become_an_mp4_with_h264_and_aac() {
        let _runtime = Runtime::start().expect("Media Foundation");
        let (width, height) = (640_u32, 480_u32);
        let mut frame = Vec::new();
        for y in 0..height {
            let pixel = if y < height / 2 {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            };
            frame.extend(pixel.repeat(width as usize));
        }
        let tone: Vec<u8> = (0..i16::try_from(SAMPLE_RATE / 30).expect("one frame of sound"))
            .flat_map(|at| {
                let value = if at % 100 < 50 { 8000_i16 } else { -8000 };
                [value, value].map(i16::to_le_bytes).concat()
            })
            .collect();

        let writer = Mp4Writer::new(width, height, 30, true).expect("writer");
        let path = writer.file.0.clone();
        let mut sound = 0;
        for index in 0..30 {
            let time = index * TICKS_PER_SECOND / 30;
            writer
                .write_video(&frame, time, TICKS_PER_SECOND / 30)
                .expect("video");
            sound += writer.write_audio(&tone, sound).expect("audio");
        }
        let data = writer.finish().expect("finish");
        assert!(!path.exists(), "the temporary file stays behind");
        assert_eq!(&data[4..8], b"ftyp");

        let copy = TempFile::new();
        fs::write(&copy.0, &data).expect("write a copy");
        let url = HSTRING::from(copy.0.as_os_str());
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let audio = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        // SAFETY: a synchronous reader over the file written above.
        unsafe {
            let settings = attributes(1).expect("attributes");
            settings
                .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                .expect("video processing");
            let reader = MFCreateSourceReaderFromURL(&url, &settings).expect("open");
            let native = |stream| {
                let kind = reader.GetNativeMediaType(stream, 0).expect("stream");
                kind.GetGUID(&MF_MT_SUBTYPE).expect("subtype")
            };
            assert_eq!(native(video), MFVideoFormat_H264);
            assert_eq!(native(audio), MFAudioFormat_AAC);

            let output = media_type(&MFMediaType_Video, &MFVideoFormat_RGB32).expect("type");
            reader
                .SetCurrentMediaType(video, None, &output)
                .expect("decode");
            let size = reader
                .GetCurrentMediaType(video)
                .and_then(|kind| kind.GetUINT64(&MF_MT_FRAME_SIZE))
                .expect("size");
            assert_eq!(unpack(size), (width, height));

            let mut decoded = None;
            while decoded.is_none() {
                let mut flags = 0;
                reader
                    .ReadSample(video, 0, None, Some(&mut flags), None, Some(&mut decoded))
                    .expect("read");
                assert_eq!(
                    flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32,
                    0,
                    "no frame"
                );
            }
            let buffer = decoded
                .expect("a frame")
                .GetBufferByIndex(0)
                .expect("buffer");
            let flat: IMF2DBuffer = buffer.cast().expect("2D buffer");
            let mut first = std::ptr::null_mut();
            let mut pitch = 0;
            flat.Lock2D(&mut first, &mut pitch).expect("lock");
            let at = |row: u32| {
                let pixel = first.offset(row as isize * pitch as isize + 320 * 4);
                [*pixel.add(2), *pixel.add(1), *pixel]
            };
            let [top, bottom] = [at(height / 4), at(height * 3 / 4)];
            flat.Unlock2D().expect("unlock");
            assert!(top[0] > 180 && top[1] < 80 && top[2] < 80, "top is {top:?}");
            assert!(
                bottom[2] > 180 && bottom[0] < 80 && bottom[1] < 80,
                "bottom is {bottom:?}"
            );
        }
    }
}
