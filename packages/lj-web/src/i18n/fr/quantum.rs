use crate::helpers::group_thousands;
use crate::i18n::{AxisCopy, HeadCopy, QuantumUi};

use super::numbers::NUMBERS;

pub const QUANTUM: QuantumUi = QuantumUi {
    title: "Relevé des indemnisations du préjudice corporel - LibreJustice",
    description: "Les sommes allouées par les juridictions pour le déficit fonctionnel, les souffrances endurées et le préjudice esthétique, relevées dans le texte des décisions : médianes, quartiles et chaque décision.",
    eyebrow: "Mesuré sur les décisions",
    heading: "Relevé des indemnisations du préjudice corporel",
    lead: "Chaque point est une somme qu'une juridiction a allouée à une victime, relevée dans le texte de sa décision. Le relevé décrit ce qui a été jugé : il ne fixe aucun montant.",
    sums: "sommes relevées",
    decisions: "décisions",
    years: "années des décisions",
    span: |first, last| format!("{first} à {last}"),
    heads: "postes de préjudice",
    method_summary: "Comment les sommes sont relevées",
    method: &[
        "Une intelligence artificielle lit chaque décision deux fois. Une somme n'entre au relevé que si les deux lectures l'écrivent à l'identique, et que l'arithmétique de la décision la confirme : un total retrouvé, un taux multiplié par une valeur du point. Une somme réduite par un partage de responsabilité, plafonnée par la demande ou allouée en bloc pour plusieurs postes reste en dehors.",
        "Une décision n'écrit pas toujours l'âge de la victime, son sexe ou son taux de déficit. Ces sommes restent au relevé, regroupées sous « non écrit », et chaque répartition dit la part des sommes qu'elle place.",
        "Les montants sont ceux de l'année de la décision, sans actualisation.",
        "Pour le déficit fonctionnel permanent, la valeur du point est celle qu'écrit la décision, sinon la somme allouée divisée par le taux.",
    ],
    head,
    euros,
    x_axis: "Axe horizontal",
    colour: "Couleur",
    from: "Depuis",
    to: "Jusqu'à",
    regime: "Régime",
    sex: "Sexe",
    courts: "Juridictions",
    all: "tous",
    unwritten: "non écrit",
    women: "femmes",
    men: "hommes",
    woman: "femme",
    man: "homme",
    others: "autres",
    age: AxisCopy {
        label: "Âge de la victime",
        named: "l'âge",
        missing: "âge non écrit",
        group: age_group,
        tick: |t| format!("{t} ans"),
    },
    rate: AxisCopy {
        label: "Taux de déficit permanent",
        named: "le taux",
        missing: "taux non écrit",
        group: rate_group,
        tick: |t| format!("{t} %"),
    },
    cotation: AxisCopy {
        label: "Cotation (1 à 7)",
        named: "la cotation",
        missing: "cotation non écrite",
        group: |half| format!("{} / 7", decimal(f64::from(half) / 2.0)),
        tick: |t| format!("{t} / 7"),
    },
    year: AxisCopy {
        label: "Année de la décision",
        named: "l'année",
        missing: "année non écrite",
        group: |year| year.to_string(),
        tick: |t| t.to_string(),
    },
    rate_bands: ["1 à 9 %", "10 à 19 %", "20 à 49 %", "50 % et plus"],
    age_bands: ["moins de 20 ans", "20 à 39 ans", "40 à 59 ans", "60 ans et plus"],
    cotation_bands: ["1 à 2 / 7", "2,5 à 3,5 / 7", "4 à 5 / 7", "5,5 à 7 / 7"],
    up_to_year: |year| format!("{year} et avant"),
    order_label: "Ordre de juridiction",
    orders: ["judiciaire", "administratif"],
    level_label: "Juridiction",
    sex_label: "Sexe de la victime",
    sex_named: "le sexe",
    sex_missing: "sexe non écrit",
    regime_label: "Régime",
    regime_named: "le régime",
    regime_missing: "régime non écrit",
    regime_short: ["Badinter", "droit commun", "faute inexcusable", "faute médicale"],
    level,
    regime_name,
    reading,
    chart_title: "Nuage des sommes allouées",
    median: "médiane",
    half: "la moitié des sommes",
    eight_in_ten: "huit sur dix",
    coverage,
    empty: "Aucune somme dans cette sélection.",
    table_title: |axis| format!("Répartition par {}", lowercase_first(axis)),
    table_intro: "Pour chaque groupe : le nombre de sommes, la plus basse, le premier décile, les quartiles, la médiane, le dernier décile et la plus haute. La moitié des sommes du groupe tombe entre les deux quartiles.",
    columns: [
        "sommes",
        "la plus basse",
        "1er décile",
        "1er quartile",
        "médiane",
        "3e quartile",
        "9e décile",
        "la plus haute",
    ],
    few: |n, values| match n {
        1 => format!("une seule somme : {values}"),
        _ => format!("moins de cinq sommes : {values}"),
    },
    whole_selection: "toute la sélection",
    awarded: "alloué",
    per_month: |monthly| format!("écrit {monthly} par mois, ramené au jour sur un mois de trente jours"),
    age_years: |age| format!("{age} ans"),
    tip_rate: "taux DFP",
    tip_cotation: "cotation",
    tip_age: "âge",
    tip_sex: "sexe",
    tip_regime: "régime",
    tip_reading: "lecture",
    open_decision: "Cliquer pour ouvrir la décision",
};

