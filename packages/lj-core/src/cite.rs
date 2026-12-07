//! The abbreviated citation of a decision, as the Cour de cassation's style manual writes it:
//! « 1re Civ., 3 oct. 2018, n° 17-23.627, publié », « CE, sect., 26 févr. 2003, n° 231558 ».

use std::sync::LazyLock;

use regex::Regex;

use crate::chamber::{ordinal, ChamberId, Container, Joined, Seat, Solemn};

/// The two forms a reader may prefer to the manual's.
#[derive(Debug, Clone, Copy)]
pub struct CitationStyle {
    /// « Cass. com. » rather than « Com. ».
    pub cass_prefix: bool,
    /// « inédit », « inédit au Recueil Lebon », rather than no mention.
    pub says_unpublished: bool,
}

pub const STYLE: CitationStyle = CitationStyle {
    cass_prefix: true,
    says_unpublished: true,
};

/// What a citation is composed from, as the decision stores it.
#[derive(Debug, Clone, Copy, Default)]
pub struct CitedDecision<'a> {
    pub jurisdiction_type: &'a str,
    pub jurisdiction_code: Option<&'a str>,
    /// The court's name, `Cour d'appel de Paris`.
    pub jurisdiction: &'a str,
    pub seat: Option<&'a Seat>,
    pub formation_paths: &'a [String],
    pub office_uid: Option<&'a str>,
    pub procedure_uid: Option<&'a str>,
    /// The source's own kind of decision: Judilibre's `avis`, the Conseil constitutionnel's `QPC`.
    pub nature: Option<&'a str>,
    pub date_lecture: Option<&'a str>,
    pub case_name: Option<&'a str>,
    pub docket_numbers: &'a [String],
    pub publication_codes: &'a [String],
    /// The Bulletin reference the DILA gives a Cour de cassation arrêt: `Bulletin 1995 I N° 199 p. 142`.
    pub bulletin: Option<&'a str>,
}

pub fn decision_citation(decision: &CitedDecision) -> String {
    cite(decision, STYLE)
}

fn cite(d: &CitedDecision, style: CitationStyle) -> String {
    let mut parts = vec![head(d, style)];
    parts.extend(
        d.date_lecture
            .map(str::trim)
            .filter(|date| !date.is_empty())
            .map(lj_vocab::citation_date),
    );
    parts.extend(case_name(d));
    parts.extend(number(d));
    parts.extend(publication(d, style));
    parts.join(", ")
}

fn head(d: &CitedDecision, style: CitationStyle) -> String {
    let court = abbreviate_jurisdiction_name(d.jurisdiction);
    match d.jurisdiction_type {
        "CC" => match (cass_formation(d), style.cass_prefix) {
            (Some(formation), true) => format!("{court} {}", formation.to_lowercase()),
            (Some(formation), false) => formation,
            (None, _) => court,
        },
        "CE" => match ce_formation(d) {
            Some(formation) => format!("{court}, {formation}"),
            None => court,
        },
        "CJUE" => {
            let before_lisbon = d.date_lecture.is_some_and(|date| date < "2009-12-01");
            match (d.seat.and_then(|s| s.container), before_lisbon) {
                (Some(Container::Tribunal), true) => "TPICE".to_string(),
                (Some(Container::Tribunal), false) => "TUE".to_string(),
                (None, true) => "CJCE".to_string(),
                _ => court,
            }
        }
        _ => court,
    }
}

fn cass_formation(d: &CitedDecision) -> Option<String> {
    if d.office_uid == Some("office:PREMIER_PRESIDENT") {
        return Some("Ord.".to_string());
    }
    let seat = d.seat?;
    match seat.solemn {
        Some(Solemn::AssembleePleniere) => return Some("Ass. plén.".to_string()),
        Some(Solemn::ChambreMixte) => return Some("Ch. mixte".to_string()),
        Some(_) => return None,
        None => {}
    }
    Some(match (*seat.specialty.first()?, seat.chamber) {
        ("matiere:CIVILE", Some(ChamberId::Number(n))) => format!("{} Civ.", ordinal(n)),
        ("matiere:COMMERCIALE" | "matiere:COMMERCIALE_FINANCIERE_ECONOMIQUE", _) => {
            "Com.".to_string()
        }
        ("matiere:SOCIALE", _) => "Soc.".to_string(),
        ("matiere:CRIMINELLE", _) => "Crim.".to_string(),
        _ => return None,
    })
}

