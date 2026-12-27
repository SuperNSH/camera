use std::{
    collections::HashSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    sync::{Arc, Once},
    thread,
    time::{Duration, Instant},
};

use nsh::permissions::{self, Permission};
use nsh_camera::{
    AndroidBackend, Backend, Camera, CameraDevice, CameraError, CameraId, CameraInfo,
    CameraPosition, ErrorKind, Frame, Orientation, PermissionState, Photo, PhotoOptions,
    RecordingOptions, Resolution,
};

const FILES: &str = "/data/data/dev.supernsh.camera.check/files";
const CACHE: &str = "/data/data/dev.supernsh.camera.check/cache";
const HOST_ACTION: Duration = Duration::from_secs(90);

type Checked<T = ()> = Result<T, String>;

pub(crate) fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        thread::spawn(|| match run() {
            Ok(()) => log::info!("CHECK DONE"),
            Err(failure) => log::info!("CHECK FAIL {failure}"),
        });
    });
}

fn passed(step: &str) {
    log::info!("CHECK ok {step}");
}

fn ask_host(action: &str) {
    log::info!("CHECK ASK {action}");
}

fn ensure(condition: bool, what: impl Into<String>) -> Checked {
    if condition { Ok(()) } else { Err(what.into()) }
}

fn ok<T>(step: &str, result: Result<T, CameraError>) -> Checked<T> {
    result.map_err(|error| format!("{step}: {} {:?}", error.code(), error.status()))
}

fn fails<T>(step: &str, result: Result<T, CameraError>, kind: ErrorKind) -> Checked {
    match result {
        Ok(_) => Err(format!("{step}: succeeded, wanted {}", kind.code())),
        Err(error) => ensure(
            error.kind() == kind,
            format!("{step}: {}, wanted {}", error.code(), kind.code()),
        ),
    }?;
    passed(step);
    Ok(())
}

fn until<T>(step: &str, mut attempt: impl FnMut() -> Option<T>) -> Checked<T> {
    let deadline = Instant::now() + HOST_ACTION;
    loop {
        if let Some(value) = attempt() {
            return Ok(value);
        }
        ensure(Instant::now() < deadline, format!("{step}: timed out"))?;
        thread::sleep(Duration::from_millis(500));
    }
}

fn save(name: &str, data: &[u8]) -> Checked {
    fs::create_dir_all(FILES)
        .and_then(|()| fs::write(Path::new(FILES).join(name), data))
        .map_err(|error| format!("write {name}: {error}"))
}

fn check_jpeg(step: &str, photo: &Photo) -> Checked {
    log::info!(
        "CHECK {step}: {}x{} {:?} {} bytes",
        photo.resolution.width,
        photo.resolution.height,
        photo.orientation,
        photo.data.len()
    );
    ensure(
        photo.mime == "image/jpeg" && photo.data.starts_with(&[0xFF, 0xD8, 0xFF]),
        format!("{step}: not a JPEG"),
    )
}

fn audio() -> RecordingOptions {
    RecordingOptions {
        audio: true,
        ..RecordingOptions::default()
    }
}

fn temporary_files() -> usize {
    fs::read_dir(CACHE).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("nsh-camera-")
            })
            .count()
    })
}

fn open(camera: &Camera, id: &CameraId) -> Checked<CameraDevice> {
    ok("open", camera.open(id))
}

fn frames(device: &CameraDevice, step: &str) -> Checked<Vec<Frame>> {
    let preview = ok(step, device.start_preview())?;
    let mut frames = Vec::new();
    for _ in 0..12 {
        frames.push(ok(step, preview.next_frame())?);
        thread::sleep(Duration::from_millis(200));
    }
    ok(step, preview.close())?;
    fails(
        "a closed preview has no frames",
        preview.next_frame(),
        ErrorKind::AlreadyResolved,
    )?;
    Ok(frames)
}