fn head(poste: &str) -> HeadCopy {
    match poste {
        "DFP" => HeadCopy {
            label: "Déficit fonctionnel permanent",
            axis: "Valeur du point de taux",
            unit: "par point de taux",
        },
        "SE" => HeadCopy {
            label: "Souffrances endurées",
            axis: "Montant alloué",
            unit: "",
        },
        "PEP" => HeadCopy {
            label: "Préjudice esthétique permanent",
            axis: "Montant alloué",
            unit: "",
        },
        "PET" => HeadCopy {
            label: "Préjudice esthétique temporaire",
            axis: "Montant alloué",
            unit: "",
        },
        _ => HeadCopy {
            label: "Déficit fonctionnel temporaire",
            axis: "Tarif d'un jour de déficit total",
            unit: "par jour de déficit total",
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
        0 => "moins de 10 ans".to_string(),
        8 => "80 ans et plus".to_string(),
        b => format!("{} à {} ans", b * 10, b * 10 + 9),
    }
}

fn rate_group(band: i32) -> String {
    [
        "1 à 5 %",
        "6 à 10 %",
        "11 à 15 %",
        "16 à 20 %",
        "21 à 30 %",
        "31 à 50 %",
        "plus de 50 %",
    ][band as usize]
        .to_string()
}

fn level(code: &str) -> (&'static str, &'static str) {
    match code {
        "tj" => ("tribunaux judiciaires", "TJ"),
        "ca" => ("cours d'appel", "CA"),
        "ta" => ("tribunaux administratifs", "TA"),
        "caa" => ("cours administratives d'appel", "CAA"),
        "ce" => ("Conseil d'État", "CE"),
        _ => ("Cour de cassation", "Cass."),
    }
}

fn regime_name(code: &str) -> &'static str {
    match code {
        "badinter" => "loi Badinter",
        "droit_commun" => "droit commun",
        "faute_inexcusable" => "faute inexcusable",
        "medicale_faute" => "faute médicale",
        "medicale_solidarite" => "solidarité nationale",
        "nosocomiale" => "infection nosocomiale",
        "fgti" => "infraction (FGTI)",
        "fiva" => "amiante (FIVA)",
        "civen" => "essais nucléaires (CIVEN)",
        "gav" => "garantie des accidents de la vie",
        _ => "autre régime",
    }
}

fn reading(version: i16) -> &'static str {
    match version {
        1000 => "lecture arbitrée",
        500 => "deux lectures concordantes",
        _ => "extraction automatique",
    }
}

fn coverage(total: u32, placed: u32, named: &str) -> String {
    let n = |v: u32| group_thousands(&NUMBERS, i64::from(v));
    match (total, total - placed) {
        (0, _) => "Aucune somme dans cette sélection.".to_string(),
        (t, 0) => format!("{} sommes dans la sélection, toutes placées sur l'axe.", n(t)),
        (t, missing) => format!(
            "{} sommes dans la sélection. L'axe en place {} ({} %) ; {} n'écrivent pas {named} et se tiennent dans la colonne « non écrit ».",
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
