use crate::options::Resolution;

const LARGEST_DEFAULT: (u32, u32) = (1920, 1080);
const SMOOTH: u32 = 24_000;
const FASTEST_DEFAULT: u32 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Media {
    Raw(String),
    Jpeg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub min: u32,
    pub max: u32,
    pub step: u32,
}

impl Span {
    pub fn fixed(value: u32) -> Self {
        Self {
            min: value,
            max: value,
            step: 1,
        }
    }

    fn contains(self, value: u32) -> bool {
        value >= self.min
            && value <= self.max
            && (value - self.min).is_multiple_of(self.step.max(1))
    }

    fn at_most(self, limit: u32) -> u32 {
        if limit <= self.min {
            return self.min;
        }
        let step = self.step.max(1);
        self.min + (limit.min(self.max) - self.min) / step * step
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub num: u32,
    pub den: u32,
}

impl Rate {
    pub fn per_second(self) -> u32 {
        (self.millihertz() + 500) / 1000
    }

    fn millihertz(self) -> u32 {
        let value = u64::from(self.num) * 1000 / u64::from(self.den.max(1));
        u32::try_from(value).unwrap_or(u32::MAX)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rates {
    List(Vec<Rate>),
    Range(Rate, Rate),
}

impl Rates {
    fn exact(&self, fps: u32) -> Option<Rate> {
        match self {
            Rates::List(rates) => rates.iter().copied().find(|rate| rate.per_second() == fps),
            Rates::Range(min, max) => {
                let wanted = fps.saturating_mul(1000);
                (min.millihertz() <= wanted && wanted <= max.millihertz())
                    .then_some(Rate { num: fps, den: 1 })
            }
        }
    }

    fn preferred(&self) -> Option<Rate> {
        match self {
            Rates::List(rates) => rates
                .iter()
                .copied()
                .filter(|rate| rate.millihertz() <= FASTEST_DEFAULT)
                .max_by_key(|rate| rate.millihertz())
                .or_else(|| rates.iter().copied().min_by_key(|rate| rate.millihertz())),
            Rates::Range(min, max) => Some(if max.millihertz() <= FASTEST_DEFAULT {
                *max
            } else if min.millihertz() >= FASTEST_DEFAULT {
                *min
            } else {
                Rate { num: 30, den: 1 }
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub media: Media,
    pub width: Span,
    pub height: Span,
    pub rates: Rates,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mode {
    pub media: Media,
    pub resolution: Resolution,
    pub rate: Option<Rate>,
}

pub fn choose(offers: &[Offer], resolution: Option<&Resolution>, fps: Option<u32>) -> Option<Mode> {
    offers
        .iter()
        .filter_map(|offer| {
            let size = match resolution {
                Some(wanted) => (offer.width.contains(wanted.width)
                    && offer.height.contains(wanted.height))
                .then(|| wanted.clone())?,
                None => Resolution {
                    width: offer.width.at_most(LARGEST_DEFAULT.0),
                    height: offer.height.at_most(LARGEST_DEFAULT.1),
                },
            };
            let rate = match fps {
                Some(fps) => Some(offer.rates.exact(fps)?),
                None => offer.rates.preferred(),
            };
            Some(Mode {
                media: offer.media.clone(),
                resolution: size,
                rate,
            })
        })
        .max_by_key(rank)
}

fn preference(media: &Media) -> u8 {
    match media {
        Media::Raw(format)
            if ["YUY2", "UYVY", "NV12", "I420", "YV12", "RGB", "BGR"]
                .contains(&format.as_str()) =>
        {
            3
        }
        Media::Jpeg => 2,
        Media::Raw(format) if format.starts_with("GRAY") => 0,
        Media::Raw(_) => 1,
    }
}

fn rank(mode: &Mode) -> (bool, bool, i64, u8, u32) {
    let Resolution { width, height } = mode.resolution;
    let fits = width <= LARGEST_DEFAULT.0 && height <= LARGEST_DEFAULT.1;
    let area = i64::from(width) * i64::from(height);
    let rate = mode.rate.map(Rate::millihertz);
    (
        fits,
        rate.is_none_or(|rate| rate >= SMOOTH),
        if fits { area } else { -area },
        preference(&mode.media),
        rate.unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(media: Media, width: u32, height: u32, fps: &[u32]) -> Offer {
        Offer {
            media,
            width: Span::fixed(width),
            height: Span::fixed(height),
            rates: Rates::List(fps.iter().map(|&num| Rate { num, den: 1 }).collect()),
        }
    }

    fn raw() -> Media {
        Media::Raw("YUY2".to_owned())
    }

    fn webcam() -> Vec<Offer> {
        vec![
            offer(raw(), 640, 480, &[30, 15]),
            offer(raw(), 1920, 1080, &[5]),
            offer(Media::Jpeg, 1920, 1080, &[60, 30]),
            offer(Media::Jpeg, 640, 480, &[30]),
            offer(Media::Jpeg, 3840, 2160, &[30]),
        ]
    }

    fn size(width: u32, height: u32) -> Resolution {
        Resolution { width, height }
    }

    #[test]
    fn the_default_is_the_largest_smooth_size_up_to_full_hd_at_thirty() {
        let mode = choose(&webcam(), None, None).expect("a mode");
        assert_eq!(mode.media, Media::Jpeg);
        assert_eq!(mode.resolution, size(1920, 1080));
        assert_eq!(mode.rate, Some(Rate { num: 30, den: 1 }));
    }

    #[test]
    fn raw_wins_over_jpeg_at_the_same_size_when_it_is_as_smooth() {
        let mode = choose(&webcam(), Some(&size(640, 480)), None).expect("a mode");
        assert_eq!(mode.media, raw());
    }

    #[test]
    fn colour_formats_win_over_grey_ones() {
        let grey = Media::Raw("GRAY8".to_owned());
        let offers = [
            offer(Media::Jpeg, 640, 480, &[30]),
            offer(grey.clone(), 640, 480, &[30]),
        ];
        let mode = choose(&offers, None, None).expect("a mode");
        assert_eq!(mode.media, Media::Jpeg);
        let mode = choose(&offers[1..], None, None).expect("a mode");
        assert_eq!(mode.media, grey);
    }

    #[test]
    fn a_size_or_rate_the_camera_does_not_offer_has_no_mode() {
        assert_eq!(choose(&webcam(), Some(&size(800, 600)), None), None);
        assert_eq!(choose(&webcam(), None, Some(120)), None);
        assert_eq!(choose(&webcam(), Some(&size(640, 480)), Some(60)), None);
        assert_eq!(choose(&[], None, None), None);
    }

    #[test]
    fn a_requested_rate_picks_a_size_that_has_it() {
        let mode = choose(&webcam(), None, Some(15)).expect("a mode");
        assert_eq!(mode.resolution, size(640, 480));
        let mode = choose(&webcam(), None, Some(60)).expect("a mode");
        assert_eq!(mode.resolution, size(1920, 1080));
    }

    #[test]
    fn a_camera_with_only_large_sizes_gives_the_smallest() {
        let offers = [
            offer(Media::Jpeg, 3840, 2160, &[30]),
            offer(Media::Jpeg, 2560, 1440, &[30]),
        ];
        let mode = choose(&offers, None, None).expect("a mode");
        assert_eq!(mode.resolution, size(2560, 1440));
    }

    #[test]
    fn stepwise_sizes_and_rate_ranges_stay_inside_the_camera_limits() {
        let offers = [Offer {
            media: raw(),
            width: Span {
                min: 160,
                max: 4096,
                step: 16,
            },
            height: Span {
                min: 120,
                max: 720,
                step: 8,
            },
            rates: Rates::Range(Rate { num: 1, den: 1 }, Rate { num: 120, den: 1 }),
        }];
        let mode = choose(&offers, None, None).expect("a mode");
        assert_eq!(mode.resolution, size(1920, 720));
        assert_eq!(mode.rate, Some(Rate { num: 30, den: 1 }));
        assert_eq!(choose(&offers, Some(&size(170, 120)), None), None);
        let mode = choose(&offers, Some(&size(320, 240)), Some(90)).expect("a mode");
        assert_eq!(mode.rate, Some(Rate { num: 90, den: 1 }));
    }

    #[test]
    fn a_fractional_rate_counts_as_the_whole_number_it_rounds_to() {
        let offers = [Offer {
            media: raw(),
            width: Span::fixed(640),
            height: Span::fixed(480),
            rates: Rates::List(vec![Rate {
                num: 30000,
                den: 1001,
            }]),
        }];
        let mode = choose(&offers, None, Some(30)).expect("a mode");
        assert_eq!(
            mode.rate,
            Some(Rate {
                num: 30000,
                den: 1001
            })
        );
    }
}
