/// The bodily-injury survey's page.
pub struct QuantumUi {
    pub title: &'static str,
    pub description: &'static str,
    pub eyebrow: &'static str,
    pub heading: &'static str,
    pub lead: &'static str,
    pub sums: &'static str,
    pub decisions: &'static str,
    pub years: &'static str,
    /// The first and the last year of the survey.
    pub span: fn(i16, i16) -> String,
    pub heads: &'static str,
    pub method_summary: &'static str,
    pub method: &'static [&'static str],
    pub head: fn(&str) -> HeadCopy,
    /// An amount in euros, cents written below a hundred.
    pub euros: fn(f64) -> String,
    pub x_axis: &'static str,
    pub colour: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub regime: &'static str,
    pub sex: &'static str,
    pub courts: &'static str,
    pub all: &'static str,
    pub unwritten: &'static str,
    pub women: &'static str,
    pub men: &'static str,
    pub woman: &'static str,
    pub man: &'static str,
    pub others: &'static str,
    pub age: AxisCopy,
    pub rate: AxisCopy,
    pub cotation: AxisCopy,
    pub year: AxisCopy,
    /// The rate, the age and the cotation in four bands each, as a colour.
    pub rate_bands: [&'static str; 4],
    pub age_bands: [&'static str; 4],
    pub cotation_bands: [&'static str; 4],
    /// The first band of the years as a colour: the year given and every one before.
    pub up_to_year: fn(i16) -> String,
    pub order_label: &'static str,
    pub orders: [&'static str; 2],
    pub level_label: &'static str,
    pub sex_label: &'static str,
    pub sex_named: &'static str,
    pub sex_missing: &'static str,
    pub regime_label: &'static str,
    pub regime_named: &'static str,
    pub regime_missing: &'static str,
    /// The four regimes a colour or a column names, short enough for a column.
    pub regime_short: [&'static str; 4],
    /// A court level by its code, `tj`, `ca`, `ta`, `caa`, `ce` or `cc`: its name, its short form.
    pub level: fn(&str) -> (&'static str, &'static str),
    pub regime_name: fn(&str) -> &'static str,
    /// A reading by its version, 1000, 500 or 1.
    pub reading: fn(i16) -> &'static str,
    pub chart_title: &'static str,
    pub median: &'static str,
    pub half: &'static str,
    pub eight_in_ten: &'static str,
    /// Rows in the selection, rows the axis places, and the variable the others do not write.
    pub coverage: fn(u32, u32, &str) -> String,
    pub empty: &'static str,
    /// « Répartition par âge de la victime », from the axis's label.
    pub table_title: fn(&str) -> String,
    pub table_intro: &'static str,
    pub columns: [&'static str; 8],
    /// A group too small for quantiles, from its count and its amounts already written.
    pub few: fn(usize, &str) -> String,
    pub whole_selection: &'static str,
    pub awarded: &'static str,
    /// The monthly tariff a daily one was drawn from, already written.
    pub per_month: fn(&str) -> String,
    pub age_years: fn(i16) -> String,
    pub tip_rate: &'static str,
    pub tip_cotation: &'static str,
    pub tip_age: &'static str,
    pub tip_sex: &'static str,
    pub tip_regime: &'static str,
    pub tip_reading: &'static str,
    pub open_decision: &'static str,
}

/// A head of damage: its name, the title of the axis its values stand on, their unit.
pub struct HeadCopy {
    pub label: &'static str,
    pub axis: &'static str,
    pub unit: &'static str,
}

/// A variable the scatter can place on its horizontal axis.
pub struct AxisCopy {
    pub label: &'static str,
    /// The variable named in a sentence, « l'âge ».
    pub named: &'static str,
    /// The label of its group of rows that do not write it.
    pub missing: &'static str,
    /// A group's label from its key: an age or rate band, a cotation in half points, a year.
    pub group: fn(i32) -> String,
    /// A tick's label from its value.
    pub tick: fn(f64) -> String,
}
