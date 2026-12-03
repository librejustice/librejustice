//! What the reader chooses on the survey's page, and the chart it draws: pure, so
//! the server renders the default view and the browser every other.

use lj_dtos::{QuantumHeadResponse, QuantumPoint};

use super::stats::{self, Group, Summary};

/// A variable of a row, which the reader puts on the horizontal axis or in colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dim {
    Year,
    Age,
    Rate,
    Cotation,
    Sex,
    Regime,
    Level,
    Order,
}

impl Dim {
    pub fn code(self) -> &'static str {
        match self {
            Dim::Year => "year",
            Dim::Age => "age",
            Dim::Rate => "rate",
            Dim::Cotation => "cotation",
            Dim::Sex => "sex",
            Dim::Regime => "regime",
            Dim::Level => "level",
            Dim::Order => "order",
        }
    }

    /// A number the axis places points along, rather than a category with a column each.
    pub fn numeric(self) -> bool {
        matches!(self, Dim::Year | Dim::Age | Dim::Rate | Dim::Cotation)
    }

    /// The pairs the page refuses: a variable with itself, and the order with the
    /// level it follows from.
    pub fn clashes(self, other: Dim) -> bool {
        self == other
            || matches!(
                (self, other),
                (Dim::Level, Dim::Order) | (Dim::Order, Dim::Level)
            )
    }

    fn value(self, p: &QuantumPoint) -> Option<f64> {
        match self {
            Dim::Age => p.age.map(f64::from),
            Dim::Rate => p.rate,
            Dim::Cotation => p.cotation,
            Dim::Year => p.year.map(f64::from),
            _ => None,
        }
    }

    /// The group a row falls in: a band of a number, a category's index; `None` when
    /// the decision does not write the variable.
    pub fn key(self, p: &QuantumPoint, level: &str) -> Option<i32> {
        match self {
            Dim::Age => p.age.map(stats::age_band),
            Dim::Rate => p.rate.map(stats::rate_band),
            Dim::Cotation => p.cotation.map(stats::cotation_half),
            Dim::Year => p.year.map(i32::from),
            Dim::Sex => match p.sex.as_deref() {
                Some("F") => Some(0),
                Some("M") => Some(1),
                _ => None,
            },
            Dim::Regime => p.regimes.first().map(|_| {
                REGIMES
                    .iter()
                    .position(|r| p.regimes.iter().any(|x| x == r))
                    .unwrap_or(REGIMES.len()) as i32
            }),
            Dim::Level => LEVELS.iter().position(|l| *l == level).map(|i| i as i32),
            Dim::Order => Some(match level {
                "ta" | "caa" | "ce" => 1,
                _ => 0,
            }),
        }
    }

    /// A row's colour: a band of a number, a category, the rest, or not written.
    pub fn slot(self, p: &QuantumPoint, level: &str, last_year: i16) -> Slot {
        let band = match self {
            Dim::Rate => p
                .rate
                .map(|r| [10.0, 20.0, 50.0].iter().filter(|b| r >= **b).count()),
            Dim::Age => p
                .age
                .map(|a| [20, 40, 60].iter().filter(|b| a >= **b).count()),
            Dim::Cotation => p
                .cotation
                .map(|c| [2.5, 4.0, 5.5].iter().filter(|b| c >= **b).count()),
            Dim::Year => p.year.map(|y| (y - (last_year - 3)).clamp(0, 3) as usize),
            _ => self.key(p, level).map(|k| k as usize),
        };
        match band {
            None => Slot::Unwritten,
            Some(i) if i < 4 => Slot::Category(i),
            Some(_) => Slot::Other,
        }
    }

    fn center(self, key: i32) -> f64 {
        match self {
            Dim::Age => f64::from(key * 10 + 5),
            Dim::Rate => [3.0, 8.0, 13.0, 18.0, 25.5, 40.5, 70.0][key as usize],
            Dim::Cotation => f64::from(key) / 2.0,
            _ => f64::from(key),
        }
    }

    /// The spread a point is moved by, sideways, on an axis whose values stack.
    fn jitter(self) -> f64 {
        match self {
            Dim::Cotation => 0.16,
            Dim::Year => 0.32,
            _ => 0.0,
        }
    }

    /// The width a group's box may take, in the axis's own units.
    fn step(self) -> f64 {
        match self {
            Dim::Age => 10.0,
            Dim::Rate => 5.0,
            Dim::Cotation => 0.5,
            _ => 1.0,
        }
    }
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

