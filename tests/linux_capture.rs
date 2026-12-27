#![cfg(target_os = "linux")]

use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

use nsh_camera::{
    Camera, CameraDevice, CameraError, CameraId, CameraPosition, ErrorKind, Frame, Orientation,
    PermissionState, Photo, PhotoOptions, PreviewStream, RecordingOptions, Resolution,
};

fn node(variable: &str) -> CameraId {
    CameraId(env::var(variable).unwrap_or_else(|_| panic!("{variable} names a camera node")))
}

fn keep(name: &str, data: &[u8]) {
    let folder = PathBuf::from(env::var("NSH_CAMERA_OUT").expect("NSH_CAMERA_OUT is a folder"));
    fs::write(folder.join(name), data).expect("the file is written");
}

fn leftovers() -> Vec<PathBuf> {
    let prefix = format!("nsh-camera-{}-", std::process::id());
    fs::read_dir(env::temp_dir())
        .expect("the temporary folder")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .map(|entry| entry.path())
        .collect()
}

fn size(width: u32, height: u32) -> Resolution {
    Resolution { width, height }
}

fn at(resolution: Resolution) -> PhotoOptions {
    PhotoOptions {
        resolution: Some(resolution),
        mime: None,
    }
}

fn code<T>(answer: Result<T, CameraError>) -> ErrorKind {
    match answer {
        Ok(_) => panic!("the call succeeded"),
        Err(error) => error.kind(),
    }
}

fn jpeg_size(data: &[u8]) -> Resolution {
    assert_eq!(&data[..2], [0xFF, 0xD8], "a JPEG starts with its marker");
    let mut at = 2;
    loop {
        let marker = data[at + 1];
        let length = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        if (0xC0..=0xC3).contains(&marker) {
            let height = u16::from_be_bytes([data[at + 5], data[at + 6]]);
            let width = u16::from_be_bytes([data[at + 7], data[at + 8]]);
            return size(width.into(), height.into());
        }
        at += 2 + length;
    }
}

fn check_photo(photo: &Photo, resolution: &Resolution) {
    assert_eq!(photo.mime, "image/jpeg");
    assert_eq!(&photo.resolution, resolution);
    assert_eq!(&jpeg_size(&photo.data), resolution);
    assert_eq!(photo.orientation, Orientation::LandscapeLeft);
}

fn frame_of(preview: &PreviewStream) -> Frame {
    let frame = preview.next_frame().expect("a frame");
    let pixels = frame.resolution.width as usize * frame.resolution.height as usize;
    assert_eq!(frame.data.len(), pixels * 4);
    frame
}

fn two_different_frames(preview: &PreviewStream) -> Frame {
    let first = frame_of(preview);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        sleep(Duration::from_millis(100));
        let next = frame_of(preview);
        if next.data != first.data {
            return next;
        }
        assert!(Instant::now() < deadline, "the preview never changed");
    }
}

fn record(device: &CameraDevice, options: &RecordingOptions, name: &str, resolution: &Resolution) {
    let session = device.start_recording(options).expect("recording starts");
    assert_eq!(session.orientation(), Orientation::LandscapeLeft);
    sleep(Duration::from_secs(3));
    let recording = session.stop().expect("recording stops");
    assert_eq!(recording.mime, "video/mp4");
    assert_eq!(&recording.resolution, resolution);
    assert_eq!(&recording.data[4..8], b"ftyp");
    keep(name, &recording.data);
    assert_eq!(code(session.stop()), ErrorKind::AlreadyResolved);
    assert_eq!(leftovers(), Vec::<PathBuf>::new());
}

#[test]
#[ignore = "needs the v4l2loopback cameras the CI job sets up"]
fn loopback_cameras_give_photos_frames_and_recordings() {
    let camera = Camera::new();
    assert_eq!(
        camera.permission().expect("permission"),
        PermissionState::Granted
    );
    assert_eq!(
        camera.request_permission().expect("request"),
        PermissionState::Granted
    );
    let listed = camera.devices().expect("devices");
    let full = size(640, 480);
    for (variable, kind) in [("NSH_CAMERA_RAW", "raw"), ("NSH_CAMERA_MJPG", "mjpg")] {
        let id = node(variable);
        let info = listed
            .iter()
            .find(|info| info.id == id)
            .unwrap_or_else(|| panic!("{id:?} is listed in {listed:?}"));
        assert!(info.name.contains(kind), "the card label is the name");
        assert_eq!(info.position, CameraPosition::External);

        let device = camera.open(&id).expect("the camera opens");
        let photo = device
            .capture_photo(&PhotoOptions::default())
            .expect("a photo");
        check_photo(&photo, &full);
        keep(&format!("{kind}.jpg"), &photo.data);

        let preview = device.start_preview().expect("a preview");
        let frame = two_different_frames(&preview);
        assert_eq!(frame.resolution, full);

        let same = device
            .capture_photo(&at(full.clone()))
            .expect("the size the camera has");
        check_photo(&same, &full);
        assert_eq!(
            code(device.capture_photo(&at(size(1234, 566)))),
            ErrorKind::FormatUnsupported
        );
        assert_eq!(
            code(device.capture_photo(&PhotoOptions {
                resolution: None,
                mime: Some("image/heif"),
            })),
            ErrorKind::FormatUnsupported
        );
        assert_eq!(
            code(device.start_recording(&RecordingOptions {
                orientation: Some(Orientation::PortraitUp),
                ..RecordingOptions::default()
            })),
            ErrorKind::OrientationUnsupported
        );
        assert_eq!(
            code(device.start_recording(&RecordingOptions {
                fps: Some(47),
                ..RecordingOptions::default()
            })),
            ErrorKind::FormatUnsupported
        );

        record(
            &device,
            &RecordingOptions::default(),
            &format!("{kind}-silent.mp4"),
            &full,
        );
        record(
            &device,
            &RecordingOptions {
                audio: true,
                orientation: Some(Orientation::LandscapeLeft),
                fps: Some(30),
                resolution: Some(full.clone()),
                ..RecordingOptions::default()
            },
            &format!("{kind}-sound.mp4"),
            &full,
        );

        let session = device
            .start_recording(&RecordingOptions::default())
            .expect("recording starts");
        assert_eq!(
            code(device.start_recording(&RecordingOptions::default())),
            ErrorKind::InProgress
        );
        check_photo(
            &device
                .capture_photo(&PhotoOptions::default())
                .expect("a photo while recording"),
            &full,
        );
        frame_of(&preview);
        session.cancel().expect("cancelled");
        assert_eq!(code(session.stop()), ErrorKind::AlreadyResolved);
        assert_eq!(leftovers(), Vec::<PathBuf>::new());

        drop(
            device
                .start_recording(&RecordingOptions::default())
                .expect("a recording to drop"),
        );
        assert_eq!(leftovers(), Vec::<PathBuf>::new());

        let session = device
            .start_recording(&RecordingOptions::default())
            .expect("recording starts");
        device.close().expect("closes");
        assert_eq!(code(preview.next_frame()), ErrorKind::NotAvailable);
        assert_eq!(code(session.stop()), ErrorKind::Interrupted);
        assert_eq!(leftovers(), Vec::<PathBuf>::new());

        let again = camera.open(&id).expect("opens after close");
        drop(again);
        camera.open(&id).expect("opens after a drop");
    }
    assert_eq!(
        code(camera.open(&CameraId("/dev/video99".to_owned()))),
        ErrorKind::NotAvailable
    );
    assert_eq!(
        code(camera.open(&CameraId("/dev/null".to_owned()))),
        ErrorKind::NotAvailable
    );
}

