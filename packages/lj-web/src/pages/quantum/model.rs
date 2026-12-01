//! What the reader chooses on the survey's page, and the chart it draws: pure, so
//! the server renders the default view and the browser every other.

use lj_dtos::{QuantumHeadResponse, QuantumPoint};

use super::stats::{self, Group, Summary};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    Age,
    Rate,
    Cotation,
    Year,
}

impl Axis {
    pub fn code(self) -> &'static str {
        match self {
            Axis::Age => "age",
            Axis::Rate => "rate",
            Axis::Cotation => "cotation",
            Axis::Year => "year",
        }
    }

    pub fn value(self, p: &QuantumPoint) -> Option<f64> {
        match self {
            Axis::Age => p.age.map(f64::from),
            Axis::Rate => p.rate,
            Axis::Cotation => p.cotation,
            Axis::Year => p.year.map(f64::from),
        }
    }

    pub fn key(self, p: &QuantumPoint) -> Option<i32> {
        match self {
            Axis::Age => p.age.map(stats::age_band),
            Axis::Rate => p.rate.map(stats::rate_band),
            Axis::Cotation => p.cotation.map(stats::cotation_half),
            Axis::Year => p.year.map(i32::from),
        }
    }

    fn center(self, key: i32) -> f64 {
        match self {
            Axis::Age => f64::from(key * 10 + 5),
            Axis::Rate => [3.0, 8.0, 13.0, 18.0, 25.5, 40.5, 70.0][key as usize],
            Axis::Cotation => f64::from(key) / 2.0,
            Axis::Year => f64::from(key),
        }
    }

    /// The spread a point is moved by, sideways, on an axis whose values stack.
    fn jitter(self) -> f64 {
        match self {
            Axis::Cotation => 0.16,
            Axis::Year => 0.32,
            Axis::Age | Axis::Rate => 0.0,
        }
    }

    /// The width a group's box may take, in the axis's own units.
    fn step(self) -> f64 {
        match self {
            Axis::Age => 10.0,
            Axis::Rate => 5.0,
            Axis::Cotation => 0.5,
            Axis::Year => 1.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Colour {
    RateBand,
    Order,
    Level,
    Sex,
    Regime,
    Reading,
}

/// Where a point's colour comes from: one of four categories in a fixed order, the
/// rest, or the variable not written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Category(usize),
    Other,
    Unwritten,
}

impl Slot {
    /// Index in [`Layout::paths`] and in the legend's counts.
    pub fn index(self) -> usize {
        match self {
            Slot::Category(i) => i,
            Slot::Other => 4,
            Slot::Unwritten => 5,
        }
    }
}

pub const SLOTS: usize = 6;

pub const LEVELS: [&str; 6] = ["tj", "ca", "ta", "caa", "ce", "cc"];
pub const REGIMES: [&str; 4] = [
    "badinter",
    "droit_commun",
    "faute_inexcusable",
    "medicale_faute",
];
const LEVEL_SLOTS: [&str; 4] = ["tj", "ca", "ta", "caa"];
const READINGS: [i16; 3] = [500, 1000, 1];

impl Colour {
    pub fn code(self) -> &'static str {
        match self {
            Colour::RateBand => "rate-band",
            Colour::Order => "order",
            Colour::Level => "level",
            Colour::Sex => "sex",
            Colour::Regime => "regime",
            Colour::Reading => "reading",
        }
    }

    pub fn slot(self, p: &QuantumPoint, level: &str) -> Slot {
        let category = |i: Option<usize>| i.map_or(Slot::Other, Slot::Category);
        match self {
            Colour::RateBand => match p.rate {
                None => Slot::Unwritten,
                Some(r) => Slot::Category([10.0, 20.0, 50.0].iter().filter(|b| r >= **b).count()),
            },
            Colour::Order => Slot::Category(match level {
                "ta" | "caa" | "ce" => 1,
                _ => 0,
            }),
            Colour::Level => category(LEVEL_SLOTS.iter().position(|l| *l == level)),
            Colour::Sex => match p.sex.as_deref() {
                Some("F") => Slot::Category(0),
                Some("M") => Slot::Category(1),
                _ => Slot::Unwritten,
            },
            Colour::Regime => match p.regimes.first() {
                None => Slot::Unwritten,
                Some(_) => category(
                    REGIMES
                        .iter()
                        .position(|r| p.regimes.iter().any(|x| x == r)),
                ),
            },
            Colour::Reading => category(READINGS.iter().position(|v| *v == p.reading)),
        }
    }
}

