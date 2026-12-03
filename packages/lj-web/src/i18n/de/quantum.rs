use crate::helpers::group_thousands;
use crate::i18n::{AxisCopy, HeadCopy, QuantumUi};

use super::numbers::NUMBERS;

pub const QUANTUM: QuantumUi = QuantumUi {
    title: "Erhebung der Entschädigungen für Personenschäden in Frankreich - LibreJustice",
    description: "Die Beträge, die französische Gerichte für funktionelle Beeinträchtigung, erlittene Schmerzen und ästhetische Beeinträchtigung zusprechen, aus dem Text der Entscheidungen erhoben: Mediane, Quartile und jede Entscheidung.",
    eyebrow: "An den Entscheidungen gemessen",
    heading: "Erhebung der Entschädigungen für Personenschäden in Frankreich",
    lead: "Jeder Punkt ist ein Betrag, den ein französisches Gericht einem Opfer zugesprochen hat, erhoben aus dem Text seiner Entscheidung. Die Erhebung beschreibt, was entschieden wurde: Sie legt keinen Betrag fest.",
    sums: "erhobene Beträge",
    decisions: "Entscheidungen",
    years: "Jahre der Entscheidungen",
    span: |first, last| format!("{first} bis {last}"),
    heads: "Schadensposten",
    method_summary: "Wie die Beträge erhoben werden",
    method: &[
        "Eine künstliche Intelligenz liest jede Entscheidung zweimal. Ein Betrag kommt nur in die Erhebung, wenn beide Lesungen ihn gleich schreiben und die Rechnung der Entscheidung ihn bestätigt: eine wiedergefundene Summe, ein Satz multipliziert mit einem Punktwert. Ein Betrag, der durch eine Haftungsteilung gekürzt, durch den Antrag begrenzt oder pauschal für mehrere Posten zugesprochen wurde, bleibt draussen.",
        "Eine Entscheidung nennt nicht immer das Alter des Opfers, sein Geschlecht oder seinen Beeinträchtigungssatz. Diese Beträge bleiben in der Erhebung, unter « nicht angegeben » zusammengefasst, und jede Aufteilung sagt, welchen Anteil der Beträge sie einordnet.",
        "Die Beträge sind die des Jahres der Entscheidung, ohne Anpassung.",
        "Bei der dauerhaften funktionellen Beeinträchtigung ist der Wert eines Prozentpunkts der, den die Entscheidung nennt, sonst der zugesprochene Betrag geteilt durch den Satz.",
    ],
    head,
    euros,
    x_axis: "Waagrechte Achse",
    colour: "Farbe",
    from: "Von",
    to: "Bis",
    regime: "Haftungsgrundlage",
    sex: "Geschlecht",
    courts: "Gerichte",
    all: "alle",
    unwritten: "nicht angegeben",
    women: "Frauen",
    men: "Männer",
    woman: "Frau",
    man: "Mann",
    others: "andere",
    age: AxisCopy {
        label: "Alter des Opfers",
        named: "das Alter",
        missing: "Alter nicht angegeben",
        group: age_group,
        tick: |t| format!("{t} Jahre"),
    },
    rate: AxisCopy {
        label: "Satz der dauerhaften Beeinträchtigung",
        named: "den Satz",
        missing: "Satz nicht angegeben",
        group: rate_group,
        tick: |t| format!("{t} %"),
    },
    cotation: AxisCopy {
        label: "Einstufung (1 bis 7)",
        named: "die Einstufung",
        missing: "Einstufung nicht angegeben",
        group: |half| format!("{} / 7", decimal(f64::from(half) / 2.0)),
        tick: |t| format!("{t} / 7"),
    },
    year: AxisCopy {
        label: "Jahr der Entscheidung",
        named: "das Jahr",
        missing: "Jahr nicht angegeben",
        group: |year| year.to_string(),
        tick: |t| t.to_string(),
    },
    rate_bands: ["1 bis 9 %", "10 bis 19 %", "20 bis 49 %", "50 % und mehr"],
    age_bands: ["unter 20 Jahren", "20 bis 39 Jahre", "40 bis 59 Jahre", "60 Jahre und älter"],
    cotation_bands: ["1 bis 2 / 7", "2,5 bis 3,5 / 7", "4 bis 5 / 7", "5,5 bis 7 / 7"],
    up_to_year: |year| format!("{year} und früher"),
    order_label: "Gerichtsbarkeit",
    orders: ["ordentliche", "Verwaltung"],
    level_label: "Gericht",
    sex_label: "Geschlecht des Opfers",
    sex_named: "das Geschlecht",
    sex_missing: "Geschlecht nicht angegeben",
    regime_label: "Haftungsgrundlage",
    regime_named: "die Haftungsgrundlage",
    regime_missing: "Haftungsgrundlage nicht angegeben",
    regime_short: ["Badinter", "allgemeines Recht", "unentschuldbar", "Arztfehler"],
    level,
    regime_name,
    reading,
    chart_title: "Streudiagramm der zugesprochenen Beträge",
    median: "Median",
    half: "die Hälfte der Beträge",
    eight_in_ten: "acht von zehn",
    coverage,
    empty: "Kein Betrag in dieser Auswahl.",
    table_title: |axis| format!("Verteilung nach {axis}"),
    table_intro: "Für jede Gruppe: die Zahl der Beträge, der niedrigste, das erste Dezil, die Quartile, der Median, das letzte Dezil und der höchste. Die Hälfte der Beträge der Gruppe liegt zwischen den beiden Quartilen.",
    columns: [
        "Beträge",
        "niedrigster",
        "1. Dezil",
        "1. Quartil",
        "Median",
        "3. Quartil",
        "9. Dezil",
        "höchster",
    ],
    few: |n, values| match n {
        1 => format!("ein einziger Betrag: {values}"),
        _ => format!("weniger als fünf Beträge: {values}"),
    },
    whole_selection: "ganze Auswahl",
    awarded: "zugesprochen",
    per_month: |monthly| format!("{monthly} pro Monat geschrieben, auf den Tag umgerechnet mit einem Monat von dreissig Tagen"),
    age_years: |age| format!("{age} Jahre"),
    tip_rate: "Satz DFP",
    tip_cotation: "Einstufung",
    tip_age: "Alter",
    tip_sex: "Geschlecht",
    tip_regime: "Haftungsgrundlage",
    tip_reading: "Lesung",
    open_decision: "Klicken, um die Entscheidung zu öffnen",
};