fn permissions_flow(camera: &Camera, first: &CameraId) -> Checked {
    ensure(
        camera.permission() == Ok(PermissionState::NotDetermined),
        format!("fresh install: {:?}", camera.permission()),
    )?;
    passed("permission is not determined on a fresh install");
    fails(
        "open without permission",
        camera.open(first),
        ErrorKind::PermissionDenied,
    )?;
    ask_host("deny");
    fails(
        "first refusal",
        camera.request_permission(),
        ErrorKind::PermissionDenied,
    )?;
    ensure(
        camera.permission() == Ok(PermissionState::Denied),
        format!("after a refusal: {:?}", camera.permission()),
    )?;
    ask_host("deny");
    fails(
        "second refusal",
        camera.request_permission(),
        ErrorKind::PermissionPermanentlyDenied,
    )?;
    fails(
        "asking after a permanent refusal",
        camera.request_permission(),
        ErrorKind::PermissionPermanentlyDenied,
    )?;
    ask_host("grant-camera");
    until("camera grant", || {
        (camera.permission() == Ok(PermissionState::Granted)).then_some(())
    })?;
    ensure(
        camera.request_permission() == Ok(PermissionState::Granted),
        "request after the grant",
    )?;
    passed("permission granted");

    let device = open(camera, first)?;
    ask_host("deny");
    fails(
        "recording with a refused microphone",
        device.start_recording(&audio()),
        ErrorKind::MicPermissionDenied,
    )?;
    ask_host("grant-microphone");
    until("microphone grant", || {
        (permissions::state("android.permission.RECORD_AUDIO") == Ok(Permission::Granted))
            .then_some(())
    })?;
    ok("close", device.close())
}

fn photos(camera: &Camera, found: &[CameraInfo]) -> Checked {
    for info in found {
        let device = open(camera, &info.id)?;
        let photo = ok("photo", device.capture_photo(&PhotoOptions::default()))?;
        check_jpeg(&info.name, &photo)?;
        ensure(
            photo.orientation == Orientation::PortraitUp,
            format!("held upright, got {:?}", photo.orientation),
        )?;
        let name = if info.position == CameraPosition::Front {
            "photo-front.jpg"
        } else {
            "photo-back.jpg"
        };
        save(name, &photo.data)?;
        ok("close", device.close())?;
        passed(&format!("photo from {}", info.name));
    }

    let device = open(camera, &found[0].id)?;
    let wanted = Resolution {
        width: 640,
        height: 480,
    };
    let small = ok(
        "photo at 640x480",
        device.capture_photo(&PhotoOptions {
            resolution: Some(wanted.clone()),
            mime: Some("image/jpeg"),
        }),
    )?;
    check_jpeg("640x480", &small)?;
    let turned = Resolution {
        width: wanted.height,
        height: wanted.width,
    };
    ensure(
        small.resolution == wanted || small.resolution == turned,
        format!("asked for 640x480, got {:?}", small.resolution),
    )?;
    passed("photo at a chosen resolution");
    fails(
        "a resolution the camera lacks",
        device.capture_photo(&PhotoOptions {
            resolution: Some(Resolution {
                width: 3,
                height: 5,
            }),
            mime: None,
        }),
        ErrorKind::FormatUnsupported,
    )?;
    fails(
        "a second open",
        camera.open(&found[0].id),
        ErrorKind::DeviceBusy,
    )?;
    let other = Camera::with_backend(Arc::new(AndroidBackend::system()));
    fails(
        "another instance cannot take an open camera",
        other.open(&found[0].id),
        ErrorKind::DeviceBusy,
    )?;
    drop(other);
    let still = ok(
        "photo after another instance is gone",
        device.capture_photo(&PhotoOptions::default()),
    )?;
    check_jpeg("after another instance", &still)?;
    passed("disposing one instance leaves the other's camera open");
    ok("close", device.close())?;
    fails(
        "an unknown camera",
        camera.open(&CameraId("99".to_owned())),
        ErrorKind::NotAvailable,
    )?;
    fails(
        "a photo after close",
        device.capture_photo(&PhotoOptions::default()),
        ErrorKind::AlreadyResolved,
    )
}

fn preview(camera: &Camera, id: &CameraId) -> Checked {
    let device = open(camera, id)?;
    let seen = frames(&device, "preview")?;
    let mut distinct = HashSet::new();
    for frame in &seen {
        let size = &frame.resolution;
        ensure(
            frame.data.len() == size.width as usize * size.height as usize * 4,
            "a frame is tightly packed RGBA",
        )?;
        ensure(size.height > size.width, format!("upright frame: {size:?}"))?;
        let mut hasher = DefaultHasher::new();
        frame.data.hash(&mut hasher);
        distinct.insert(hasher.finish());
    }
    ensure(
        distinct.len() >= 3,
        format!("only {} distinct preview frames", distinct.len()),
    )?;
    let last = &seen[seen.len() - 1];
    log::info!(
        "CHECK frame {}x{}, {} distinct of {}",
        last.resolution.width,
        last.resolution.height,
        distinct.len(),
        seen.len()
    );
    save("frame.rgba", &last.data)?;
    save(
        "frame.size",
        format!("{}x{}", last.resolution.width, last.resolution.height).as_bytes(),
    )?;
    passed("preview frames");
    ok("close", device.close())
}