fn ce_formation(d: &CitedDecision) -> Option<String> {
    let sits = |leaf: &str| {
        d.formation_paths
            .iter()
            .any(|path| path.rsplit('.').next() == Some(leaf))
    };
    if sits("JUGE_REFERES") {
        return Some("réf.".to_string());
    }
    if sits("JUGE_UNIQUE") {
        return None;
    }
    let seat = d.seat?;
    match (seat.solemn, &seat.joined, seat.chamber) {
        (Some(Solemn::Assemblee), _, _) => Some("ass.".to_string()),
        (Some(Solemn::SectionContentieux), _, _) => Some("sect.".to_string()),
        (Some(Solemn::Avis), _, _) => Some("avis".to_string()),
        (Some(_), _, _) => None,
        (None, Some(Joined::Chambers(chambers)), _) => {
            let mut chambers = chambers.clone();
            chambers.sort_unstable();
            chambers.dedup();
            let ordinals: Vec<String> = chambers.into_iter().map(ordinal).collect();
            Some(format!("{} ch. réunies", ordinals.join("-")))
        }
        (None, None, Some(ChamberId::Number(n))) => Some(format!("{} ch.", ordinal(n))),
        _ => None,
    }
}

fn case_name(d: &CitedDecision) -> Option<String> {
    let name = d.case_name.map(str::trim).filter(|n| !n.is_empty())?;
    match d.jurisdiction_type {
        "CJUE" => Some(name.replace(" contre ", "/")),
        "CEDH" | "ONU" | "CIJ" => Some(name.to_string()),
        _ => None,
    }
}

fn number(d: &CitedDecision) -> Option<String> {
    if d.jurisdiction_type == "CIJ" {
        return d.nature.map(str::to_string);
    }
    let docket = crate::titles::docket_display(d.docket_numbers)?;
    let is_avis = d.nature.is_some_and(|n| n.eq_ignore_ascii_case("avis"));
    let french =
        crate::chamber::jurisdiction_order(d.jurisdiction_type, d.jurisdiction_code) == "FR";
    Some(match d.jurisdiction_type {
        "CC" if d.procedure_uid == Some("procedure:QPC") => format!("QPC n° {docket}"),
        "CC" if is_avis => format!("demande d'avis n° {docket}"),
        "CONSTIT" => match d.nature {
            Some(nature) => format!("n° {docket} {nature}"),
            None => format!("n° {docket}"),
        },
        "CEDH" => format!("n° {docket}"),
        "CEDS" => format!("réclamation n° {docket}"),
        "ONU" if d.jurisdiction_code == Some("onu_wgad") => format!("avis n° {docket}"),
        "ONU" => format!("communication n° {docket}"),
        _ if french => format!("n° {docket}"),
        _ => docket,
    })
}

static BULLETIN_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[Nn]°\s*(\d+)").expect("static regex"));

fn publication(d: &CitedDecision, style: CitationStyle) -> Option<String> {
    let has = |codes: &[&str]| {
        d.publication_codes
            .iter()
            .any(|c| codes.contains(&c.as_str()))
    };
    match d.jurisdiction_type {
        "CC" if has(&["b", "r"]) => {
            let bulletin = d.bulletin.and_then(|text| {
                let n = BULLETIN_NUMBER.captures(text)?.get(1)?.as_str();
                Some(match text.to_lowercase().contains("crim") {
                    true => format!("Bull. crim. n° {n}"),
                    false => format!("Bull. n° {n}"),
                })
            });
            Some(bulletin.unwrap_or_else(|| {
                match d.office_uid == Some("office:PREMIER_PRESIDENT") {
                    true => "publiée".to_string(),
                    false => "publié".to_string(),
                }
            }))
        }
        "CC" if style.says_unpublished && has(&["n"]) => Some("inédit".to_string()),
        "CE" | "CAA" | "TA" | "TC" | "CNDA" if has(&["A"]) => {
            Some("publié au Recueil Lebon".to_string())
        }
        "CE" | "CAA" | "TA" | "TC" | "CNDA" if has(&["B"]) => {
            Some("mentionné aux tables du Recueil Lebon".to_string())
        }
        "CE" if style.says_unpublished && has(&["C", "C+", "D", "R", "Z"]) => {
            Some("inédit au Recueil Lebon".to_string())
        }
        _ => None,
    }
}