#[test]
#[ignore = "needs the vivid virtual camera the CI job sets up"]
fn a_vivid_camera_switches_modes_reports_busy_and_unplug() {
    let camera = Camera::new();
    let id = node("NSH_CAMERA_VIVID");
    let device = camera.open(&id).expect("vivid opens");
    let preview = device.start_preview().expect("a preview");

    for wanted in [size(1280, 720), size(640, 480)] {
        let photo = device
            .capture_photo(&at(wanted.clone()))
            .expect("a photo at another size");
        check_photo(&photo, &wanted);
        assert_eq!(two_different_frames(&preview).resolution, wanted);
    }

    assert_eq!(code(camera.open(&id)), ErrorKind::DeviceBusy);
    frame_of(&preview);

    let small = size(320, 180);
    record(
        &device,
        &RecordingOptions {
            resolution: Some(small.clone()),
            ..RecordingOptions::default()
        },
        "vivid.mp4",
        &small,
    );
    assert_eq!(frame_of(&preview).resolution, small);

    let session = device
        .start_recording(&RecordingOptions::default())
        .expect("recording starts");
    assert_eq!(
        code(device.capture_photo(&at(size(1280, 720)))),
        ErrorKind::FormatUnsupported
    );
    let unplugged = Command::new("v4l2-ctl")
        .args(["-d", &id.0, "-c", "disconnect=1"])
        .status()
        .expect("v4l2-ctl runs");
    assert!(unplugged.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    let lost = loop {
        match preview.next_frame() {
            Err(error) => break error.kind(),
            Ok(_) => assert!(Instant::now() < deadline, "the unplug was never seen"),
        }
        sleep(Duration::from_millis(100));
    };
    assert_eq!(lost, ErrorKind::NotAvailable);
    assert_eq!(code(session.stop()), ErrorKind::Interrupted);
    assert_eq!(leftovers(), Vec::<PathBuf>::new());
    device.close().expect("closes");
}

#[test]
#[ignore = "needs the CI job to take the sound server away"]
fn without_a_microphone_a_recording_with_sound_is_not_available() {
    let device = Camera::new()
        .open(&node("NSH_CAMERA_RAW"))
        .expect("the camera opens");
    let with_sound = RecordingOptions {
        audio: true,
        ..RecordingOptions::default()
    };
    assert_eq!(
        code(device.start_recording(&with_sound)),
        ErrorKind::NotAvailable
    );
    record(
        &device,
        &RecordingOptions::default(),
        "no-microphone.mp4",
        &size(640, 480),
    );
}

#[test]
#[ignore = "needs the CI job to remove the H.264 encoders"]
fn without_an_h264_encoder_a_recording_is_format_unsupported() {
    let device = Camera::new()
        .open(&node("NSH_CAMERA_RAW"))
        .expect("the camera opens");
    let photo = device
        .capture_photo(&PhotoOptions::default())
        .expect("a photo still works");
    check_photo(&photo, &size(640, 480));
    assert_eq!(
        code(device.start_recording(&RecordingOptions::default())),
        ErrorKind::FormatUnsupported
    );
    assert_eq!(leftovers(), Vec::<PathBuf>::new());
}

#[test]
#[ignore = "needs camera nodes this user may not open, as the CI job sets up"]
fn a_camera_this_user_may_not_open_is_denied() {
    let camera = Camera::new();
    assert_eq!(
        camera.permission().expect("permission"),
        PermissionState::Denied
    );
    assert_eq!(
        code(camera.request_permission()),
        ErrorKind::PermissionPermanentlyDenied
    );
    assert_eq!(code(camera.devices()), ErrorKind::PermissionDenied);
    assert_eq!(
        code(camera.open(&node("NSH_CAMERA_RAW"))),
        ErrorKind::PermissionDenied
    );
}
