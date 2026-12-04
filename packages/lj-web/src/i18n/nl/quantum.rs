use crate::helpers::group_thousands;
use crate::i18n::{AxisCopy, HeadCopy, QuantumUi};

use super::numbers::NUMBERS;

pub const QUANTUM: QuantumUi = QuantumUi {
    title: "Overzicht van de vergoedingen voor lichamelijke schade in Frankrijk - LibreJustice",
    description: "De bedragen die Franse rechtbanken toekennen voor functioneel deficit, doorstane pijn en esthetische schade, opgetekend uit de tekst van de uitspraken: medianen, kwartielen en elke uitspraak.",
    eyebrow: "Gemeten op de uitspraken",
    heading: "Overzicht van de vergoedingen voor lichamelijke schade in Frankrijk",
    lead: "Elk punt is een bedrag dat een Franse rechtbank aan een slachtoffer heeft toegekend, opgetekend uit de tekst van de uitspraak. Het overzicht beschrijft wat beslist is: het legt geen enkel bedrag vast.",
    sums: "opgetekende bedragen",
    decisions: "uitspraken",
    years: "jaren van de uitspraken",
    span: |first, last| format!("{first} tot {last}"),
    heads: "schadeposten",
    method_summary: "Hoe de bedragen worden opgetekend",
    method: &[
        "Een artificiële intelligentie leest elke uitspraak twee keer. Een bedrag komt pas in het overzicht als beide lezingen het gelijk schrijven en de berekening van de uitspraak het bevestigt: een teruggevonden totaal, een percentage vermenigvuldigd met een puntwaarde. Een bedrag dat verminderd is door een verdeling van aansprakelijkheid, begrensd door de vordering of in één keer voor meerdere posten toegekend, blijft erbuiten.",
        "Een uitspraak vermeldt niet altijd de leeftijd van het slachtoffer, het geslacht of het percentage van het deficit. Die bedragen blijven in het overzicht, gegroepeerd onder « niet vermeld », en elke verdeling zegt welk deel van de bedragen ze plaatst.",
        "De bedragen zijn die van het jaar van de uitspraak, zonder indexering.",
        "Voor het blijvend functioneel deficit is de waarde van een procentpunt de waarde die de uitspraak vermeldt, en anders het toegekende bedrag gedeeld door het percentage.",
    ],
    head,
    euros,
    x_axis: "Horizontale as",
    colour: "Kleur",
    from: "Vanaf",
    to: "Tot",
    regime: "Grondslag",
    sex: "Geslacht",
    courts: "Rechtbanken",
    all: "alle",
    unwritten: "niet vermeld",
    women: "vrouwen",
    men: "mannen",
    woman: "vrouw",
    man: "man",
    others: "andere",
    age: AxisCopy {
        label: "Leeftijd van het slachtoffer",
        named: "de leeftijd",
        missing: "leeftijd niet vermeld",
        group: age_group,
        tick: |t| format!("{t} jaar"),
    },
    rate: AxisCopy {
        label: "Percentage blijvend deficit",
        named: "het percentage",
        missing: "percentage niet vermeld",
        group: rate_group,
        tick: |t| format!("{t} %"),
    },
    cotation: AxisCopy {
        label: "Quotering (1 tot 7)",
        named: "de quotering",
        missing: "quotering niet vermeld",
        group: |half| format!("{} / 7", decimal(f64::from(half) / 2.0)),
        tick: |t| format!("{t} / 7"),
    },
    year: AxisCopy {
        label: "Jaar van de uitspraak",
        named: "het jaar",
        missing: "jaar niet vermeld",
        group: |year| year.to_string(),
        tick: |t| t.to_string(),
    },
    rate_bands: ["1 tot 9 %", "10 tot 19 %", "20 tot 49 %", "50 % en meer"],
    age_bands: ["jonger dan 20 jaar", "20 tot 39 jaar", "40 tot 59 jaar", "60 jaar en ouder"],
    cotation_bands: ["1 tot 2 / 7", "2,5 tot 3,5 / 7", "4 tot 5 / 7", "5,5 tot 7 / 7"],
    up_to_year: |year| format!("{year} en eerder"),
    order_label: "Rechtsorde",
    orders: ["gewone rechter", "bestuursrechter"],
    level_label: "Rechtbank",
    sex_label: "Geslacht van het slachtoffer",
    sex_named: "het geslacht",
    sex_missing: "geslacht niet vermeld",
    regime_label: "Grondslag",
    regime_named: "de grondslag",
    regime_missing: "grondslag niet vermeld",
    regime_short: ["Badinter", "gemeen recht", "onverschoonbaar", "medische fout"],
    level,
    regime_name,
    reading,
    chart_title: "Puntenwolk van de toegekende bedragen",
    median: "mediaan",
    half: "de helft van de bedragen",
    eight_in_ten: "acht op tien",
    coverage,
    empty: "Geen bedrag in deze selectie.",
    table_title: |axis| format!("Verdeling naar {}", lowercase_first(axis)),
    table_intro: "Voor elke groep: het aantal bedragen, het laagste, het eerste deciel, de kwartielen, de mediaan, het laatste deciel en het hoogste. De helft van de bedragen van de groep ligt tussen de twee kwartielen.",
    columns: [
        "bedragen",
        "laagste",
        "1e deciel",
        "1e kwartiel",
        "mediaan",
        "3e kwartiel",
        "9e deciel",
        "hoogste",
    ],
    few: |n, values| match n {
        1 => format!("één enkel bedrag: {values}"),
        _ => format!("minder dan vijf bedragen: {values}"),
    },
    whole_selection: "hele selectie",
    awarded: "toegekend",
    per_month: |monthly| format!("{monthly} per maand geschreven, omgerekend per dag op een maand van dertig dagen"),
    age_years: |age| format!("{age} jaar"),
    tip_rate: "percentage DFP",
    tip_cotation: "quotering",
    tip_age: "leeftijd",
    tip_sex: "geslacht",
    tip_regime: "grondslag",
    tip_reading: "lezing",
    open_decision: "Klik om de uitspraak te openen",
};

