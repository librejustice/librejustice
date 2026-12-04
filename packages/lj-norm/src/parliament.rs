//! The names of the parliamentary documents that have a page: their kind, chamber and period.

/// The kinds that have a page, by their native code.
pub const KINDS: [(&str, &str); 14] = [
    ("RAPP", "Rapport"),
    ("RINF", "Rapport d'information"),
    ("AVIS", "Avis"),
    ("PRJL", "Projet de loi"),
    ("PION", "Proposition de loi"),
    ("PNRE", "Proposition de résolution"),
    ("TA", "Texte adopté"),
    ("TCOM", "Texte de la commission"),
    ("ETDI", "Étude d'impact"),
    ("AVCE", "Avis du Conseil d'État"),
    ("ACIN", "Accord international"),
    ("LETT", "Lettre rectificative"),
    ("CRSA", "Compte rendu"),
    ("AMEN", "Amendement"),
];

pub fn kind_label(kind: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, label)| *label)
}

pub fn chamber_name(chamber: &str) -> &'static str {
    match chamber {
        "an" => "Assemblée nationale",
        _ => "Sénat",
    }
}

/// A dossier's procedure in words.
pub fn dossier_kind_label(kind: &str) -> &'static str {
    match kind {
        "pjl" => "Projet de loi",
        "ppl" => "Proposition de loi",
        "ppr" => "Proposition de résolution",
        "cvn" => "Projet de loi autorisant un accord international",
        "info" => "Mission d'information",
        "enquete" => "Commission d'enquête",
        _ => "Autre procédure",
    }
}

/// What became of a dossier.
pub fn dossier_state_label(state: &str) -> &'static str {
    match state {
        "promulgated" => "Loi promulguée",
        "adopted" => "Texte adopté",
        "rejected" => "Texte rejeté",
        "lapsed" => "Texte devenu caduc",
        "withdrawn" => "Texte retiré",
        "merged" => "Joint à un autre dossier",
        _ => "En cours",
    }
}

/// The chamber of an act of the Assemblée's procedure, by its code: `SN1`, `CMP-DEBATS-AN-DEC`;
/// none for a joint committee's own acts, the promulgation and the Conseil constitutionnel.
pub fn act_chamber(code: &str) -> Option<&'static str> {
    let mut parts = code.split('-');
    let head = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    if head.starts_with("AN") || rest.contains(&"AN") {
        Some("an")
    } else if head.starts_with("SN") || rest.contains(&"SN") {
        Some("senat")
    } else {
        None
    }
}

/// An act's or a stage's label as the Assemblée prints it, its capitals set right.
pub fn act_label(label: &str) -> String {
    capitalised(
        &label
            .replace("Mixte Paritaire", "mixte paritaire")
            .replace("Etude", "Étude")
            .replace("d'Etat", "d'État"),
    )
}

/// A stage's title: its chamber and its reading, `Sénat, première lecture`, else its own label.
pub fn stage_label(code: &str, label: &str) -> String {
    let label = match label {
        "1ère lecture" => "première lecture",
        "2ème lecture" => "deuxième lecture",
        "3ème lecture" => "troisième lecture",
        "Promulgation de la loi" => "Promulgation",
        other => other,
    };
    match act_chamber(code) {
        Some(chamber) => {
            let mut chars = label.chars();
            let reading: String = chars
                .next()
                .map(|c| c.to_lowercase().chain(chars).collect())
                .unwrap_or_default();
            format!("{}, {reading}", chamber_name(chamber))
        }
        None => act_label(label),
    }
}

/// `a`, `a et b`, `a, b et c`.
fn enumerated(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} et {last}", head.join(", ")),
    }
}

/// A stage's committee and rapporteurs: `Commission des lois, rapporteur M. X`, `Rapporteurs X et Y`.
pub fn stage_people(committee: Option<&str>, rapporteurs: &[String]) -> Option<String> {
    let named = match rapporteurs.len() {
        0 => None,
        1 => Some(format!("rapporteur {}", rapporteurs[0])),
        _ => Some(format!("rapporteurs {}", enumerated(rapporteurs))),
    };
    match (committee, named) {
        (Some(c), Some(n)) => Some(format!("{c}, {n}")),
        (Some(c), None) => Some(c.to_string()),
        (None, Some(n)) => Some(capitalised(&n)),
        (None, None) => None,
    }
}

/// `38 amendements, dont 15 adoptés`.
pub fn amendments_note(count: i64, adopted: i64) -> String {
    let noun = if count > 1 {
        "amendements"
    } else {
        "amendement"
    };
    match (count, adopted) {
        (1, 1) => "1 amendement, adopté".to_string(),
        (_, 0) => format!("{count} {noun}, aucun adopté"),
        (_, 1) => format!("{count} {noun}, dont 1 adopté"),
        _ => format!("{count} {noun}, dont {adopted} adoptés"),
    }
}

