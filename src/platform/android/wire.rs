use std::{fs, path::Path};

use super::{LinkFailure, convert};
use crate::options::{
    CameraId, CameraInfo, CameraPosition, Frame, Orientation, Photo, Recording, Resolution,
};

const PORTRAIT_UP: u8 = 0;
const LANDSCAPE_LEFT: u8 = 1;
const PORTRAIT_DOWN: u8 = 2;
const LANDSCAPE_RIGHT: u8 = 3;
const FACING_FRONT: u8 = 0;
const FACING_BACK: u8 = 1;

pub(super) fn payload(reply: &[u8]) -> Result<&[u8], LinkFailure> {
    let (status, rest) = reply.split_first().ok_or(LinkFailure::Failed)?;
    Err(match status {
        0 => return Ok(rest),
        1 => LinkFailure::Busy,
        2 => LinkFailure::Missing,
        3 => LinkFailure::Permission,
        4 => LinkFailure::Format,
        5 => LinkFailure::Interrupted,
        6 => LinkFailure::Unavailable,
        8 => LinkFailure::AudioPermission,
        _ => LinkFailure::Failed,
    })
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], LinkFailure> {
        let (taken, rest) = self.0.split_at_checked(len).ok_or(LinkFailure::Failed)?;
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], LinkFailure> {
        self.take(N)?.try_into().map_err(|_| LinkFailure::Failed)
    }

    fn u8(&mut self) -> Result<u8, LinkFailure> {
        Ok(u8::from_be_bytes(self.array()?))
    }

    fn u16(&mut self) -> Result<u16, LinkFailure> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, LinkFailure> {
        Ok(u32::from_be_bytes(self.array()?))
    }
}

pub(super) fn orientation(code: u8) -> Result<Orientation, LinkFailure> {
    match code {
        PORTRAIT_UP => Ok(Orientation::PortraitUp),
        LANDSCAPE_LEFT => Ok(Orientation::LandscapeLeft),
        PORTRAIT_DOWN => Ok(Orientation::PortraitDown),
        LANDSCAPE_RIGHT => Ok(Orientation::LandscapeRight),
        _ => Err(LinkFailure::Failed),
    }
}

pub(super) fn orientation_code(orientation: Orientation) -> i32 {
    i32::from(match orientation {
        Orientation::PortraitUp => PORTRAIT_UP,
        Orientation::LandscapeLeft => LANDSCAPE_LEFT,
        Orientation::PortraitDown => PORTRAIT_DOWN,
        Orientation::LandscapeRight => LANDSCAPE_RIGHT,
    })
}

pub(super) fn devices(payload: &[u8]) -> Result<Vec<CameraInfo>, LinkFailure> {
    let mut reader = Reader(payload);
    let count = reader.u16()?;
    (0..count)
        .map(|_| {
            let len = usize::from(reader.u16()?);
            let id = std::str::from_utf8(reader.take(len)?).map_err(|_| LinkFailure::Failed)?;
            let (position, facing) = match reader.u8()? {
                FACING_FRONT => (CameraPosition::Front, "Front"),
                FACING_BACK => (CameraPosition::Back, "Back"),
                _ => (CameraPosition::External, "External"),
            };
            Ok(CameraInfo {
                id: CameraId(id.to_owned()),
                name: format!("{facing} camera {id}"),
                position,
            })
        })
        .collect()
}

pub(super) fn token(payload: &[u8]) -> Result<u32, LinkFailure> {
    Reader(payload).u32()
}

pub(super) fn photo(payload: &[u8], mime: &'static str) -> Result<Photo, LinkFailure> {
    let mut reader = Reader(payload);
    let orientation = orientation(reader.u8()?)?;
    let resolution = Resolution {
        width: reader.u32()?,
        height: reader.u32()?,
    };
    Ok(Photo {
        data: reader.0.to_vec(),
        mime,
        resolution,
        orientation,
    })
}

pub(super) fn frame(payload: &[u8]) -> Result<Frame, LinkFailure> {
    let mut reader = Reader(payload);
    let orientation = orientation(reader.u8()?)?;
    let rotation = reader.u16()?;
    let width = reader.u32()? as usize;
    let height = reader.u32()? as usize;
    let luma = width.checked_mul(height).ok_or(LinkFailure::Failed)?;
    let chroma = width.div_ceil(2) * height.div_ceil(2);
    let planes = convert::Planes {
        y: reader.take(luma)?,
        u: reader.take(chroma)?,
        v: reader.take(chroma)?,
        width,
        height,
    };
    let (data, resolution) = convert::upright_rgba(&planes, rotation);
    Ok(Frame {
        data,
        resolution,
        orientation,
    })
}