/// The axes and colours a head offers, its default first.
pub fn choices(poste: &str) -> (&'static [Axis], &'static [Colour]) {
    use Axis::*;
    use Colour::*;
    match poste {
        "DFP" => (
            &[Age, Rate, Year],
            &[RateBand, Order, Level, Sex, Regime, Reading],
        ),
        "SE" | "PEP" => (
            &[Cotation, Age, Rate, Year],
            &[Order, Level, Sex, Regime, Reading],
        ),
        "PET" => (
            &[Cotation, Age, Year],
            &[Order, Level, Sex, Regime, Reading],
        ),
        _ => (&[Year, Age], &[Order, Level, Sex, Regime, Reading]),
    }
}

/// The filters of the page. A row whose year is not written stays in every span.
#[derive(Clone, PartialEq, Debug)]
pub struct Filters {
    pub from: i16,
    pub to: i16,
    /// A regime's code, `-` for the rows that write none, empty for all.
    pub regime: String,
    /// `F`, `M`, `-` for the rows that write none, empty for all.
    pub sex: String,
    pub levels: Vec<&'static str>,
}

impl Filters {
    pub fn all(head: &QuantumHeadResponse) -> Self {
        Filters {
            from: head.first_year,
            to: head.last_year,
            regime: String::new(),
            sex: String::new(),
            levels: LEVELS.to_vec(),
        }
    }

    pub fn keeps(&self, p: &QuantumPoint, level: &str) -> bool {
        self.levels.contains(&level)
            && p.year.is_none_or(|y| (self.from..=self.to).contains(&y))
            && match self.regime.as_str() {
                "" => true,
                "-" => p.regimes.is_empty(),
                r => p.regimes.iter().any(|x| x == r),
            }
            && match self.sex.as_str() {
                "" => true,
                "-" => p.sex.is_none(),
                s => p.sex.as_deref() == Some(s),
            }
    }
}

pub fn level_of<'a>(head: &'a QuantumHeadResponse, p: &QuantumPoint) -> &'a str {
    &head.decisions[p.decision as usize].level
}

/// The rows the filters keep, as indexes in `head.points`.
pub fn shown(head: &QuantumHeadResponse, filters: &Filters) -> Vec<usize> {
    head.points
        .iter()
        .enumerate()
        .filter(|(_, p)| filters.keeps(p, level_of(head, p)))
        .map(|(i, _)| i)
        .collect()
}

/// The groups of the shown rows along `axis`, the rows without it last.
pub fn groups(head: &QuantumHeadResponse, shown: &[usize], axis: Axis) -> Vec<Group> {
    stats::split(shown.iter().map(|&i| {
        let p = &head.points[i];
        (axis.key(p), p.value)
    }))
}

pub fn overall(head: &QuantumHeadResponse, shown: &[usize]) -> Group {
    let mut values: Vec<f64> = shown.iter().map(|&i| head.points[i].value).collect();
    values.sort_by(f64::total_cmp);
    Group { key: None, values }
}

/// A group's quantiles over the points.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxMark {
    pub x: f64,
    pub width: f64,
    pub d1: f64,
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub d9: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    pub at: f64,
    pub value: f64,
}

/// The chart, in pixels of a box `width` wide.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: f64,
    pub height: f64,
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub y_ticks: Vec<Tick>,
    pub x_ticks: Vec<Tick>,
    /// The column of the rows without the axis's variable: its left edge and width.
    pub strip: Option<(f64, f64)>,
    /// One path per [`Slot`], every point of it a dot.
    pub paths: [String; SLOTS],
    pub counts: [u32; SLOTS],
    pub boxes: Vec<BoxMark>,
    /// Each drawn point and its index in `head.points`, for the pointer.
    pub points: Vec<(f64, f64, usize)>,
    pub placed: u32,
}

/// Under this width the chart lays itself out for a phone.
pub const NARROW: f64 = 640.0;

