use std::{env, fs, process, thread, time::Duration};

use nsh_camera::{
    Camera, CameraError, CameraPosition, ErrorKind, Orientation, PermissionState, PhotoOptions,
    RecordingOptions,
};

fn main() {
    match thread::spawn(check).join() {
        Ok(Ok(())) => {}
        Ok(Err(error)) => println!("failed: {} {:?}", error.code(), error.status()),
        Err(_) => println!("failed: the check stopped unexpectedly"),
    }
    println!("temporary files removed after the check: {}", sweep());
}

fn check() -> Result<(), CameraError> {
    let camera = Camera::new();
    if camera.request_permission()? != PermissionState::Granted {
        println!("camera permission: not granted");
        return Ok(());
    }
    let cameras = camera.devices()?;
    let sides: Vec<_> = cameras.iter().map(|found| side(found.position)).collect();
    println!("cameras: {} [{}]", cameras.len(), sides.join(", "));
    let chosen = cameras
        .iter()
        .find(|found| found.position != CameraPosition::External)
        .or(cameras.first())
        .ok_or(CameraError::new(ErrorKind::NotAvailable))?;
    let device = camera.open(&chosen.id)?;

    let photo = device.capture_photo(&PhotoOptions::default())?;
    println!(
        "photo: {} {}x{} {} {} bytes",
        photo.mime,
        photo.resolution.width,
        photo.resolution.height,
        turn(photo.orientation),
        photo.data.len()
    );
    drop(photo);

    let session = device.start_recording(&RecordingOptions {
        audio: true,
        ..RecordingOptions::default()
    })?;
    let orientation = session.orientation();
    thread::sleep(Duration::from_secs(3));
    let clip = session.stop()?;
    println!(
        "recording: {} {}x{} {} {} bytes, {} s, sound track: {}",
        clip.mime,
        clip.resolution.width,
        clip.resolution.height,
        turn(orientation),
        clip.data.len(),
        seconds(&clip.data).map_or("unknown".into(), |length| format!("{length:.2}")),
        clip.data.windows(4).any(|part| part == b"mp4a")
    );
    device.close()
}

fn side(position: CameraPosition) -> &'static str {
    match position {
        CameraPosition::Front => "front",
        CameraPosition::Back => "back",
        CameraPosition::External => "external",
    }
}

fn turn(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::PortraitUp => "portrait-up",
        Orientation::LandscapeLeft => "landscape-left",
        Orientation::LandscapeRight => "landscape-right",
        Orientation::PortraitDown => "portrait-down",
    }
}

fn seconds(movie: &[u8]) -> Option<f64> {
    let header = child(child(movie, b"moov")?, b"mvhd")?;
    let (scale, length) = match header.first()? {
        0 => (number(header.get(12..16)?), number(header.get(16..20)?)),
        _ => (number(header.get(20..24)?), number(header.get(24..32)?)),
    };
    (scale > 0).then_some(length as f64 / scale as f64)
}

fn child<'a>(mut boxes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    while boxes.len() >= 8 {
        let (head, size) = match number(&boxes[..4]) {
            0 => (8, boxes.len()),
            1 => (16, number(boxes.get(8..16)?) as usize),
            size => (8, size as usize),
        };
        let body = boxes.get(head..size)?;
        if &boxes[4..8] == name {
            return Some(body);
        }
        boxes = &boxes[size..];
    }
    None
}

fn number(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |total, byte| (total << 8) | u64::from(*byte))
}

fn sweep() -> usize {
    let prefix = format!("nsh-camera-{}-", process::id());
    let Ok(entries) = fs::read_dir(env::temp_dir()) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .filter(|entry| fs::remove_file(entry.path()).is_ok())
        .count()
}