/// Lowercase name heads, longest first where nested, and their abbreviation; `true` for a
/// court named after its city, written bare: « CA Paris », « TJ Le Mans ».
const JURISDICTION_ABBREVIATIONS: [(&str, &str, bool); 50] = [
    ("cour administrative d'appel", "CAA", true),
    ("cour nationale du droit d'asile", "CNDA", false),
    ("cour européenne des droits de l'homme", "CEDH", false),
    ("comité européen des droits sociaux", "CEDS", false),
    ("cour internationale de justice", "CIJ", false),
    ("cour de justice de l'union européenne", "CJUE", false),
    ("cour de cassation", "Cass.", false),
    ("cour d'appel financière", "CAF", false),
    ("cour d'appel", "CA", true),
    ("cour des comptes", "C. comptes", false),
    ("cour de discipline budgétaire et financière", "CDBF", false),
    ("chambre régionale des comptes", "CRC", false),
    ("chambre territoriale des comptes", "CTC", false),
    ("cour d'assises", "C. assises", false),
    ("cour criminelle départementale", "CCD", false),
    ("tribunal administratif", "TA", true),
    ("tribunal des activités économiques", "TAE", true),
    ("tribunal de commerce", "T. com.", true),
    ("tribunal judiciaire", "TJ", true),
    ("tribunal de grande instance", "TGI", true),
    ("tribunal d'instance", "TI", true),
    ("tribunal des affaires de sécurité sociale", "TASS", true),
    ("conseil de prud'hommes", "CPH", true),
    ("conseil d'état", "CE", false),
    ("conseil d'etat", "CE", false),
    ("conseil constitutionnel", "Cons. const.", false),
    (
        "commission nationale de l'informatique et des libertés",
        "CNIL",
        false,
    ),
    ("défenseur des droits", "DDD", false),
    (
        "haute autorité de lutte contre les discriminations et pour l'égalité",
        "HALDE",
        false,
    ),
    (
        "commission nationale de déontologie de la sécurité",
        "CNDS",
        false,
    ),
    ("autorité de la concurrence", "Aut. conc.", false),
    ("conseil de la concurrence", "Cons. conc.", false),
    ("autorité des marchés financiers", "AMF", false),
    (
        "commission d'accès aux documents administratifs",
        "CADA",
        false,
    ),
    (
        "autorité de régulation de la communication audiovisuelle et numérique",
        "Arcom",
        false,
    ),
    ("conseil supérieur de l'audiovisuel", "CSA", false),
    ("commission de régulation de l'énergie", "CRE", false),
    (
        "autorité de régulation des communications électroniques",
        "ARCEP",
        false,
    ),
    (
        "autorité de régulation des télécommunications",
        "ART",
        false,
    ),
    ("autorité de régulation des transports", "ART", false),
    (
        "autorité de régulation des activités ferroviaires et routières",
        "ARAFER",
        false,
    ),
    (
        "autorité de régulation des activités ferroviaires",
        "ARAF",
        false,
    ),
    (
        "autorité de contrôle prudentiel et de résolution",
        "ACPR",
        false,
    ),
    ("autorité de contrôle prudentiel", "ACP", false),
    (
        "autorité de contrôle des assurances et des mutuelles",
        "ACAM",
        false,
    ),
    ("autorité nationale des jeux", "ANJ", false),
    ("autorité de régulation des jeux en ligne", "ARJEL", false),
    (
        "conseil national de l'enseignement supérieur et de la recherche",
        "CNESER",
        false,
    ),
    ("conseil supérieur de l'éducation", "CSE", false),
    ("commission européenne", "Comm. UE", false),
];

