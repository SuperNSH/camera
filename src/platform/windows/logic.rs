use super::{LinkFailure, LinkPermission};
use crate::options::{Orientation, Resolution};

// why: a desktop camera gives a wide picture and does not turn, and the macOS backend reports this value for it.
pub const UPRIGHT: Orientation = Orientation::LandscapeLeft;

pub const ACCESS_DENIED: i32 = 0x8007_0005_u32 as i32;
pub const DEVICE_IN_USE: i32 = 0xC00D_3704_u32 as i32;
pub const SHARING_VIOLATION: i32 = 0x8007_0020_u32 as i32;
pub const RESOURCE_BUSY: i32 = 0x8007_00AA_u32 as i32;
pub const DEVICE_PREEMPTED: i32 = 0xC00D_3EA3_u32 as i32;
pub const DEVICE_INVALIDATED: i32 = 0xC00D_3EA2_u32 as i32;
pub const DEVICE_NOT_CONNECTED: i32 = 0x8007_048F_u32 as i32;
pub const FILE_NOT_FOUND: i32 = 0x8007_0002_u32 as i32;
pub const ELEMENT_NOT_FOUND: i32 = 0x8007_0490_u32 as i32;
pub const AUDIO_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;
pub const INVALID_MEDIA_TYPE: i32 = 0xC00D_36B4_u32 as i32;
pub const NO_MORE_TYPES: i32 = 0xC00D_36B9_u32 as i32;
pub const CODEC_NOT_FOUND: i32 = 0xC00D_5212_u32 as i32;
pub const TIMED_OUT: i32 = 0x8007_05B4_u32 as i32;

pub fn failure_from_hresult(code: i32) -> LinkFailure {
    match code {
        ACCESS_DENIED => LinkFailure::Denied,
        DEVICE_IN_USE | SHARING_VIOLATION | RESOURCE_BUSY => LinkFailure::Busy,
        DEVICE_PREEMPTED => LinkFailure::Interrupted,
        DEVICE_INVALIDATED
        | DEVICE_NOT_CONNECTED
        | FILE_NOT_FOUND
        | ELEMENT_NOT_FOUND
        | AUDIO_DEVICE_INVALIDATED => LinkFailure::Missing,
        INVALID_MEDIA_TYPE | NO_MORE_TYPES | CODEC_NOT_FOUND => LinkFailure::Format,
        other => LinkFailure::Failed(other),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Consent<'a> {
    pub device: Option<&'a str>,
    pub user: Option<&'a str>,
    pub desktop_apps: Option<&'a str>,
}

pub fn consent_permission(consent: Consent<'_>) -> LinkPermission {
    let denied = |value: Option<&str>| value.is_some_and(|v| v.eq_ignore_ascii_case("Deny"));
    if denied(consent.device) {
        LinkPermission::Restricted
    } else if denied(consent.user) || denied(consent.desktop_apps) {
        LinkPermission::DeclinedPermanently
    } else {
        LinkPermission::Granted
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub index: u32,
    pub width: u32,
    pub height: u32,
    pub rate: (u32, u32),
}

impl Mode {
    pub fn fps(&self) -> u32 {
        let (num, den) = self.rate;
        (num + den / 2).checked_div(den).unwrap_or(0)
    }

    pub fn resolution(&self) -> Resolution {
        Resolution {
            width: self.width,
            height: self.height,
        }
    }

    fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn cost(&self) -> (u32, std::cmp::Reverse<u32>) {
        (self.fps().min(30), std::cmp::Reverse(self.fps()))
    }
}

pub fn choose_mode(
    modes: &[Mode],
    resolution: Option<&Resolution>,
    fps: Option<u32>,
) -> Option<Mode> {
    let usable = modes.iter().copied().filter(|mode| {
        mode.width > 0
            && mode.height > 0
            && mode.width.is_multiple_of(2)
            && mode.height.is_multiple_of(2)
            && fps.is_none_or(|wanted| mode.fps() >= wanted)
    });
    if let Some(wanted) = resolution {
        return usable
            .filter(|mode| mode.resolution() == *wanted)
            .max_by_key(Mode::cost);
    }
    let fits = |mode: &Mode| mode.width <= 1920 && mode.height <= 1080;
    usable
        .clone()
        .filter(fits)
        .max_by_key(|mode| (mode.fps() >= 24, mode.area(), mode.cost()))
        .or_else(|| usable.min_by_key(Mode::area))
}

pub fn top_down(buffer: &[u8], width: u32, height: u32, stride: i32) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    let step = stride.unsigned_abs() as usize;
    let height = height as usize;
    if row == 0 || height == 0 || step < row || buffer.len() < step * (height - 1) + row {
        return None;
    }
    let mut out = Vec::with_capacity(row * height);
    for y in 0..height {
        let source = if stride < 0 { height - 1 - y } else { y };
        out.extend_from_slice(&buffer[source * step..source * step + row]);
    }
    Some(out)
}

pub fn bgrx_to_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    pixels
}

