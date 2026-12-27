use crate::options::Resolution;

pub(super) struct Planes<'a> {
    pub(super) y: &'a [u8],
    pub(super) u: &'a [u8],
    pub(super) v: &'a [u8],
    pub(super) width: usize,
    pub(super) height: usize,
}

fn rgba(y: u8, u: u8, v: u8) -> [u8; 4] {
    let y = i32::from(y);
    let u = i32::from(u) - 128;
    let v = i32::from(v) - 128;
    let channel = |value: i32| value.clamp(0, 255) as u8;
    [
        channel(y + ((91_881 * v + 32_768) >> 16)),
        channel(y - ((22_554 * u + 46_802 * v + 32_768) >> 16)),
        channel(y + ((116_130 * u + 32_768) >> 16)),
        255,
    ]
}

pub(super) fn upright_rgba(planes: &Planes<'_>, clockwise: u16) -> (Vec<u8>, Resolution) {
    let (width, height) = (planes.width, planes.height);
    let turned = matches!(clockwise, 90 | 270);
    let (out_width, out_height) = if turned {
        (height, width)
    } else {
        (width, height)
    };
    let chroma_width = width.div_ceil(2);
    let mut data = Vec::with_capacity(out_width * out_height * 4);
    for line in 0..out_height {
        for column in 0..out_width {
            let (x, y) = match clockwise {
                90 => (line, height - 1 - column),
                180 => (width - 1 - column, height - 1 - line),
                270 => (width - 1 - line, column),
                _ => (column, line),
            };
            let chroma = (y / 2) * chroma_width + x / 2;
            data.extend_from_slice(&rgba(
                planes.y[y * width + x],
                planes.u[chroma],
                planes.v[chroma],
            ));
        }
    }
    (
        data,
        Resolution {
            width: out_width as u32,
            height: out_height as u32,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(clockwise: u16) -> (Vec<u8>, u32, u32) {
        let planes = Planes {
            y: &[10, 20, 30, 40, 50, 60],
            u: &[128, 128],
            v: &[128, 128],
            width: 3,
            height: 2,
        };
        let (data, size) = upright_rgba(&planes, clockwise);
        let luma = data.chunks(4).map(|pixel| pixel[0]).collect();
        (luma, size.width, size.height)
    }

    #[test]
    fn pixels_turn_clockwise_with_the_top_row_first() {
        assert_eq!(gray(0), (vec![10, 20, 30, 40, 50, 60], 3, 2));
        assert_eq!(gray(90), (vec![40, 10, 50, 20, 60, 30], 2, 3));
        assert_eq!(gray(180), (vec![60, 50, 40, 30, 20, 10], 3, 2));
        assert_eq!(gray(270), (vec![30, 60, 20, 50, 10, 40], 2, 3));
    }

    #[test]
    fn full_range_bt601_reaches_the_primaries() {
        assert_eq!(rgba(76, 85, 255), [254, 0, 0, 255]);
        assert_eq!(rgba(150, 44, 21), [0, 255, 1, 255]);
        assert_eq!(rgba(29, 255, 107), [0, 0, 254, 255]);
        assert_eq!(rgba(255, 128, 128), [255, 255, 255, 255]);
    }
}
