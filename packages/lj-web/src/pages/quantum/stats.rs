//! Groups and quantiles of the survey's rows, computed again on each filter.

/// Under this many rows a group shows its values and no quantile.
pub const MIN_QUANTILES: usize = 5;

/// The spread of a group of at least [`MIN_QUANTILES`] values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub min: f64,
    pub d1: f64,
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub d9: f64,
    pub max: f64,
}

/// Interpolated between the two closest ranks, `(n - 1) * q` (Hyndman and Fan's type 7).
pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    let pos = (sorted.len() - 1) as f64 * q;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// `None` under [`MIN_QUANTILES`] values.
pub fn summary(sorted: &[f64]) -> Option<Summary> {
    (sorted.len() >= MIN_QUANTILES).then(|| Summary {
        min: sorted[0],
        d1: quantile(sorted, 0.1),
        q1: quantile(sorted, 0.25),
        median: quantile(sorted, 0.5),
        q3: quantile(sorted, 0.75),
        d9: quantile(sorted, 0.9),
        max: sorted[sorted.len() - 1],
    })
}

/// The values of one group, sorted. `key` is `None` for the rows that do not
/// write the variable the split is made on.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub key: Option<i32>,
    pub values: Vec<f64>,
}

impl Group {
    pub fn summary(&self) -> Option<Summary> {
        summary(&self.values)
    }
}

/// Every row in exactly one group: the keyed groups in key order, the rows
/// without a key in a last group of their own.
pub fn split(rows: impl IntoIterator<Item = (Option<i32>, f64)>) -> Vec<Group> {
    let mut keyed: std::collections::BTreeMap<i32, Vec<f64>> = Default::default();
    let mut unwritten = Vec::new();
    for (key, value) in rows {
        match key {
            Some(k) => keyed.entry(k).or_default().push(value),
            None => unwritten.push(value),
        }
    }
    let mut groups: Vec<Group> = keyed
        .into_iter()
        .map(|(k, values)| Group {
            key: Some(k),
            values,
        })
        .collect();
    if !unwritten.is_empty() {
        groups.push(Group {
            key: None,
            values: unwritten,
        });
    }
    for g in &mut groups {
        g.values.sort_by(f64::total_cmp);
    }
    groups
}

/// Age bands of ten years, the last one open: 0 is under ten, 8 is eighty and over.
pub fn age_band(age: i16) -> i32 {
    (i32::from(age) / 10).clamp(0, 8)
}

/// The permanent deficit rate in seven bands: 1 to 5, 6 to 10, 11 to 15, 16 to 20,
/// 21 to 30, 31 to 50, over 50.
pub fn rate_band(rate: f64) -> i32 {
    [5.0, 10.0, 15.0, 20.0, 30.0, 50.0]
        .iter()
        .position(|bound| rate <= *bound)
        .unwrap_or(6) as i32
}

/// The cotation rounded to the half point, in half points: 7 for 3.5 / 7.
pub fn cotation_half(cotation: f64) -> i32 {
    (cotation * 2.0).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_interpolate_between_the_two_closest_ranks() {
        assert_eq!(quantile(&[7.0], 0.5), 7.0);
        assert_eq!(quantile(&[1.0, 3.0], 0.5), 2.0);
        assert_eq!(quantile(&[1.0, 3.0], 0.25), 1.5);
        let five = [10.0, 20.0, 30.0, 40.0, 100.0];
        assert_eq!(quantile(&five, 0.25), 20.0);
        assert_eq!(quantile(&five, 0.5), 30.0);
        assert_eq!(quantile(&five, 0.75), 40.0);
        assert_eq!(quantile(&five, 0.9), 76.0);
        assert_eq!(quantile(&five, 0.1), 14.0);
    }

    #[test]
    fn a_group_under_five_values_has_no_quantiles() {
        assert_eq!(summary(&[1.0, 2.0, 3.0, 4.0]), None);
        let s = summary(&[1.0, 2.0, 3.0, 4.0, 5.0]).unwrap();
        assert_eq!((s.min, s.median, s.max), (1.0, 3.0, 5.0));
    }

    #[test]
    fn a_split_keeps_the_rows_without_the_variable_in_a_last_group() {
        let rows = [
            (Some(3), 5.0),
            (None, 9.0),
            (Some(1), 2.0),
            (Some(3), 1.0),
            (None, 4.0),
        ];
        let groups = split(rows);
        assert_eq!(
            groups,
            vec![
                Group {
                    key: Some(1),
                    values: vec![2.0]
                },
                Group {
                    key: Some(3),
                    values: vec![1.0, 5.0]
                },
                Group {
                    key: None,
                    values: vec![4.0, 9.0]
                },
            ]
        );
        assert_eq!(
            groups.iter().map(|g| g.values.len()).sum::<usize>(),
            rows.len()
        );
        assert!(split([(Some(2), 1.0)]).iter().all(|g| g.key.is_some()));
    }

    #[test]
    fn bands_close_on_their_upper_bound() {
        assert_eq!(
            [1.0, 5.0, 5.5, 10.0, 20.0, 21.0, 50.0, 51.0, 100.0].map(rate_band),
            [0, 0, 1, 1, 3, 4, 5, 6, 6]
        );
        assert_eq!([0, 9, 10, 79, 80, 95].map(age_band), [0, 0, 1, 7, 8, 8]);
        assert_eq!([1.0, 2.5, 3.25, 7.0].map(cotation_half), [2, 5, 7, 14]);
    }
}
