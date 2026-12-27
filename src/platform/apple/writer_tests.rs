use std::{
    ffi::c_void,
    ptr::{NonNull, null, null_mut},
    thread,
    time::Duration,
};

use objc2_core_audio_types::AudioStreamBasicDescription;
use objc2_core_foundation::CFRetained;
use objc2_core_media::{
    CMAudioFormatDescriptionCreate, CMAudioSampleBufferCreateReadyWithPacketDescriptions,
    CMBlockBuffer, CMSampleBuffer, CMSampleTimingInfo, CMTime,
    CMVideoFormatDescriptionCreateForImageBuffer, kCMBlockBufferAssureMemoryNowFlag,
    kCMTimeInvalid,
};
use objc2_core_video::{CVPixelBuffer, CVPixelBufferCreate, kCVPixelFormatType_32BGRA};

use super::Mp4Writer;

const WIDTH: usize = 320;
const HEIGHT: usize = 240;

fn retained<T: objc2_core_foundation::Type>(pointer: *mut T) -> CFRetained<T> {
    let pointer = NonNull::new(pointer).expect("Core Media returned an object");
    // SAFETY: the create functions hand back an object the caller owns.
    unsafe { CFRetained::from_raw(pointer) }
}

fn picture(index: i64) -> CFRetained<CMSampleBuffer> {
    let mut pixels: *mut CVPixelBuffer = null_mut();
    let mut format = null();
    let mut sample: *mut CMSampleBuffer = null_mut();
    // SAFETY: every out pointer is a live local, and each result is checked before use.
    unsafe {
        let made = CVPixelBufferCreate(
            None,
            WIDTH,
            HEIGHT,
            kCVPixelFormatType_32BGRA,
            None,
            NonNull::from(&mut pixels),
        );
        assert_eq!(made, 0);
        let pixels = retained(pixels);
        let described =
            CMVideoFormatDescriptionCreateForImageBuffer(None, &pixels, NonNull::from(&mut format));
        assert_eq!(described, 0);
        let format = retained(format.cast_mut());
        let mut timing = CMSampleTimingInfo {
            duration: CMTime::new(1, 30),
            presentationTimeStamp: CMTime::new(index, 30),
            decodeTimeStamp: kCMTimeInvalid,
        };
        let wrapped = CMSampleBuffer::create_ready_with_image_buffer(
            None,
            &pixels,
            &format,
            NonNull::from(&mut timing),
            NonNull::from(&mut sample),
        );
        assert_eq!(wrapped, 0);
    }
    retained(sample)
}

fn silence(index: i64) -> CFRetained<CMSampleBuffer> {
    const FRAMES: usize = 4410;
    let mut description = AudioStreamBasicDescription {
        mSampleRate: 44_100.0,
        mFormatID: u32::from_be_bytes(*b"lpcm"),
        mFormatFlags: 0b1100,
        mBytesPerPacket: 2,
        mFramesPerPacket: 1,
        mBytesPerFrame: 2,
        mChannelsPerFrame: 1,
        mBitsPerChannel: 16,
        mReserved: 0,
    };
    let mut format = null();
    let mut block: *mut CMBlockBuffer = null_mut();
    let mut sample: *mut CMSampleBuffer = null_mut();
    // SAFETY: every out pointer is a live local, and each result is checked before use.
    unsafe {
        let described = CMAudioFormatDescriptionCreate(
            None,
            NonNull::from(&mut description),
            0,
            null(),
            0,
            null::<c_void>(),
            None,
            NonNull::from(&mut format),
        );
        assert_eq!(described, 0);
        let format = retained(format.cast_mut());
        let allocated = CMBlockBuffer::create_with_memory_block(
            None,
            null_mut(),
            FRAMES * 2,
            None,
            null(),
            0,
            FRAMES * 2,
            kCMBlockBufferAssureMemoryNowFlag,
            NonNull::from(&mut block),
        );
        assert_eq!(allocated, 0);
        let block = retained(block);
        assert_eq!(CMBlockBuffer::fill_data_bytes(0, &block, 0, FRAMES * 2), 0);
        let wrapped = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            None,
            &block,
            &format,
            FRAMES as _,
            CMTime::new(index * FRAMES as i64, 44_100),
            null(),
            NonNull::from(&mut sample),
        );
        assert_eq!(wrapped, 0);
    }
    retained(sample)
}

fn record(writer: &mut Mp4Writer, frames: u64) {
    let mut index = 0;
    for _ in 0..1000 {
        if writer.frames() == frames {
            return;
        }
        let before = writer.frames();
        writer.append_video(&picture(index));
        if writer.frames() > before {
            index += 1;
        } else {
            thread::sleep(Duration::from_millis(5));
        }
    }
    panic!("the encoder took {} of {frames} frames", writer.frames());
}

fn has(data: &[u8], tag: &[u8; 4]) -> bool {
    data.windows(4).any(|window| window == tag)
}

#[test]
fn frames_become_an_h264_mp4_and_the_temporary_file_goes() {
    let mut writer = Mp4Writer::new(WIDTH as u32, HEIGHT as u32, false).expect("a writer");
    let path = writer.path().to_owned();
    record(&mut writer, 10);
    let data = writer.finish().expect("the movie is written");
    assert_eq!(&data[4..8], b"ftyp");
    assert!(has(&data, b"avc1"));
    assert!(!has(&data, b"mp4a"));
    assert!(!path.exists());
}

#[test]
fn audio_is_written_as_aac() {
    let mut writer = Mp4Writer::new(WIDTH as u32, HEIGHT as u32, true).expect("a writer");
    record(&mut writer, 1);
    for index in 0..3 {
        writer.append_audio(&silence(index));
        thread::sleep(Duration::from_millis(20));
    }
    record(&mut writer, 10);
    let data = writer.finish().expect("the movie is written");
    assert!(has(&data, b"avc1"));
    assert!(has(&data, b"mp4a"));
}

#[test]
fn a_cancelled_or_empty_recording_leaves_no_file() {
    let mut writer = Mp4Writer::new(WIDTH as u32, HEIGHT as u32, false).expect("a writer");
    let path = writer.path().to_owned();
    record(&mut writer, 2);
    drop(writer);
    assert!(!path.exists());

    let empty = Mp4Writer::new(WIDTH as u32, HEIGHT as u32, false).expect("a writer");
    let path = empty.path().to_owned();
    assert!(empty.finish().is_err());
    assert!(!path.exists());
}