pub(super) fn recording(payload: &[u8]) -> Result<Recording, LinkFailure> {
    let mut reader = Reader(payload);
    let resolution = Resolution {
        width: reader.u32()?,
        height: reader.u32()?,
    };
    let file = Path::new(std::str::from_utf8(reader.0).map_err(|_| LinkFailure::Failed)?);
    let data = fs::read(file).map_err(|_| LinkFailure::Failed)?;
    let _ = fs::remove_file(file);
    Ok(Recording {
        data,
        mime: "video/mp4",
        resolution,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_byte_names_the_failure() {
        assert_eq!(payload(&[0, 7]), Ok(&[7_u8][..]));
        let named = [
            (1, LinkFailure::Busy),
            (2, LinkFailure::Missing),
            (3, LinkFailure::Permission),
            (4, LinkFailure::Format),
            (5, LinkFailure::Interrupted),
            (6, LinkFailure::Unavailable),
            (7, LinkFailure::Failed),
            (8, LinkFailure::AudioPermission),
            (200, LinkFailure::Failed),
        ];
        for (status, failure) in named {
            assert_eq!(payload(&[status]), Err(failure), "status {status}");
        }
        assert_eq!(payload(&[]), Err(LinkFailure::Failed));
    }

    #[test]
    fn the_camera_list_decodes_ids_and_positions() {
        let bytes = [0, 2, 0, 1, b'0', 1, 0, 2, b'1', b'0', 0];
        let found = devices(&bytes).expect("two cameras");
        assert_eq!(found[0].id.0, "0");
        assert_eq!(found[0].position, CameraPosition::Back);
        assert_eq!(found[0].name, "Back camera 0");
        assert_eq!(found[1].id.0, "10");
        assert_eq!(found[1].position, CameraPosition::Front);
        assert_eq!(devices(&[0, 0]), Ok(Vec::new()));
        assert_eq!(devices(&bytes[..6]), Err(LinkFailure::Failed));
    }

    #[test]
    fn a_photo_carries_its_size_orientation_and_bytes() {
        let bytes = [1, 0, 0, 2, 128, 0, 0, 1, 224, 0xFF, 0xD8];
        let photo = photo(&bytes, "image/jpeg").expect("photo");
        assert_eq!(photo.orientation, Orientation::LandscapeLeft);
        assert_eq!(
            (photo.resolution.width, photo.resolution.height),
            (640, 480)
        );
        assert_eq!(photo.data, [0xFF, 0xD8]);
        assert_eq!(photo.mime, "image/jpeg");
    }

    #[test]
    fn a_frame_is_converted_and_turned_upright() {
        let mut bytes = vec![0, 0, 90, 0, 0, 0, 2, 0, 0, 0, 1];
        bytes.extend([0, 255, 128, 128]);
        let frame = frame(&bytes).expect("frame");
        assert_eq!((frame.resolution.width, frame.resolution.height), (1, 2));
        assert_eq!(frame.data, [0, 0, 0, 255, 255, 255, 255, 255]);
        assert_eq!(frame.orientation, Orientation::PortraitUp);
    }

    #[test]
    fn a_short_frame_or_unknown_orientation_is_a_failure() {
        assert_eq!(
            frame(&[0, 0, 0, 0, 0, 0, 9, 0, 0, 0, 9, 1]),
            Err(LinkFailure::Failed)
        );
        assert_eq!(orientation(4), Err(LinkFailure::Failed));
    }

    #[test]
    fn each_orientation_has_the_code_java_uses_and_back() {
        for code in 0..4 {
            let decoded = orientation(code).expect("known");
            assert_eq!(orientation_code(decoded), i32::from(code));
        }
    }

    #[test]
    fn a_session_token_is_four_bytes() {
        assert_eq!(token(&[0, 0, 1, 2]), Ok(258));
        assert_eq!(token(&[1]), Err(LinkFailure::Failed));
    }

    fn clip(name: &str) -> std::path::PathBuf {
        let file =
            std::env::temp_dir().join(format!("nsh-camera-{name}-{}.mp4", std::process::id()));
        fs::write(&file, [1, 2]).expect("write the clip");
        file
    }

    fn stopped(file: &Path) -> Result<Recording, LinkFailure> {
        let mut bytes = vec![0, 0, 5, 0, 0, 0, 2, 208];
        bytes.extend(file.to_str().expect("a UTF-8 path").as_bytes());
        recording(&bytes)
    }

    #[test]
    fn a_recording_is_read_from_its_file_which_is_then_deleted() {
        let file = clip("read");
        let recording = stopped(&file).expect("recording");
        assert_eq!(
            (recording.resolution.width, recording.resolution.height),
            (1280, 720)
        );
        assert_eq!(recording.mime, "video/mp4");
        assert_eq!(recording.data, [1, 2]);
        assert!(!file.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_recording_that_cannot_be_read_keeps_its_file() {
        use std::os::unix::fs::PermissionsExt;

        let file = clip("unread");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("lock the clip");
        assert_eq!(stopped(&file), Err(LinkFailure::Failed));
        assert!(file.exists());
        fs::remove_file(&file).expect("remove the clip");
    }
}