pub fn layout(
    head: &QuantumHeadResponse,
    shown: &[usize],
    axis: Axis,
    colour: Colour,
    width: f64,
) -> Layout {
    let narrow = width < NARROW;
    let height = if narrow { 380.0 } else { 470.0 };
    let (left, top, bottom) = (if narrow { 60.0 } else { 78.0 }, 26.0, height - 42.0);
    let placed = shown
        .iter()
        .filter(|&&i| axis.value(&head.points[i]).is_some())
        .count() as u32;
    let strip_width = match placed as usize == shown.len() {
        true => 0.0,
        false if narrow => 56.0,
        false => 92.0,
    };
    let gap = if strip_width > 0.0 { 18.0 } else { 0.0 };
    let right = width - 12.0 - strip_width - gap;
    let strip = (strip_width > 0.0).then_some((width - 12.0 - strip_width, strip_width));

    let all = head.points.iter().map(|p| p.value);
    let lo = (all.clone().fold(f64::INFINITY, f64::min) * 0.85).max(1.0);
    let hi = all.fold(1.0, f64::max) * 1.15;
    let (l0, l1) = (lo.log10(), hi.log10());
    let y = |v: f64| top + (1.0 - (v.log10() - l0) / (l1 - l0)) * (bottom - top);

    let years = head.points.iter().filter_map(|p| p.year);
    let (y0, y1) = (
        f64::from(years.clone().min().unwrap_or(head.first_year)),
        f64::from(years.max().unwrap_or(head.last_year)),
    );
    let (d0, d1) = match axis {
        Axis::Age => (0.0, 95.0),
        Axis::Rate => (0.0, 100.0),
        Axis::Cotation => (0.25, 7.5),
        Axis::Year => (y0 - 0.6, y1 + 0.6),
    };
    let f = |v: f64| if axis == Axis::Rate { v.sqrt() } else { v };
    let x = |v: f64| left + (f(v) - f(d0)) / (f(d1) - f(d0)) * (right - left);

    let mut y_ticks = Vec::new();
    for k in l0.floor() as i32..=l1.ceil() as i32 {
        for m in [1.0, 2.0, 5.0] {
            let t = m * 10f64.powi(k);
            if (lo..=hi).contains(&t) {
                y_ticks.push(Tick { at: y(t), value: t });
            }
        }
    }
    let x_values: Vec<f64> = match (axis, narrow) {
        (Axis::Age, false) => (0..=9).map(|t| f64::from(t * 10)).collect(),
        (Axis::Age, true) => (0..=4).map(|t| f64::from(t * 20)).collect(),
        (Axis::Rate, false) => vec![1.0, 5.0, 10.0, 20.0, 40.0, 60.0, 80.0, 100.0],
        (Axis::Rate, true) => vec![1.0, 10.0, 40.0, 100.0],
        (Axis::Cotation, _) => (1..=7).map(f64::from).collect(),
        (Axis::Year, _) => {
            let every = if narrow { 4 } else { 2 };
            (y0 as i32..=y1 as i32)
                .filter(|t| t % every == 0)
                .map(f64::from)
                .collect()
        }
    };
    let x_ticks = x_values
        .into_iter()
        .map(|v| Tick { at: x(v), value: v })
        .collect();

    let mut paths: [String; SLOTS] = Default::default();
    let mut counts = [0u32; SLOTS];
    let mut points = Vec::with_capacity(shown.len());
    for &i in shown {
        let p = &head.points[i];
        let px = match (axis.value(p), strip) {
            (Some(v), _) => x(v + axis.jitter() * 2.0 * spread(i)),
            (None, Some((x0, w))) => x0 + w / 2.0 + spread(i) * (w - 14.0),
            (None, None) => unreachable!("a row without the axis's value opens the strip"),
        };
        let py = y(p.value)
            + if axis.jitter() > 0.0 {
                0.0
            } else {
                spread(i * 7) * 1.5
            };
        let slot = colour.slot(p, level_of(head, p)).index();
        counts[slot] += 1;
        paths[slot].push_str(&format!("M{px:.1} {py:.1}h0"));
        points.push((px, py, i));
    }

    let box_width = if axis == Axis::Rate {
        14.0
    } else {
        ((x(d0 + axis.step()) - x(d0)) * 0.55).clamp(8.0, 26.0)
    };
    let boxes = groups(head, shown, axis)
        .into_iter()
        .filter_map(|g| {
            let s: Summary = g.summary()?;
            let (cx, w) = match (g.key, strip) {
                (Some(k), _) => (x(axis.center(k)), box_width),
                (None, Some((x0, w))) => (x0 + w / 2.0, (w * 0.35).min(30.0)),
                (None, None) => return None,
            };
            Some(BoxMark {
                x: cx,
                width: w,
                d1: y(s.d1),
                q1: y(s.q1),
                median: y(s.median),
                q3: y(s.q3),
                d9: y(s.d9),
            })
        })
        .collect();

    Layout {
        width,
        height,
        left,
        right,
        top,
        bottom,
        y_ticks,
        x_ticks,
        strip,
        paths,
        counts,
        boxes,
        points,
        placed,
    }
}

/// A fixed spread in [-0.5, 0.5) for row `i`, so a point keeps its place across filters.
fn spread(i: usize) -> f64 {
    let mut h = (i as u32).wrapping_add(1).wrapping_mul(2_654_435_761);
    h ^= h >> 15;
    f64::from(h % 1000) / 1000.0 - 0.5
}

/// The point nearest to `(x, y)` within `radius`, as its index in `head.points`.
#[cfg(feature = "hydrate")]
pub fn nearest(layout: &Layout, x: f64, y: f64, radius: f64) -> Option<usize> {
    layout
        .points
        .iter()
        .map(|&(px, py, i)| ((px - x).powi(2) + (py - y).powi(2), i))
        .filter(|(d, _)| *d <= radius * radius)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, i)| i)
}