/// The variables a head offers in both menus, then its default axis and colour.
pub fn choices(poste: &str) -> (&'static [Dim], Dim, Dim) {
    use Dim::*;
    match poste {
        "DFP" => (&[Age, Rate, Year, Sex, Regime, Level, Order], Age, Rate),
        "SE" | "PEP" => (
            &[Cotation, Age, Rate, Year, Sex, Regime, Level, Order],
            Cotation,
            Order,
        ),
        "PET" => (
            &[Cotation, Age, Year, Sex, Regime, Level, Order],
            Cotation,
            Order,
        ),
        _ => (&[Year, Age, Sex, Regime, Level, Order], Year, Order),
    }
}

/// The partner kept when the reader sets one menu to `picked`: the other menu's
/// variable, else the one `picked` replaces, else the first that fits.
pub fn partner(dims: &[Dim], picked: Dim, other: Dim, replaced: Dim) -> Dim {
    [other, replaced]
        .into_iter()
        .chain(dims.iter().copied())
        .find(|d| !d.clashes(picked))
        .expect("a head offers at least two variables that do not clash")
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
pub fn groups(head: &QuantumHeadResponse, shown: &[usize], axis: Dim) -> Vec<Group> {
    stats::split(shown.iter().map(|&i| {
        let p = &head.points[i];
        (axis.key(p, level_of(head, p)), p.value)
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

/// A tick of the axis: a value of a number, a category's key.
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
    /// Every other category's name a line lower, when the columns are too narrow for them.
    pub staggered: bool,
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
    axis: Dim,
    colour: Dim,
    width: f64,
) -> Layout {
    let narrow = width < NARROW;
    let staggered = narrow && axis == Dim::Regime;
    let height = if narrow { 380.0 } else { 470.0 };
    let (left, top) = (if narrow { 60.0 } else { 78.0 }, 26.0);
    let bottom = height - if staggered { 54.0 } else { 42.0 };
    let key = |i: usize| {
        let p = &head.points[i];
        axis.key(p, level_of(head, p))
    };
    let placed = shown.iter().filter(|&&i| key(i).is_some()).count() as u32;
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

    let mut y_ticks = Vec::new();
    for k in l0.floor() as i32..=l1.ceil() as i32 {
        for m in [1.0, 2.0, 5.0] {
            let t = m * 10f64.powi(k);
            if (lo..=hi).contains(&t) {
                y_ticks.push(Tick { at: y(t), value: t });
            }
        }
    }

    let years = head.points.iter().filter_map(|p| p.year);
    let (y0, y1) = (
        f64::from(years.clone().min().unwrap_or(head.first_year)),
        f64::from(years.max().unwrap_or(head.last_year)),
    );
    let (d0, d1) = match axis {
        Dim::Age => (0.0, 95.0),
        Dim::Rate => (0.0, 100.0),
        Dim::Cotation => (0.25, 7.5),
        _ => (y0 - 0.6, y1 + 0.6),
    };
    let f = |v: f64| if axis == Dim::Rate { v.sqrt() } else { v };
    let x = |v: f64| left + (f(v) - f(d0)) / (f(d1) - f(d0)) * (right - left);

    let mut columns: Vec<i32> = match axis.numeric() {
        true => Vec::new(),
        false => (0..head.points.len()).filter_map(key).collect(),
    };
    columns.sort_unstable();
    columns.dedup();
    let column_width = (right - left) / columns.len().max(1) as f64;
    let column = |k: i32| {
        let at = columns.iter().position(|c| *c == k).unwrap_or(0);
        left + (at as f64 + 0.5) * column_width
    };

    let x_values: Vec<f64> = match (axis, narrow) {
        (Dim::Age, false) => (0..=9).map(|t| f64::from(t * 10)).collect(),
        (Dim::Age, true) => (0..=4).map(|t| f64::from(t * 20)).collect(),
        (Dim::Rate, false) => vec![1.0, 5.0, 10.0, 20.0, 40.0, 60.0, 80.0, 100.0],
        (Dim::Rate, true) => vec![1.0, 10.0, 40.0, 100.0],
        (Dim::Cotation, _) => (1..=7).map(f64::from).collect(),
        (Dim::Year, _) => {
            let every = if narrow { 4 } else { 2 };
            (y0 as i32..=y1 as i32)
                .filter(|t| t % every == 0)
                .map(f64::from)
                .collect()
        }
        _ => columns.iter().map(|k| f64::from(*k)).collect(),
    };
    let x_ticks = x_values
        .into_iter()
        .map(|v| Tick {
            at: if axis.numeric() {
                x(v)
            } else {
                column(v as i32)
            },
            value: v,
        })
        .collect();

    let mut paths: [String; SLOTS] = Default::default();
    let mut counts = [0u32; SLOTS];
    let mut points = Vec::with_capacity(shown.len());
    for &i in shown {
        let p = &head.points[i];
        let px = match (key(i), strip) {
            (Some(k), _) if !axis.numeric() => column(k) + spread(i) * column_width * 0.6,
            (Some(_), _) => {
                let v = axis.value(p).expect("a numeric key comes from a value");
                x(v + axis.jitter() * 2.0 * spread(i))
            }
            (None, Some((x0, w))) => x0 + w / 2.0 + spread(i) * (w - 14.0),
            (None, None) => unreachable!("a row without the axis's value opens the strip"),
        };
        let py = y(p.value)
            + if axis.jitter() > 0.0 || !axis.numeric() {
                0.0
            } else {
                spread(i * 7) * 1.5
            };
        let slot = colour.slot(p, level_of(head, p), head.last_year).index();
        counts[slot] += 1;
        paths[slot].push_str(&format!("M{px:.1} {py:.1}h0"));
        points.push((px, py, i));
    }

    let box_width = match axis {
        Dim::Rate => 14.0,
        a if !a.numeric() => (column_width * 0.4).clamp(8.0, 30.0),
        a => ((x(d0 + a.step()) - x(d0)) * 0.55).clamp(8.0, 26.0),
    };
    let boxes = groups(head, shown, axis)
        .into_iter()
        .filter_map(|g| {
            let s: Summary = g.summary()?;
            let (cx, w) = match (g.key, strip) {
                (Some(k), _) if !axis.numeric() => (column(k), box_width),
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
        staggered,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_never_takes_the_other_ones_variable() {
        let (dims, axis, colour) = choices("DFP");
        assert_eq!(partner(dims, Dim::Rate, colour, axis), Dim::Age);
        assert_eq!(partner(dims, Dim::Sex, colour, axis), Dim::Rate);
        assert_eq!(partner(dims, Dim::Level, Dim::Order, Dim::Level), Dim::Age);
        assert_eq!(partner(dims, Dim::Order, Dim::Level, Dim::Sex), Dim::Sex);
        for &a in dims {
            for &c in dims {
                assert!(!partner(dims, a, c, Dim::Age).clashes(a));
            }
        }
    }

    #[test]
    fn the_years_as_a_colour_are_the_last_three_and_all_before() {
        let point = |year| QuantumPoint {
            decision: 0,
            value: 1.0,
            amount: None,
            monthly: None,
            age: None,
            sex: None,
            rate: None,
            cotation: None,
            year: Some(year),
            regimes: Vec::new(),
            reading: 1,
        };
        let slot = |year| Dim::Year.slot(&point(year), "tj", 2026);
        assert_eq!(slot(2012), Slot::Category(0));
        assert_eq!(slot(2023), Slot::Category(0));
        assert_eq!(slot(2024), Slot::Category(1));
        assert_eq!(slot(2026), Slot::Category(3));
    }
}