fn head(poste: &str) -> HeadCopy {
    match poste {
        "DFP" => HeadCopy {
            label: "Blijvend functioneel deficit",
            axis: "Waarde van een procentpunt",
            unit: "per procentpunt",
        },
        "SE" => HeadCopy {
            label: "Doorstane pijn",
            axis: "Toegekend bedrag",
            unit: "",
        },
        "PEP" => HeadCopy {
            label: "Blijvende esthetische schade",
            axis: "Toegekend bedrag",
            unit: "",
        },
        "PET" => HeadCopy {
            label: "Tijdelijke esthetische schade",
            axis: "Toegekend bedrag",
            unit: "",
        },
        _ => HeadCopy {
            label: "Tijdelijk functioneel deficit",
            axis: "Tarief van een dag volledig deficit",
            unit: "per dag volledig deficit",
        },
    }
}

fn decimal(v: f64) -> String {
    let whole = v.trunc() as i64;
    let cents = ((v - v.trunc()) * 100.0).round() as i64;
    match cents {
        0 => group_thousands(&NUMBERS, whole),
        c if c % 10 == 0 => format!("{},{}", group_thousands(&NUMBERS, whole), c / 10),
        c => format!("{},{c:02}", group_thousands(&NUMBERS, whole)),
    }
}

fn euros(v: f64) -> String {
    let written = match v >= 100.0 {
        true => group_thousands(&NUMBERS, v.round() as i64),
        false => match ((v * 100.0).round() as i64) % 100 {
            0 => group_thousands(&NUMBERS, v.round() as i64),
            c => format!("{},{:02}", group_thousands(&NUMBERS, v.trunc() as i64), c),
        },
    };
    (NUMBERS.euros)(&written)
}

fn age_group(band: i32) -> String {
    match band {
        0 => "jonger dan 10 jaar".to_string(),
        8 => "80 jaar en ouder".to_string(),
        b => format!("{} tot {} jaar", b * 10, b * 10 + 9),
    }
}

fn rate_group(band: i32) -> String {
    [
        "1 tot 5 %",
        "6 tot 10 %",
        "11 tot 15 %",
        "16 tot 20 %",
        "21 tot 30 %",
        "31 tot 50 %",
        "meer dan 50 %",
    ][band as usize]
        .to_string()
}

fn level(code: &str) -> (&'static str, &'static str) {
    match code {
        "tj" => ("rechtbanken van eerste aanleg", "TJ"),
        "ca" => ("hoven van beroep", "CA"),
        "ta" => ("administratieve rechtbanken", "TA"),
        "caa" => ("administratieve hoven van beroep", "CAA"),
        "ce" => ("Conseil d'État", "CE"),
        _ => ("Cour de cassation", "Cass."),
    }
}

fn regime_name(code: &str) -> &'static str {
    match code {
        "badinter" => "wet-Badinter (verkeersongeval)",
        "droit_commun" => "gemeen recht",
        "faute_inexcusable" => "onverschoonbare fout",
        "medicale_faute" => "medische fout",
        "medicale_solidarite" => "nationale solidariteit",
        "nosocomiale" => "ziekenhuisinfectie",
        "fgti" => "misdrijf (FGTI)",
        "fiva" => "asbest (FIVA)",
        "civen" => "kernproeven (CIVEN)",
        "gav" => "ongevallenverzekering privéleven",
        _ => "andere grondslag",
    }
}

fn reading(version: i16) -> &'static str {
    match version {
        1000 => "nagekeken lezing",
        500 => "twee overeenstemmende lezingen",
        _ => "automatische extractie",
    }
}

fn coverage(total: u32, placed: u32, named: &str) -> String {
    let n = |v: u32| group_thousands(&NUMBERS, i64::from(v));
    match (total, total - placed) {
        (0, _) => "Geen bedrag in deze selectie.".to_string(),
        (t, 0) => format!("{} bedragen in de selectie, alle op de as geplaatst.", n(t)),
        (t, missing) => format!(
            "{} bedragen in de selectie. De as plaatst er {} ({} %); {} vermelden {named} niet en staan in de kolom « niet vermeld ».",
            n(t),
            n(placed),
            (100 * placed + t / 2) / t,
            n(missing)
        ),
    }
}

fn lowercase_first(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}