/// The Assemblée's legislature, `17e législature`, or the Sénat's session, `2025-2026`.
pub fn period(chamber: &str, session: Option<&str>, legislature: Option<i16>) -> Option<String> {
    match (chamber, legislature, session) {
        ("an", Some(l), _) => Some(format!("{l}e législature")),
        (_, _, Some(s)) => Some(s.to_string()),
        _ => None,
    }
}

pub struct Named<'a> {
    pub chamber: &'a str,
    pub kind: &'a str,
    pub number: Option<&'a str>,
    pub session: Option<&'a str>,
    pub legislature: Option<i16>,
    pub title: Option<&'a str>,
    /// Its dossier's title, the object of a document that has none.
    pub dossier: Option<&'a str>,
}

/// A document's fate as its page shows it: the Assemblée's codes in words, the first letter up.
pub fn fate_label(fate: &str) -> String {
    let words = match fate {
        "ADOPTSEANCE" => "adopté en séance",
        "ADOPTCOM" => "adopté en commission",
        "REJETSEANCE" => "rejeté en séance",
        other => other,
    };
    capitalised(words)
}

/// `text` with its first letter up: a fate, a heading the Sénat writes in lowercase.
pub fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A title that reads alone: the kind, the number, the chamber and the period around the object.
pub fn full_title(d: &Named) -> String {
    let label = kind_label(d.kind).unwrap_or(d.kind);
    let title = d
        .title
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty());
    let object = title.as_deref();
    let mut around = vec![chamber_name(d.chamber).to_string()];
    around.extend(period(d.chamber, d.session, d.legislature));
    let number = d.number.filter(|n| !n.is_empty());
    let (head, tail) = match (d.kind, object) {
        ("AMEN", Some(object)) => (object.to_string(), None),
        ("CRSA", object) => (label.to_string(), object),
        (_, Some(object)) if object.starts_with(char::is_lowercase) => {
            around.splice(0..0, number.map(|n| format!("n° {n}")));
            let lower = label.to_lowercase();
            let head = match object.strip_prefix(lower.as_str()) {
                Some(rest) => format!("{label}{rest}"),
                None => format!("{label} {object}"),
            };
            (head, None)
        }
        (_, object) => (
            match number {
                Some(n) => format!("{label} n° {n}"),
                None => label.to_string(),
            },
            object.or(d.dossier),
        ),
    };
    let mut out = format!("{head} ({})", around.join(", "));
    if let Some(tail) = tail {
        out.push_str(" : ");
        out.push_str(tail);
    }
    out
}

/// `^CHAPITRE`, `^I.`, `^A.`, `^1.`, `^a)`: a report's numbered divisions, outermost first.
static NUMBERING: std::sync::LazyLock<[regex::Regex; 5]> = std::sync::LazyLock::new(|| {
    [
        r"^(?i)(?:(?:premi[eè]re|deuxi[eè]me|troisi[eè]me|quatri[eè]me) partie|titre|partie|livre|chapitre)\b",
        r"^(?:[IVXL]+\s?[.)\-\x{2013}]\s|Article\b)",
        r"^[A-Z]\s?[.)\-\x{2013}]\s",
        r"^\d+\s?[.)°\-\x{2013}]\s",
        r"^[a-z]\s?[.)]\s",
    ]
    .map(|r| regex::Regex::new(r).expect("regex"))
});

