#![cfg(windows)]

use std::{
    process::Command,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use nsh_camera::{
    Camera, CameraDevice, CameraId, CameraPosition, PermissionState, PhotoOptions,
    RecordingOptions, Resolution, WindowsBackend,
};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{COINIT_MULTITHREADED, CoInitializeEx},
    },
    core::{HSTRING, Interface, w},
};

const NAME: &str = "nsh-camera virtual";
const SOURCE: &str = "{5B0F1C2E-7A4D-4E0B-9A51-3C6E2D7F8A10}";
const CONSENT: &str = r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam\NonPackaged";

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Virtual {
    camera: IMFVirtualCamera,
    _turn: MutexGuard<'static, ()>,
}

impl Virtual {
    fn plug_in() -> Self {
        let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: COM and Media Foundation stay started for the life of the test process.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .expect("COM");
            MFStartup(MF_VERSION, MFSTARTUP_FULL).expect("Media Foundation");
        }
        // SAFETY: static wide strings and no extra categories.
        let camera = unsafe {
            MFCreateVirtualCamera(
                MFVirtualCameraType_SoftwareCameraSource,
                MFVirtualCameraLifetime_Session,
                MFVirtualCameraAccess_CurrentUser,
                w!("nsh-camera virtual"),
                &HSTRING::from(SOURCE),
                None,
            )
        }
        .expect("create the virtual camera");
        // SAFETY: a freshly created camera with no callback.
        unsafe { camera.Start(None) }.expect("start the virtual camera");
        Self {
            camera,
            _turn: turn,
        }
    }

    fn unplug(&self) {
        // SAFETY: stopping and removing the camera this test created.
        unsafe {
            self.camera.Stop().expect("stop the virtual camera");
            self.camera.Remove().expect("remove the virtual camera");
        }
    }
}

impl Drop for Virtual {
    fn drop(&mut self) {
        // SAFETY: removing an already removed camera only returns an error.
        let _ = unsafe { self.camera.Remove() };
    }
}

fn camera() -> Camera {
    Camera::with_backend(Arc::new(WindowsBackend::system()))
}

fn find(camera: &Camera) -> Option<CameraId> {
    let devices = camera.devices().expect("list cameras");
    devices
        .into_iter()
        .find(|info| info.name.starts_with(NAME))
        .map(|info| {
            assert_eq!(info.position, CameraPosition::External);
            info.id
        })
}

fn wait_for(camera: &Camera) -> CameraId {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(id) = find(camera) {
            return id;
        }
        assert!(
            Instant::now() < deadline,
            "the virtual camera never appeared: {:?}",
            camera.devices()
        );
        thread::sleep(Duration::from_millis(250));
    }
}

fn open(camera: &Camera) -> CameraDevice {
    camera
        .open(&wait_for(camera))
        .expect("open the virtual camera")
}

fn is_red_over_blue(data: &[u8], width: usize, height: usize, order: [usize; 3]) {
    let pixel = |x: usize, y: usize| {
        let at = (y * width + x) * 4;
        order.map(|channel| data[at + channel])
    };
    let [red, green, blue] = pixel(width / 2, height / 4);
    assert!(
        red > 180 && green < 80 && blue < 80,
        "top is {red},{green},{blue}"
    );
    let [red, green, blue] = pixel(width / 2, height * 3 / 4);
    assert!(
        blue > 180 && green < 80 && red < 80,
        "bottom is {red},{green},{blue}"
    );
}

fn jpeg_size(data: &[u8]) -> (u32, u32) {
    assert_eq!(&data[..2], &[0xFF, 0xD8], "not a JPEG");
    let mut at = 2;
    while at + 9 < data.len() {
        assert_eq!(data[at], 0xFF, "broken JPEG marker");
        let marker = data[at + 1];
        let length = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        if matches!(marker, 0xC0..=0xC2) {
            let height = u16::from_be_bytes([data[at + 5], data[at + 6]]);
            let width = u16::from_be_bytes([data[at + 7], data[at + 8]]);
            return (width.into(), height.into());
        }
        at += 2 + length;
    }
    panic!("no frame header in the JPEG");
}

struct Movie {
    frames: u32,
    seconds: f64,
    size: (u32, u32),
    audio: bool,
}

fn decode(data: &[u8]) -> Movie {
    assert_eq!(&data[4..8], b"ftyp", "not an MP4");
    let path = std::env::temp_dir().join(format!("windows-camera-test-{}.mp4", std::process::id()));
    std::fs::write(&path, data).expect("write the movie");
    let movie = read_movie(&HSTRING::from(path.as_os_str()));
    std::fs::remove_file(&path).expect("remove the movie");
    movie
}