fn recording(camera: &Camera, id: &CameraId) -> Checked {
    let device = open(camera, id)?;
    let session = ok("start recording", device.start_recording(&audio()))?;
    fails(
        "a second recording",
        device.start_recording(&audio()),
        ErrorKind::InProgress,
    )?;
    thread::sleep(Duration::from_secs(2));
    let during = ok(
        "photo while recording",
        device.capture_photo(&PhotoOptions::default()),
    )?;
    check_jpeg("while recording", &during)?;
    thread::sleep(Duration::from_secs(1));
    let clip = ok("stop", session.stop())?;
    log::info!(
        "CHECK clip {}x{}, {} bytes",
        clip.resolution.width,
        clip.resolution.height,
        clip.data.len()
    );
    ensure(clip.mime == "video/mp4", "clip mime")?;
    save("clip.mp4", &clip.data)?;
    passed("recording with audio");
    fails("a second stop", session.stop(), ErrorKind::AlreadyResolved)?;

    let session = ok(
        "locked recording",
        device.start_recording(&RecordingOptions {
            resolution: Some(Resolution {
                width: 640,
                height: 480,
            }),
            fps: None,
            mime: Some("video/mp4"),
            audio: false,
            orientation: Some(Orientation::LandscapeLeft),
        }),
    )?;
    ensure(
        session.orientation() == Orientation::LandscapeLeft,
        "locked orientation",
    )?;
    thread::sleep(Duration::from_millis(300));
    let short = ok("stop a short recording", session.stop())?;
    save("short.mp4", &short.data)?;
    passed("short silent recording with a locked orientation");

    let session = ok("record to cancel", device.start_recording(&audio()))?;
    ok("cancel", session.cancel())?;
    drop(ok("record to drop", device.start_recording(&audio()))?);
    ensure(
        temporary_files() == 0,
        format!("{} temporary files left", temporary_files()),
    )?;
    passed("no temporary file is left");
    ok("close", device.close())?;

    let device = open(camera, id)?;
    drop(device);
    let device = open(camera, id)?;
    passed("dropping a device releases the camera");
    ok("close", device.close())
}

fn rotation(camera: &Camera, id: &CameraId) -> Checked {
    let device = open(camera, id)?;
    ask_host("rotate");
    let turned = until("rotation", || {
        let photo = device.capture_photo(&PhotoOptions::default()).ok()?;
        (photo.orientation != Orientation::PortraitUp).then_some(photo)
    })?;
    log::info!("CHECK turned to {:?}", turned.orientation);
    save("photo-turned.jpg", &turned.data)?;
    let preview = ok("preview", device.start_preview())?;
    let size = ok("turned frame", preview.next_frame())?.resolution;
    ensure(
        size.width > size.height,
        format!("landscape frame: {size:?}"),
    )?;
    ok("close preview", preview.close())?;
    passed("photos and frames follow the display rotation");
    ask_host("unrotate");
    until("rotation back", || {
        let photo = device.capture_photo(&PhotoOptions::default()).ok()?;
        (photo.orientation == Orientation::PortraitUp).then_some(())
    })?;
    ok("close", device.close())
}

fn background(camera: &Camera, id: &CameraId) -> Checked {
    let device = open(camera, id)?;
    let preview = ok("preview", device.start_preview())?;
    let session = ok("record", device.start_recording(&audio()))?;
    thread::sleep(Duration::from_secs(1));
    ask_host("home");
    until("background", || {
        let error = device.capture_photo(&PhotoOptions::default()).err()?;
        (error.kind() == ErrorKind::Interrupted).then_some(())
    })?;
    fails(
        "stop after going to the background",
        session.stop(),
        ErrorKind::Interrupted,
    )?;
    ensure(temporary_files() == 0, "the interrupted file is deleted")?;
    ask_host("front");
    let photo = until("return to the front", || {
        device.capture_photo(&PhotoOptions::default()).ok()
    })?;
    check_jpeg("after returning", &photo)?;
    ok("frame after returning", preview.next_frame())?;
    passed("the camera comes back with the app");
    ok("close preview", preview.close())?;
    ok("close", device.close())
}

fn run() -> Checked {
    let backend = AndroidBackend::system();
    let found = ok("devices", backend.devices())?;
    for info in &found {
        log::info!("CHECK camera {} {:?}", info.name, info.position);
    }
    ensure(found.len() >= 2, format!("{} cameras", found.len()))?;
    let camera = Camera::with_backend(Arc::new(backend));
    let first = found
        .iter()
        .find(|info| info.position == CameraPosition::Back)
        .ok_or("no back camera")?
        .id
        .clone();
    passed("cameras listed");

    permissions_flow(&camera, &first)?;
    photos(&camera, &found)?;
    preview(&camera, &first)?;
    recording(&camera, &first)?;
    rotation(&camera, &first)?;
    background(&camera, &first)
}