/// A heading's depth by its numbering, 1 for a part or a chapter to 5 for a lettered point; one
/// numbered by none of them, a debate's point or a report's introduction, is 1.
pub fn heading_depth(heading: &str) -> u8 {
    let heading = heading.trim_start();
    NUMBERING
        .iter()
        .position(|r| r.is_match(heading))
        .map_or(1, |i| i as u8 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_act_s_chamber_is_read_from_its_code() {
        for (code, chamber) in [
            ("AN1-DEBATS-SEANCE", Some("an")),
            ("ANLUNI", Some("an")),
            ("SNNLEC-COM-FOND-RAPPORT", Some("senat")),
            ("CMP-DEBATS-AN-SEANCE", Some("an")),
            ("CMP-COM-RAPPORT-SN", Some("senat")),
            ("CMP-DEC", None),
            ("PROM-PUB", None),
            ("CC-SAISIE-DROIT", None),
        ] {
            assert_eq!(act_chamber(code), chamber, "{code}");
        }
    }

    #[test]
    fn a_stage_is_titled_by_its_chamber_and_reading_and_names_its_people() {
        assert_eq!(
            stage_label("SN1", "1ère lecture"),
            "Sénat, première lecture"
        );
        assert_eq!(
            stage_label("ANLDEF", "Lecture définitive"),
            "Assemblée nationale, lecture définitive"
        );
        assert_eq!(
            stage_label("CMP", "Commission Mixte Paritaire"),
            "Commission mixte paritaire"
        );
        assert_eq!(
            stage_label("PROM", "Promulgation de la loi"),
            "Promulgation"
        );
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            stage_people(Some("Commission des lois"), &names(&["M. X"])).as_deref(),
            Some("Commission des lois, rapporteur M. X")
        );
        assert_eq!(
            stage_people(None, &names(&["M. X", "Mme Y"])).as_deref(),
            Some("Rapporteurs M. X et Mme Y")
        );
        assert_eq!(stage_people(None, &[]), None);
        assert_eq!(amendments_note(38, 15), "38 amendements, dont 15 adoptés");
        assert_eq!(amendments_note(9, 0), "9 amendements, aucun adopté");
        assert_eq!(amendments_note(1, 1), "1 amendement, adopté");
    }

    #[test]
    fn a_heading_s_depth_follows_its_numbering() {
        for (heading, depth) in [
            ("CHAPITRE IER - LES CRÉDITS CONSACRÉS AUX TRANSPORTS", 1),
            ("PREMIÈRE PARTIE : LES CONDITIONS GÉNÉRALES", 1),
            ("EXAMEN EN COMMISSION", 1),
            ("Retards de publication des décrets d'application", 1),
            ("IV. POLLUTION SONORE AÉRIENNE", 2),
            ("II - LES CRÉDITS", 2),
            ("Article 2 bis (nouveau)", 2),
            (
                "A. RÉSEAU FERROVIAIRE : METTRE UN TERME À LA DÉGRADATION",
                3,
            ),
            ("B - Un financement incertain", 3),
            ("1. Infrastructures de transport : une hausse", 4),
            ("2° Les crédits", 4),
            ("a) Les recettes", 5),
            ("Audition de M. Matthieu Chabanel", 1),
            ("L'ESSENTIEL", 1),
        ] {
            assert_eq!(heading_depth(heading), depth, "{heading}");
        }
    }

    fn named<'a>(chamber: &'a str, kind: &'a str, number: &'a str, title: &'a str) -> Named<'a> {
        Named {
            chamber,
            kind,
            number: Some(number),
            session: (chamber == "senat").then_some("2025-2026"),
            legislature: (chamber == "an").then_some(17),
            title: Some(title),
            dossier: None,
        }
    }

    #[test]
    fn a_document_is_titled_by_its_kind_number_chamber_and_period() {
        assert_eq!(
            full_title(&named(
                "senat",
                "RAPP",
                "762",
                "Accélération de l'action publique"
            )),
            "Rapport n° 762 (Sénat, 2025-2026) : Accélération de l'action publique"
        );
        assert_eq!(
            full_title(&named("an", "PRJL", "3239", "relatif à la défense")),
            "Projet de loi relatif à la défense (n° 3239, Assemblée nationale, 17e législature)"
        );
        assert_eq!(
            full_title(&named("an", "AVIS", "1220", "avis, en nouvelle lecture, sur la proposition de loi")),
            "Avis, en nouvelle lecture, sur la proposition de loi (n° 1220, Assemblée nationale, 17e législature)"
        );
        assert_eq!(
            full_title(&named("an", "CRSA", "56", "Deuxième séance du mercredi 04 novembre 2026")),
            "Compte rendu (Assemblée nationale, 17e législature) : Deuxième séance du mercredi 04 novembre 2026"
        );
        assert_eq!(
            full_title(&named(
                "senat",
                "AMEN",
                "98",
                "Amendement n° 98 rect. au texte n° 170"
            )),
            "Amendement n° 98 rect. au texte n° 170 (Sénat, 2025-2026)"
        );
        assert_eq!(
            full_title(&named("an", "RAPP", "3538", "rapport  de la commission mixte paritaire")),
            "Rapport de la commission mixte paritaire (n° 3538, Assemblée nationale, 17e législature)"
        );
        assert_eq!(
            full_title(&Named {
                dossier: Some("Projet de loi de financement de la sécurité sociale pour 2027"),
                ..named("senat", "RAPP", "194", "")
            }),
            "Rapport n° 194 (Sénat, 2025-2026) : Projet de loi de financement de la sécurité sociale pour 2027"
        );
    }

    #[test]
    fn a_fate_reads_in_words_with_its_first_letter_up() {
        assert_eq!(fate_label("ADOPTCOM"), "Adopté en commission");
        assert_eq!(fate_label("adopté par le Sénat"), "Adopté par le Sénat");
    }
}
