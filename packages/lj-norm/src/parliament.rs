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
}

/// A title that reads alone: the kind, the number, the chamber and the period around the object.
pub fn full_title(d: &Named) -> String {
    let label = kind_label(d.kind).unwrap_or(d.kind);
    let object = d.title.map(str::trim).filter(|t| !t.is_empty());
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
            object,
        ),
    };
    let mut out = format!("{head} ({})", around.join(", "));
    if let Some(tail) = tail {
        out.push_str(" : ");
        out.push_str(tail);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named<'a>(chamber: &'a str, kind: &'a str, number: &'a str, title: &'a str) -> Named<'a> {
        Named {
            chamber,
            kind,
            number: Some(number),
            session: (chamber == "senat").then_some("2025-2026"),
            legislature: (chamber == "an").then_some(17),
            title: Some(title),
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
    }
}