fn read_movie(path: &HSTRING) -> Movie {
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    // SAFETY: a synchronous source reader over a file this test wrote.
    unsafe {
        let mut settings = None;
        MFCreateAttributes(&mut settings, 1).expect("attributes");
        let settings = settings.expect("attributes");
        settings
            .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
            .expect("video processing");
        let reader = MFCreateSourceReaderFromURL(path, &settings).expect("open the movie");
        let audio = reader
            .GetNativeMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, 0)
            .is_ok();
        let output = MFCreateMediaType().expect("type");
        output
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .expect("major");
        output
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .expect("subtype");
        reader
            .SetCurrentMediaType(video, None, &output)
            .expect("decode to RGB");
        let size = reader
            .GetCurrentMediaType(video)
            .and_then(|kind| kind.GetUINT64(&MF_MT_FRAME_SIZE))
            .expect("size");
        let size = ((size >> 32) as u32, size as u32);

        let mut frames = 0;
        let mut last = 0;
        loop {
            let mut flags = 0;
            let mut time = 0;
            let mut sample = None;
            reader
                .ReadSample(
                    video,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
                .expect("read a frame");
            if let Some(sample) = sample {
                frames += 1;
                last = time;
                if frames == 1 {
                    check_colors(&sample, size);
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        Movie {
            frames,
            seconds: last as f64 / 10_000_000.0,
            size,
            audio,
        }
    }
}

fn check_colors(sample: &IMFSample, (width, height): (u32, u32)) {
    // SAFETY: the 2D buffer is locked while its rows are copied, then unlocked.
    unsafe {
        let buffer = sample.GetBufferByIndex(0).expect("buffer");
        let flat: IMF2DBuffer = buffer.cast().expect("2D buffer");
        let mut first = std::ptr::null_mut();
        let mut pitch = 0;
        flat.Lock2D(&mut first, &mut pitch).expect("lock");
        let mut top_down = Vec::new();
        for row in 0..height as isize {
            top_down.extend_from_slice(std::slice::from_raw_parts(
                first.offset(row * pitch as isize),
                width as usize * 4,
            ));
        }
        flat.Unlock2D().expect("unlock");
        is_red_over_blue(&top_down, width as usize, height as usize, [2, 1, 0]);
    }
}

fn leftover_movies() -> usize {
    let prefix = format!("nsh-camera-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .expect("temp directory")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .count()
}

#[test]
fn lists_previews_and_takes_photos() {
    let _plugged = Virtual::plug_in();
    let camera = camera();
    assert_eq!(camera.permission(), Ok(PermissionState::Granted));
    assert_eq!(camera.request_permission(), Ok(PermissionState::Granted));
    let device = open(&camera);

    let preview = device.start_preview().expect("preview");
    let frame = preview.next_frame().expect("first frame");
    assert_eq!(
        frame.resolution,
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(frame.data.len(), 1280 * 720 * 4);
    assert_eq!(frame.data[3], 255);
    assert_eq!(frame.orientation, nsh_camera::Orientation::LandscapeLeft);
    is_red_over_blue(&frame.data, 1280, 720, [0, 1, 2]);

    let photo = device
        .capture_photo(&PhotoOptions::default())
        .expect("photo");
    assert_eq!(photo.mime, "image/jpeg");
    assert_eq!(jpeg_size(&photo.data), (1280, 720));

    let small = device
        .capture_photo(&PhotoOptions {
            resolution: Some(Resolution {
                width: 640,
                height: 480,
            }),
            mime: Some("image/jpeg"),
        })
        .expect("small photo");
    assert_eq!(jpeg_size(&small.data), (640, 480));

    for options in [
        PhotoOptions {
            resolution: Some(Resolution {
                width: 800,
                height: 600,
            }),
            mime: None,
        },
        PhotoOptions {
            resolution: None,
            mime: Some("image/png"),
        },
    ] {
        let error = device.capture_photo(&options).expect_err("unsupported");
        assert_eq!(error.code(), "ERR_CAMERA_FORMAT_UNSUPPORTED");
    }

    match device.capture_photo(&PhotoOptions {
        resolution: None,
        mime: Some("image/heif"),
    }) {
        Ok(photo) => {
            println!("HEIF codec present: {} bytes", photo.data.len());
            assert_eq!(&photo.data[4..8], b"ftyp");
        }
        Err(error) => {
            println!("no HEIF codec on this machine: {error}");
            assert_eq!(error.code(), "ERR_CAMERA_FORMAT_UNSUPPORTED");
        }
    }

    preview.close().expect("close preview");
    device.close().expect("close device");
    let again = open(&camera);
    drop(again);
    open(&camera).close().expect("reopen after a drop");
}

#[test]
fn records_mp4() {
    let _plugged = Virtual::plug_in();
    let camera = camera();
    let device = open(&camera);

    let session = device
        .start_recording(&RecordingOptions::default())
        .expect("record");
    let second = device
        .start_recording(&RecordingOptions::default())
        .err()
        .expect("one recording at a time");
    assert_eq!(second.code(), "ERR_CAMERA_IN_PROGRESS");
    thread::sleep(Duration::from_secs(2));
    let recording = session.stop().expect("stop");
    assert_eq!(recording.mime, "video/mp4");
    let movie = decode(&recording.data);
    assert_eq!(movie.size, (1280, 720));
    assert!(!movie.audio);
    assert!(movie.frames > 20, "{} frames", movie.frames);
    assert!(movie.seconds > 1.0, "{} s", movie.seconds);

    let session = device
        .start_recording(&RecordingOptions {
            resolution: Some(Resolution {
                width: 640,
                height: 480,
            }),
            fps: Some(10),
            ..RecordingOptions::default()
        })
        .expect("record small and slow");
    thread::sleep(Duration::from_secs(3));
    let movie = decode(&session.stop().expect("stop").data);
    assert_eq!(movie.size, (640, 480));
    assert!((10..=34).contains(&movie.frames), "{} frames", movie.frames);

    let at_once = device
        .start_recording(&RecordingOptions {
            orientation: Some(nsh_camera::Orientation::LandscapeLeft),
            ..RecordingOptions::default()
        })
        .expect("record");
    assert!(!at_once.stop().expect("stop at once").data.is_empty());

    let cancelled = device
        .start_recording(&RecordingOptions::default())
        .expect("record");
    cancelled.cancel().expect("cancel");

    match device.start_recording(&RecordingOptions {
        audio: true,
        ..RecordingOptions::default()
    }) {
        Ok(session) => {
            thread::sleep(Duration::from_secs(2));
            assert!(decode(&session.stop().expect("stop with audio").data).audio);
        }
        Err(error) => {
            println!("no microphone on this machine: {error}");
            assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
        }
    }

    for (options, code) in [
        (
            RecordingOptions {
                fps: Some(240),
                ..RecordingOptions::default()
            },
            "ERR_CAMERA_FORMAT_UNSUPPORTED",
        ),
        (
            RecordingOptions {
                orientation: Some(nsh_camera::Orientation::PortraitUp),
                ..RecordingOptions::default()
            },
            "ERR_CAMERA_ORIENTATION_UNSUPPORTED",
        ),
    ] {
        let error = device.start_recording(&options).err().expect("refused");
        assert_eq!(error.code(), code);
    }

    device.close().expect("close");
    assert_eq!(leftover_movies(), 0);
}

fn reg(arguments: &[&str]) -> bool {
    Command::new("reg")
        .args(arguments)
        .status()
        .expect("run reg")
        .success()
}

struct PrivacyOff;

impl PrivacyOff {
    fn switch() -> Self {
        assert!(reg(&[
            "add", CONSENT, "/v", "Value", "/t", "REG_SZ", "/d", "Deny", "/f"
        ]));
        Self
    }
}

impl Drop for PrivacyOff {
    fn drop(&mut self) {
        reg(&[
            "add", CONSENT, "/v", "Value", "/t", "REG_SZ", "/d", "Allow", "/f",
        ]);
    }
}

#[test]
fn the_privacy_switch_denies_the_camera() {
    let _plugged = Virtual::plug_in();
    let camera = camera();
    let id = wait_for(&camera);
    let off = PrivacyOff::switch();

    assert_eq!(camera.permission(), Ok(PermissionState::Denied));
    let error = camera.request_permission().expect_err("switched off");
    assert_eq!(error.code(), "ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED");
    let error = camera.open(&id).err().expect("open while off");
    assert_eq!(error.code(), "ERR_CAMERA_PERMISSION_DENIED");

    drop(off);
    assert_eq!(camera.permission(), Ok(PermissionState::Granted));
    camera
        .open(&id)
        .expect("open again")
        .close()
        .expect("close");
}

#[test]
fn unplugging_interrupts_the_recording() {
    let plugged = Virtual::plug_in();
    let camera = camera();
    let id = wait_for(&camera);
    let device = camera.open(&id).expect("open");
    let preview = device.start_preview().expect("preview");
    preview.next_frame().expect("frame");
    let session = device
        .start_recording(&RecordingOptions::default())
        .expect("record");
    thread::sleep(Duration::from_secs(1));

    plugged.unplug();

    let deadline = Instant::now() + Duration::from_secs(30);
    let error = loop {
        match preview.next_frame() {
            Err(error) => break error,
            Ok(_) => assert!(Instant::now() < deadline, "frames kept coming"),
        }
        thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
    let error = session.stop().expect_err("interrupted");
    assert_eq!(error.code(), "ERR_CAMERA_INTERRUPTED");
    let error = device
        .capture_photo(&PhotoOptions::default())
        .expect_err("gone");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
    device.close().expect("close an unplugged camera");
    assert_eq!(find(&camera), None);
    let error = camera.open(&id).err().expect("open an unplugged camera");
    assert_eq!(error.code(), "ERR_CAMERA_NOT_AVAILABLE");
    assert_eq!(leftover_movies(), 0);
}
