use crate::options::Resolution;

pub(super) fn rgba_from_bgra(
    source: &[u8],
    width: usize,
    height: usize,
    stride: usize,
) -> Option<Vec<u8>> {
    let row = width.checked_mul(4)?;
    if width == 0 || height == 0 || stride < row {
        return None;
    }
    if source.len() < stride.checked_mul(height - 1)?.checked_add(row)? {
        return None;
    }
    let mut out = Vec::with_capacity(row * height);
    for line in source.chunks(stride).take(height) {
        for pixel in line[..row].as_chunks::<4>().0 {
            out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    Some(out)
}

pub(super) fn fits(requested: &Resolution, width: u32, height: u32, turns: bool) -> bool {
    let same = requested.width == width && requested.height == height;
    let turned = requested.width == height && requested.height == width;
    same || (turns && turned)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameDuration {
    Exact,
    Shortest,
    Longest,
}

pub(super) fn frame_duration(fps: u32, min_rate: f64, max_rate: f64) -> Option<FrameDuration> {
    let fps = f64::from(fps);
    if (fps - max_rate).abs() < 0.01 {
        Some(FrameDuration::Shortest)
    } else if (fps - min_rate).abs() < 0.01 {
        Some(FrameDuration::Longest)
    } else if fps > min_rate && fps < max_rate {
        Some(FrameDuration::Exact)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgra_rows_become_tightly_packed_rgba_top_row_first() {
        let source = [
            1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0, 9, 10, 11, 12, 13, 14, 15, 16,
        ];
        let rgba = rgba_from_bgra(&source, 2, 2, 12).expect("the buffer is long enough");
        assert_eq!(
            rgba,
            [3, 2, 1, 4, 7, 6, 5, 8, 11, 10, 9, 12, 15, 14, 13, 16]
        );
    }

    #[test]
    fn a_short_or_empty_buffer_gives_no_frame() {
        assert_eq!(rgba_from_bgra(&[0; 19], 2, 2, 12), None);
        assert_eq!(rgba_from_bgra(&[0; 64], 4, 4, 12), None);
        assert_eq!(rgba_from_bgra(&[], 0, 0, 0), None);
    }

    #[test]
    fn a_turned_resolution_fits_only_where_the_camera_turns() {
        let wanted = Resolution {
            width: 1080,
            height: 1920,
        };
        assert!(fits(&wanted, 1080, 1920, false));
        assert!(fits(&wanted, 1920, 1080, true));
        assert!(!fits(&wanted, 1920, 1080, false));
        assert!(!fits(&wanted, 1280, 720, true));
    }

    #[test]
    fn a_frame_rate_outside_the_range_is_refused() {
        assert_eq!(
            frame_duration(30, 1.0, 30.000_03),
            Some(FrameDuration::Shortest)
        );
        assert_eq!(frame_duration(15, 15.0, 30.0), Some(FrameDuration::Longest));
        assert_eq!(frame_duration(24, 1.0, 60.0), Some(FrameDuration::Exact));
        assert_eq!(frame_duration(60, 1.0, 30.0), None);
        assert_eq!(frame_duration(1, 5.0, 30.0), None);
    }
}