pub fn bgrx_to_bgr(pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() / 4 * 3);
    for pixel in pixels.as_chunks::<4>().0 {
        out.extend_from_slice(&pixel[..3]);
    }
    out
}

pub fn video_bitrate(width: u32, height: u32, fps: u32) -> u32 {
    let bits = u64::from(width) * u64::from(height) * u64::from(fps) / 8;
    u32::try_from(bits.clamp(500_000, 20_000_000)).unwrap_or(20_000_000)
}

pub const TICKS_PER_SECOND: i64 = 10_000_000;

#[derive(Debug)]
pub struct Pacer {
    interval: i64,
    next: i64,
}

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self {
            interval: TICKS_PER_SECOND / i64::from(fps.max(1)),
            next: 0,
        }
    }

    pub fn take(&mut self, time: i64) -> bool {
        if time < self.next - self.interval / 4 {
            return false;
        }
        self.next = if time - self.next > self.interval {
            time + self.interval
        } else {
            self.next + self.interval
        };
        true
    }
}

pub fn same_device(interface_path: &str, other: &str) -> bool {
    let instance = |path: &str| {
        let lower = path.to_ascii_lowercase();
        match lower.rfind("#{") {
            Some(end) => lower[..end].to_owned(),
            None => lower,
        }
    };
    instance(interface_path) == instance(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(index: u32, width: u32, height: u32, fps: u32) -> Mode {
        Mode {
            index,
            width,
            height,
            rate: (fps, 1),
        }
    }

    fn size(width: u32, height: u32) -> Resolution {
        Resolution { width, height }
    }

    #[test]
    fn each_windows_failure_maps_to_its_meaning() {
        assert_eq!(failure_from_hresult(ACCESS_DENIED), LinkFailure::Denied);
        assert_eq!(failure_from_hresult(DEVICE_IN_USE), LinkFailure::Busy);
        assert_eq!(
            failure_from_hresult(DEVICE_PREEMPTED),
            LinkFailure::Interrupted
        );
        assert_eq!(
            failure_from_hresult(DEVICE_INVALIDATED),
            LinkFailure::Missing
        );
        assert_eq!(
            failure_from_hresult(INVALID_MEDIA_TYPE),
            LinkFailure::Format
        );
        assert_eq!(failure_from_hresult(-1), LinkFailure::Failed(-1));
        assert_eq!(
            failure_from_hresult(TIMED_OUT),
            LinkFailure::Failed(TIMED_OUT)
        );
    }

    #[test]
    fn the_privacy_switches_deny_or_restrict() {
        assert_eq!(
            consent_permission(Consent::default()),
            LinkPermission::Granted
        );
        let allowed = Consent {
            device: Some("Allow"),
            user: Some("Allow"),
            desktop_apps: Some("Allow"),
        };
        assert_eq!(consent_permission(allowed), LinkPermission::Granted);
        for off in [
            Consent {
                user: Some("Deny"),
                ..allowed
            },
            Consent {
                desktop_apps: Some("deny"),
                ..allowed
            },
        ] {
            assert_eq!(consent_permission(off), LinkPermission::DeclinedPermanently);
        }
        let machine = Consent {
            device: Some("Deny"),
            ..allowed
        };
        assert_eq!(consent_permission(machine), LinkPermission::Restricted);
    }

    #[test]
    fn the_default_mode_stays_within_full_hd_and_keeps_a_live_frame_rate() {
        let modes = [
            mode(0, 640, 480, 30),
            mode(1, 1920, 1080, 5),
            mode(2, 1280, 720, 60),
            mode(3, 1280, 720, 30),
            mode(4, 3840, 2160, 30),
        ];
        assert_eq!(choose_mode(&modes, None, None).map(|m| m.index), Some(3));
        assert_eq!(
            choose_mode(&[mode(0, 3840, 2160, 30)], None, None).map(|m| m.index),
            Some(0)
        );
        assert_eq!(choose_mode(&[], None, None), None);
    }

    #[test]
    fn a_requested_size_or_rate_the_camera_lacks_is_refused() {
        let modes = [
            mode(0, 640, 480, 30),
            Mode {
                index: 1,
                width: 1280,
                height: 720,
                rate: (30_000, 1001),
            },
            mode(2, 641, 481, 30),
        ];
        assert_eq!(
            choose_mode(&modes, Some(&size(1280, 720)), Some(30)).map(|m| m.index),
            Some(1)
        );
        assert_eq!(choose_mode(&modes, Some(&size(800, 600)), None), None);
        assert_eq!(choose_mode(&modes, Some(&size(641, 481)), None), None);
        assert_eq!(choose_mode(&modes, None, Some(120)), None);
    }

    #[test]
    fn rows_come_out_top_first_and_without_padding() {
        let buffer = [1, 1, 1, 1, 9, 9, 2, 2, 2, 2, 9, 9];
        assert_eq!(
            top_down(&buffer, 1, 2, 6),
            Some(vec![1, 1, 1, 1, 2, 2, 2, 2])
        );
        assert_eq!(
            top_down(&buffer, 1, 2, -6),
            Some(vec![2, 2, 2, 2, 1, 1, 1, 1])
        );
        assert_eq!(top_down(&buffer, 2, 2, 6), None);
        assert_eq!(top_down(&buffer[..7], 1, 2, 6), None);
    }

    #[test]
    fn camera_pixels_become_opaque_rgba_and_packed_bgr() {
        let blue_green_red = vec![10, 20, 30, 0, 40, 50, 60, 7];
        assert_eq!(bgrx_to_bgr(&blue_green_red), vec![10, 20, 30, 40, 50, 60]);
        assert_eq!(
            bgrx_to_rgba(blue_green_red),
            vec![30, 20, 10, 255, 60, 50, 40, 255]
        );
    }

    #[test]
    fn a_slower_requested_rate_drops_frames() {
        let mut pacer = Pacer::new(10);
        let kept = (0..30_i64)
            .filter(|frame| pacer.take(frame * TICKS_PER_SECOND / 30))
            .count();
        assert_eq!(kept, 10);
        assert!(pacer.take(5 * TICKS_PER_SECOND));
        assert!(!pacer.take(5 * TICKS_PER_SECOND + 1));
    }

    #[test]
    fn one_camera_is_recognised_across_interface_classes() {
        assert!(same_device(
            r"\\?\usb#vid_1&pid_2#3#{e5323777-f976-4f5b-9b55-b94699c46e44}\global",
            r"\\?\USB#VID_1&PID_2#3#{65E8773D-8F56-11D0-A3B9-00A0C9223196}\GLOBAL",
        ));
        assert!(!same_device("usb#1#{a}", "usb#2#{a}"));
    }

    #[test]
    fn the_bit_rate_follows_the_picture() {
        assert_eq!(video_bitrate(160, 120, 15), 500_000);
        assert_eq!(video_bitrate(1280, 720, 30), 3_456_000);
        assert_eq!(video_bitrate(3840, 2160, 60), 20_000_000);
    }
}