/// A court's name as a citation writes it: « Tribunal judiciaire de Nanterre » is
/// « TJ Nanterre », « Cour de cassation » is « Cass. ». A name outside the table comes as it is.
pub fn abbreviate_jurisdiction_name(name: &str) -> String {
    let lower = name.to_lowercase();
    for (head, abbreviation, city) in JURISDICTION_ABBREVIATIONS {
        // Lowercasing keeps the byte length on these alphabets, so `head.len()` cuts `name`.
        if !lower.starts_with(head) {
            continue;
        }
        let rest = name[head.len()..].trim_start();
        return match (rest.is_empty(), city) {
            (true, _) => abbreviation.to_string(),
            (false, true) => format!("{abbreviation} {}", bare_city(rest)),
            (false, false) => format!("{abbreviation} {rest}"),
        };
    }
    name.to_string()
}

/// « de Paris » is « Paris », « du Mans » is « Le Mans ».
fn bare_city(place: &str) -> String {
    for (link, article) in [
        ("de la ", ""),
        ("de l'", ""),
        ("de ", ""),
        ("d'", ""),
        ("du ", "Le "),
        ("des ", "Les "),
    ] {
        if let Some(city) = place.strip_prefix(link) {
            return format!("{article}{city}");
        }
    }
    place.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat(json: &str) -> Seat {
        serde_json::from_str(json).unwrap()
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    const MANUAL: CitationStyle = CitationStyle {
        cass_prefix: false,
        says_unpublished: false,
    };

    const ROTH: CitationStyle = CitationStyle {
        cass_prefix: true,
        says_unpublished: true,
    };

    /// A Cour de cassation arrêt in both styles.
    fn cass(seat_json: &str, date: &str, dockets: &[&str], codes: &[&str]) -> [String; 2] {
        let seat = seat(seat_json);
        let dockets = strings(dockets);
        let codes = strings(codes);
        let arret = CitedDecision {
            jurisdiction_type: "CC",
            jurisdiction_code: Some("cc"),
            jurisdiction: "Cour de cassation",
            seat: Some(&seat),
            date_lecture: Some(date),
            docket_numbers: &dockets,
            publication_codes: &codes,
            ..Default::default()
        };
        [cite(&arret, MANUAL), cite(&arret, ROTH)]
    }

    #[test]
    fn each_chamber_of_the_cour_de_cassation() {
        for (seat_json, manual, roth) in [
            (
                r#"{"jurisdiction_type": "CC", "chamber": {"number": 1}, "specialty": ["CIVILE"]}"#,
                "1re Civ.",
                "Cass. 1re civ.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "chamber": {"number": 2}, "specialty": ["CIVILE"]}"#,
                "2e Civ.",
                "Cass. 2e civ.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "chamber": {"number": 3}, "specialty": ["CIVILE"]}"#,
                "3e Civ.",
                "Cass. 3e civ.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "specialty": ["COMMERCIALE"]}"#,
                "Com.",
                "Cass. com.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "specialty": ["COMMERCIALE_FINANCIERE_ECONOMIQUE"]}"#,
                "Com.",
                "Cass. com.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "specialty": ["SOCIALE"]}"#,
                "Soc.",
                "Cass. soc.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "specialty": ["CRIMINELLE"]}"#,
                "Crim.",
                "Cass. crim.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "solemn": "ASSEMBLEE_PLENIERE"}"#,
                "Ass. plén.",
                "Cass. ass. plén.",
            ),
            (
                r#"{"jurisdiction_type": "CC", "solemn": "CHAMBRE_MIXTE"}"#,
                "Ch. mixte",
                "Cass. ch. mixte",
            ),
            (r#"{"jurisdiction_type": "CC"}"#, "Cass.", "Cass."),
        ] {
            assert_eq!(
                cass(seat_json, "2018-10-03", &["17-23.627"], &["b"]),
                [
                    format!("{manual}, 3 oct. 2018, n° 17-23.627, publié"),
                    format!("{roth}, 3 oct. 2018, n° 17-23.627, publié"),
                ]
            );
        }
    }

    #[test]
    fn an_unpublished_arret_says_so_only_in_the_style_that_asks() {
        assert_eq!(
            cass(
                r#"{"jurisdiction_type": "CC", "chamber": {"number": 2}, "specialty": ["CIVILE"]}"#,
                "2005-09-28",
                &["04-14.756"],
                &["n"],
            ),
            [
                "2e Civ., 28 sept. 2005, n° 04-14.756",
                "Cass. 2e civ., 28 sept. 2005, n° 04-14.756, inédit",
            ]
        );
    }

    /// After a joinder, the first pourvoi alone; the 1st of a month is the « 1er ».
    #[test]
    fn joined_pourvois_cite_the_first() {
        assert_eq!(
            cass(
                r#"{"jurisdiction_type": "CC", "specialty": ["CRIMINELLE"]}"#,
                "2025-07-01",
                &["24-83.117", "24-83.120"],
                &["n"],
            )[0],
            "Crim., 1er juill. 2025, n° 24-83.117"
        );
    }

    #[test]
    fn a_qpc_an_avis_and_an_ordonnance_name_their_number_and_publication() {
        let crim = seat(r#"{"jurisdiction_type": "CC", "specialty": ["CRIMINELLE"]}"#);
        let civ3 = seat(
            r#"{"jurisdiction_type": "CC", "chamber": {"number": 3}, "specialty": ["CIVILE"]}"#,
        );
        let (qpc, avis, ordo) = (
            strings(&["12-81.691"]),
            strings(&["24-70.007"]),
            strings(&["13-27.068"]),
        );
        let (unpublished, published) = (strings(&["n"]), strings(&["b"]));
        let base = CitedDecision {
            jurisdiction_type: "CC",
            jurisdiction_code: Some("cc"),
            jurisdiction: "Cour de cassation",
            ..Default::default()
        };
        assert_eq!(
            cite(
                &CitedDecision {
                    seat: Some(&crim),
                    procedure_uid: Some("procedure:QPC"),
                    date_lecture: Some("2012-03-27"),
                    docket_numbers: &qpc,
                    publication_codes: &unpublished,
                    ..base
                },
                MANUAL
            ),
            "Crim., 27 mars 2012, QPC n° 12-81.691"
        );
        assert_eq!(
            cite(
                &CitedDecision {
                    seat: Some(&civ3),
                    nature: Some("avis"),
                    date_lecture: Some("2024-12-12"),
                    docket_numbers: &avis,
                    publication_codes: &published,
                    ..base
                },
                MANUAL
            ),
            "3e Civ., 12 déc. 2024, demande d'avis n° 24-70.007, publié"
        );
        assert_eq!(
            cite(
                &CitedDecision {
                    office_uid: Some("office:PREMIER_PRESIDENT"),
                    date_lecture: Some("2023-11-30"),
                    docket_numbers: &ordo,
                    publication_codes: &published,
                    ..base
                },
                MANUAL
            ),
            "Ord., 30 nov. 2023, n° 13-27.068, publiée"
        );
    }

    /// Before its numbering stopped, a published arrêt is cited by its Bulletin number.
    #[test]
    fn a_bulletin_number_replaces_publie() {
        let civ1 = seat(
            r#"{"jurisdiction_type": "CC", "chamber": {"number": 1}, "specialty": ["CIVILE"]}"#,
        );
        let crim = seat(r#"{"jurisdiction_type": "CC", "specialty": ["CRIMINELLE"]}"#);
        let (dockets, codes) = (strings(&["96-20.135"]), strings(&["b"]));
        let arret = |seat: &Seat, bulletin: Option<&str>| {
            cite(
                &CitedDecision {
                    jurisdiction_type: "CC",
                    jurisdiction_code: Some("cc"),
                    jurisdiction: "Cour de cassation",
                    seat: Some(seat),
                    date_lecture: Some("1999-01-05"),
                    docket_numbers: &dockets,
                    publication_codes: &codes,
                    bulletin,
                    ..Default::default()
                },
                MANUAL,
            )
        };
        assert_eq!(
            arret(&civ1, Some("Bulletin 1999 I N° 4 p. 3")),
            "1re Civ., 5 janv. 1999, n° 96-20.135, Bull. n° 4"
        );
        assert_eq!(
            arret(&crim, Some("Bulletin criminel 1999 N° 26 p. 61")),
            "Crim., 5 janv. 1999, n° 96-20.135, Bull. crim. n° 26"
        );
        assert_eq!(
            arret(&civ1, None),
            "1re Civ., 5 janv. 1999, n° 96-20.135, publié"
        );
    }

    #[test]
    fn the_conseil_d_etat_names_its_formation_and_the_recueil() {
        let dockets = strings(&["231558"]);
        let ce = |json: &str, paths: &[&str], codes: &[&str]| {
            let seat = seat(json);
            let paths = strings(paths);
            let codes = strings(codes);
            let decision = CitedDecision {
                jurisdiction_type: "CE",
                jurisdiction_code: Some("ce"),
                jurisdiction: "Conseil d'État",
                seat: Some(&seat),
                formation_paths: &paths,
                date_lecture: Some("2003-02-26"),
                docket_numbers: &dockets,
                publication_codes: &codes,
                ..Default::default()
            };
            [cite(&decision, MANUAL), cite(&decision, ROTH)]
        };
        let plain = r#"{"jurisdiction_type": "CE"}"#;
        assert_eq!(
            ce(plain, &[], &["A"]),
            ["CE, 26 févr. 2003, n° 231558, publié au Recueil Lebon"; 2]
        );
        assert_eq!(
            ce(
                r#"{"jurisdiction_type": "CE", "solemn": "ASSEMBLEE"}"#,
                &[],
                &["A"]
            )[0],
            "CE, ass., 26 févr. 2003, n° 231558, publié au Recueil Lebon"
        );
        assert_eq!(
            ce(
                r#"{"jurisdiction_type": "CE", "solemn": "SECTION_CONTENTIEUX"}"#,
                &[],
                &["B"]
            )[0],
            "CE, sect., 26 févr. 2003, n° 231558, mentionné aux tables du Recueil Lebon"
        );
        assert_eq!(
            ce(
                r#"{"jurisdiction_type": "CE", "joined": {"chambers": [6, 5]}}"#,
                &[],
                &["C"]
            ),
            [
                "CE, 5e-6e ch. réunies, 26 févr. 2003, n° 231558",
                "CE, 5e-6e ch. réunies, 26 févr. 2003, n° 231558, inédit au Recueil Lebon",
            ]
        );
        assert_eq!(
            ce(
                r#"{"jurisdiction_type": "CE", "chamber": {"number": 1}}"#,
                &[],
                &["D"]
            )[0],
            "CE, 1re ch., 26 févr. 2003, n° 231558"
        );
        assert_eq!(
            ce(
                plain,
                &["FR", "FR.CE", "FR.CE.JUGE_UNIQUE", "FR.CE.JUGE_REFERES"],
                &["C"]
            )[0],
            "CE, réf., 26 févr. 2003, n° 231558"
        );
        assert_eq!(
            ce(r#"{"jurisdiction_type": "CE", "solemn": "AVIS"}"#, &[], &[])[0],
            "CE, avis, 26 févr. 2003, n° 231558"
        );
        // A judge sitting alone is not the formation the ordonnance is filed under.
        assert_eq!(
            ce(
                r#"{"jurisdiction_type": "CE", "solemn": "SECTION_CONTENTIEUX"}"#,
                &["FR", "FR.CE", "FR.CE.JUGE_UNIQUE"],
                &["Z"]
            )[0],
            "CE, 26 févr. 2003, n° 231558"
        );
    }

    /// The courts below name their city, and only a Lebon publication.
    #[test]
    fn lower_courts_cite_their_city_and_no_statement() {
        let lower = |kind: &str, code: &str, name: &str, docket: &str, codes: &[&str]| {
            let dockets = strings(&[docket]);
            let codes = strings(codes);
            cite(
                &CitedDecision {
                    jurisdiction_type: kind,
                    jurisdiction_code: Some(code),
                    jurisdiction: name,
                    date_lecture: Some("2012-06-14"),
                    docket_numbers: &dockets,
                    publication_codes: &codes,
                    ..Default::default()
                },
                ROTH,
            )
        };
        assert_eq!(
            lower(
                "TA",
                "ta_montreuil",
                "Tribunal administratif de Montreuil",
                "1009924",
                &["C"]
            ),
            "TA Montreuil, 14 juin 2012, n° 1009924"
        );
        assert_eq!(
            lower(
                "CAA",
                "caa_marseille",
                "Cour administrative d'appel de Marseille",
                "11MA01675",
                &["B"]
            ),
            "CAA Marseille, 14 juin 2012, n° 11MA01675, mentionné aux tables du Recueil Lebon"
        );
        assert_eq!(
            lower(
                "CA",
                "ca_aix_en_provence",
                "Cour d'appel d'Aix-en-Provence",
                "21/04532",
                &[]
            ),
            "CA Aix-en-Provence, 14 juin 2012, n° 21/04532"
        );
        assert_eq!(
            lower(
                "TJ",
                "tj_le_mans",
                "Tribunal judiciaire du Mans",
                "19/00093",
                &[]
            ),
            "TJ Le Mans, 14 juin 2012, n° 19/00093"
        );
        assert_eq!(
            lower("TC", "tc", "Tribunal des conflits", "02071", &["A"]),
            "Tribunal des conflits, 14 juin 2012, n° 02071, publié au Recueil Lebon"
        );
    }

    #[test]
    fn the_conseil_constitutionnel_suffixes_its_nature() {
        let dockets = strings(&["2010-104"]);
        assert_eq!(
            decision_citation(&CitedDecision {
                jurisdiction_type: "CONSTIT",
                jurisdiction_code: Some("constit"),
                jurisdiction: "Conseil constitutionnel",
                nature: Some("QPC"),
                date_lecture: Some("2011-03-17"),
                docket_numbers: &dockets,
                ..Default::default()
            }),
            "Cons. const., 17 mars 2011, n° 2010-104 QPC"
        );
    }

    /// The European courts carry their case name; the Luxembourg courts took their names on
    /// 1 December 2009.
    #[test]
    fn european_courts_carry_the_case_name() {
        let cedh = strings(&["1513/03", "1514/03"]);
        assert_eq!(
            decision_citation(&CitedDecision {
                jurisdiction_type: "CEDH",
                jurisdiction_code: Some("cedh"),
                jurisdiction: "Cour européenne des droits de l'homme",
                case_name: Some("DRAON c. FRANCE"),
                date_lecture: Some("2005-10-06"),
                docket_numbers: &cedh,
                ..Default::default()
            }),
            "CEDH, 6 oct. 2005, DRAON c. FRANCE, n° 1513/03"
        );
        let court = seat(r#"{"jurisdiction_type": "CJUE"}"#);
        let tribunal = seat(r#"{"jurisdiction_type": "CJUE", "container": "tribunal"}"#);
        let cjue = |seat: &Seat, date: &str, name: Option<&str>, docket: &str| {
            let dockets = strings(&[docket]);
            decision_citation(&CitedDecision {
                jurisdiction_type: "CJUE",
                jurisdiction_code: Some("cjue"),
                jurisdiction: "Cour de justice de l'Union européenne",
                seat: Some(seat),
                case_name: name,
                date_lecture: Some(date),
                docket_numbers: &dockets,
                ..Default::default()
            })
        };
        assert_eq!(
            cjue(
                &court,
                "2009-12-03",
                Some("Hassan et Ayadi contre Conseil et Commission"),
                "C-399/06 P"
            ),
            "CJUE, 3 déc. 2009, Hassan et Ayadi/Conseil et Commission, C-399/06 P"
        );
        assert_eq!(
            cjue(&court, "1998-11-26", Some("Bronner"), "C-7/97"),
            "CJCE, 26 nov. 1998, Bronner, C-7/97"
        );
        assert_eq!(
            cjue(&tribunal, "2009-03-10", None, "T-249/06"),
            "TPICE, 10 mars 2009, T-249/06"
        );
        assert_eq!(
            cjue(&tribunal, "2010-04-28", None, "T-456/05"),
            "TUE, 28 avr. 2010, T-456/05"
        );
    }

    #[test]
    fn a_court_of_another_country_keeps_its_name_and_number() {
        let dockets = strings(&["4A_123/2024"]);
        let code = lj_vocab::courts::foreign_court_code("ch", "COUR_SUPREME", &[]);
        assert_eq!(
            decision_citation(&CitedDecision {
                jurisdiction_type: "COUR_SUPREME",
                jurisdiction_code: Some(&code),
                jurisdiction: "Tribunal fédéral",
                date_lecture: Some("2024-03-12"),
                docket_numbers: &dockets,
                ..Default::default()
            }),
            "Tribunal fédéral, 12 mars 2024, 4A_123/2024"
        );
    }

    #[test]
    fn abbreviate_every_head_of_the_referential() {
        for (name, expected) in [
            ("Tribunal administratif de Caen", "TA Caen"),
            ("Tribunal administratif de la Guadeloupe", "TA Guadeloupe"),
            ("Tribunal administratif de La Réunion", "TA La Réunion"),
            ("Cour administrative d'appel de Bordeaux", "CAA Bordeaux"),
            ("Conseil d'État", "CE"),
            ("Cour d'appel d'Aix-en-Provence", "CA Aix-en-Provence"),
            (
                "Cour d'appel de Saint-Denis de la Réunion",
                "CA Saint-Denis de la Réunion",
            ),
            ("Cour de cassation", "Cass."),
            ("Tribunal judiciaire du Mans", "TJ Le Mans"),
            (
                "Tribunal judiciaire des Sables-d'Olonne",
                "TJ Les Sables-d'Olonne",
            ),
            ("Tribunal de grande instance de Paris", "TGI Paris"),
            ("Tribunal d'instance du Raincy", "TI Le Raincy"),
            (
                "Tribunal des affaires de sécurité sociale de Pau",
                "TASS Pau",
            ),
            ("Conseil de prud'hommes d'Agen", "CPH Agen"),
            ("Cour d'assises de la Charente", "C. assises de la Charente"),
            (
                "Cour criminelle départementale du Vaucluse",
                "CCD du Vaucluse",
            ),
            ("Tribunal de commerce d'Agen", "T. com. Agen"),
            (
                "Tribunal des activités économiques du Havre",
                "TAE Le Havre",
            ),
            ("Tribunal des conflits", "Tribunal des conflits"),
            ("Conseil constitutionnel", "Cons. const."),
            ("Cour nationale du droit d'asile", "CNDA"),
            ("Cour européenne des droits de l'homme", "CEDH"),
            ("Cour de justice de l'Union européenne", "CJUE"),
            (
                "Commission nationale de l'informatique et des libertés",
                "CNIL",
            ),
            ("Défenseur des droits", "DDD"),
            (
                "Haute autorité de lutte contre les discriminations et pour l'égalité",
                "HALDE",
            ),
            ("Commission nationale de déontologie de la sécurité", "CNDS"),
            ("Autorité de la concurrence", "Aut. conc."),
            ("Conseil de la concurrence", "Cons. conc."),
            (
                "Juridiction nationale des activités foraines",
                "Juridiction nationale des activités foraines",
            ),
        ] {
            assert_eq!(abbreviate_jurisdiction_name(name), expected, "{name}");
        }
    }
}