fn head(poste: &str) -> HeadCopy {
    match poste {
        "DFP" => HeadCopy {
            label: "Dauerhafte funktionelle Beeinträchtigung",
            axis: "Wert eines Prozentpunkts",
            unit: "pro Prozentpunkt",
        },
        "SE" => HeadCopy {
            label: "Erlittene Schmerzen",
            axis: "Zugesprochener Betrag",
            unit: "",
        },
        "PEP" => HeadCopy {
            label: "Dauerhafte ästhetische Beeinträchtigung",
            axis: "Zugesprochener Betrag",
            unit: "",
        },
        "PET" => HeadCopy {
            label: "Vorübergehende ästhetische Beeinträchtigung",
            axis: "Zugesprochener Betrag",
            unit: "",
        },
        _ => HeadCopy {
            label: "Vorübergehende funktionelle Beeinträchtigung",
            axis: "Satz eines Tages vollständiger Beeinträchtigung",
            unit: "pro Tag vollständiger Beeinträchtigung",
        },
    }
}

fn decimal(v: f64) -> String {
    let whole = v.trunc() as i64;
    let cents = ((v - v.trunc()) * 100.0).round() as i64;
    match cents {
        0 => group_thousands(&NUMBERS, whole),
        c if c % 10 == 0 => format!("{}.{}", group_thousands(&NUMBERS, whole), c / 10),
        c => format!("{}.{c:02}", group_thousands(&NUMBERS, whole)),
    }
}

fn euros(v: f64) -> String {
    let written = match v >= 100.0 {
        true => group_thousands(&NUMBERS, v.round() as i64),
        false => match ((v * 100.0).round() as i64) % 100 {
            0 => group_thousands(&NUMBERS, v.round() as i64),
            c => format!("{}.{:02}", group_thousands(&NUMBERS, v.trunc() as i64), c),
        },
    };
    (NUMBERS.euros)(&written)
}

fn age_group(band: i32) -> String {
    match band {
        0 => "unter 10 Jahren".to_string(),
        8 => "80 Jahre und mehr".to_string(),
        b => format!("{} bis {} Jahre", b * 10, b * 10 + 9),
    }
}

fn rate_group(band: i32) -> String {
    [
        "1 bis 5 %",
        "6 bis 10 %",
        "11 bis 15 %",
        "16 bis 20 %",
        "21 bis 30 %",
        "31 bis 50 %",
        "über 50 %",
    ][band as usize]
        .to_string()
}

fn level(code: &str) -> (&'static str, &'static str) {
    match code {
        "tj" => ("Gerichte erster Instanz", "TJ"),
        "ca" => ("Berufungsgerichte", "CA"),
        "ta" => ("Verwaltungsgerichte", "TA"),
        "caa" => ("Verwaltungsberufungsgerichte", "CAA"),
        "ce" => ("Conseil d'État", "CE"),
        _ => ("Cour de cassation", "Cass."),
    }
}

fn regime_name(code: &str) -> &'static str {
    match code {
        "badinter" => "Loi Badinter (Verkehrsunfall)",
        "droit_commun" => "allgemeines Recht",
        "faute_inexcusable" => "unentschuldbares Verschulden",
        "medicale_faute" => "ärztliches Verschulden",
        "medicale_solidarite" => "nationale Solidarität",
        "nosocomiale" => "Spitalinfektion",
        "fgti" => "Straftat (FGTI)",
        "fiva" => "Asbest (FIVA)",
        "civen" => "Atomversuche (CIVEN)",
        "gav" => "Unfallversicherung des täglichen Lebens",
        _ => "andere Grundlage",
    }
}

fn reading(version: i16) -> &'static str {
    match version {
        1000 => "überprüfte Lesung",
        500 => "zwei übereinstimmende Lesungen",
        _ => "automatische Extraktion",
    }
}

fn coverage(total: u32, placed: u32, named: &str) -> String {
    let n = |v: u32| group_thousands(&NUMBERS, i64::from(v));
    match (total, total - placed) {
        (0, _) => "Kein Betrag in dieser Auswahl.".to_string(),
        (t, 0) => format!("{} Beträge in der Auswahl, alle auf der Achse eingeordnet.", n(t)),
        (t, missing) => format!(
            "{} Beträge in der Auswahl. Die Achse ordnet {} ein ({} %); {} geben {named} nicht an und stehen in der Spalte « nicht angegeben ».",
            n(t),
            n(placed),
            (100 * placed + t / 2) / t,
            n(missing)
        ),
    }
}
