//! A ruling of the financial courts as ccomptes.fr publishes it: a page naming it, a PDF holding it.

use std::sync::LazyLock;

use lj_core::dates::parse_date_fr;
use lj_core::decision::Decision;
use regex::Regex;
use serde_json::{json, Value};

use crate::extract_sections_xml;

pub const CCOMPTES_SITE: &str = "https://www.ccomptes.fr";

pub(crate) fn source_uid_is_ccomptes(source_uid: &str) -> bool {
    source_uid.starts_with("ccomptes/")
}

/// A financial court: its jurisdiction type, its code and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinancialCourt {
    pub jurisdiction_type: &'static str,
    pub code: String,
    pub label: String,
}

/// The regional and territorial chambers the site names, as it writes them after `CRC` or `CTC`.
const CHAMBERS: &[(&str, &str, &str)] = &[
    ("CRC", "AUVERGNE-RHÔNE-ALPES", "Auvergne-Rhône-Alpes"),
    ("CRC", "BOURGOGNE-FRANCHE-COMTÉ", "Bourgogne-Franche-Comté"),
    ("CRC", "BRETAGNE", "Bretagne"),
    ("CRC", "CENTRE-VAL DE LOIRE", "Centre-Val de Loire"),
    ("CRC", "CORSE", "Corse"),
    ("CRC", "GRAND EST", "Grand Est"),
    ("CRC", "HAUTS-DE-FRANCE", "Hauts-de-France"),
    ("CRC", "ÎLE-DE-FRANCE", "Île-de-France"),
    ("CRC", "NORMANDIE", "Normandie"),
    ("CRC", "NOUVELLE-AQUITAINE", "Nouvelle-Aquitaine"),
    ("CRC", "OCCITANIE", "Occitanie"),
    ("CRC", "PAYS DE LA LOIRE", "Pays de la Loire"),
    (
        "CRC",
        "PROVENCE-ALPES-CÔTE D'AZUR",
        "Provence-Alpes-Côte d'Azur",
    ),
    ("CRC", "LA RÉUNION", "La Réunion"),
    ("CRC", "MAYOTTE", "Mayotte"),
    ("CRC", "GUADELOUPE", "Guadeloupe"),
    ("CRC", "GUYANE", "Guyane"),
    ("CRC", "MARTINIQUE", "Martinique"),
    ("CTC", "NOUVELLE-CALÉDONIE", "Nouvelle-Calédonie"),
    ("CTC", "POLYNÉSIE FRANÇAISE", "Polynésie française"),
    ("CTC", "SAINT-BARTHÉLEMY", "Saint-Barthélemy"),
    ("CTC", "SAINT-MARTIN", "Saint-Martin"),
    (
        "CTC",
        "SAINT-PIERRE-ET-MIQUELON",
        "Saint-Pierre-et-Miquelon",
    ),
];

fn chamber(kind: &str, place: &str) -> FinancialCourt {
    let (prefix, name) = match kind {
        "CRC" => ("crc", "Chambre régionale des comptes"),
        _ => ("ctc", "Chambre territoriale des comptes"),
    };
    FinancialCourt {
        jurisdiction_type: "CRTC",
        code: format!("{prefix}_{}", lj_fold::slug(place, '_')),
        label: format!("{name} {place}"),
    }
}

fn single(jurisdiction_type: &'static str, code: &str, label: &str) -> FinancialCourt {
    FinancialCourt {
        jurisdiction_type,
        code: code.to_string(),
        label: label.to_string(),
    }
}

/// The court a publication's issuer names, `COUR DES COMPTES`, `CRC BRETAGNE`, `CDBF`.
pub fn financial_court(issuer: &str) -> Option<FinancialCourt> {
    let issuer = issuer.trim().replace('\u{2019}', "'");
    match issuer.as_str() {
        "COUR DES COMPTES" => return Some(single("CCOMPTES", "ccomptes", "Cour des comptes")),
        "COUR D'APPEL FINANCIÈRE" => return Some(single("CAF", "caf", "Cour d'appel financière")),
        "CDBF" | "COUR DE DISCIPLINE BUDGÉTAIRE ET FINANCIÈRE" => {
            return Some(single(
                "CDBF",
                "cdbf",
                "Cour de discipline budgétaire et financière",
            ))
        }
        _ => {}
    }
    let (kind, place) = issuer.split_once(' ')?;
    CHAMBERS
        .iter()
        .find(|(k, upper, _)| *k == kind && *upper == place.trim())
        .map(|(k, _, place)| chamber(k, place))
}

/// The court a decision's jurisdiction type and name give, for the facets.
pub fn financial_court_of(jurisdiction_type: &str, name: &str) -> Option<FinancialCourt> {
    match jurisdiction_type {
        "CCOMPTES" => financial_court("COUR DES COMPTES"),
        "CAF" => financial_court("COUR D'APPEL FINANCIÈRE"),
        "CDBF" => financial_court("CDBF"),
        "CRTC" => CHAMBERS
            .iter()
            .map(|(k, _, place)| chamber(k, place))
            .find(|c| c.label == name),
        _ => None,
    }
}

/// The publications of the site's sitemap, each with the time it was last modified.
pub fn ccomptes_sitemap(xml: &str) -> Vec<(String, String)> {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)<url>\s*<loc>([^<]+)</loc>.*?<lastmod>([^<]+)</lastmod>").expect("regex")
    });
    URL.captures_iter(xml)
        .map(|c| (c[1].trim().to_string(), c[2].trim().to_string()))
        .collect()
}

/// A document a publication links: its block's heading, its label, its address, its lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcomptesDocument {
    pub heading: String,
    pub label: String,
    pub href: String,
    pub items: Vec<String>,
}

/// A publication's page: the site's node, title, issuer, main kind, date and documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcomptesPage {
    pub node: String,
    pub title: String,
    pub issuer: String,
    pub kind: String,
    pub date: Option<String>,
    pub documents: Vec<CcomptesDocument>,
}

pub fn ccomptes_page(html: &str) -> Option<CcomptesPage> {
    static LAYER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"window\.dataLayer\.push\((\{.*?\})\);").expect("regex"));
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<time class="date section" datetime="(\d{4}-\d{2}-\d{2})"#).expect("regex")
    });
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)<h2 class="title">(.*?)</h2>(.*?)<a href="([^"]+)"[^>]*data-document="([^"]*)""#,
        )
        .expect("regex")
    });
    static ITEM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)<div class="list-item">(.*?)</div>"#).expect("regex"));
    let layer: Value = serde_json::from_str(&LAYER.captures(html)?[1]).ok()?;
    let field = |k: &str| layer[k].as_str().map(|s| s.trim().to_string());
    let start = html.find("block-after-publication-links")?;
    let end = html[start..]
        .find("layout-publ-container")
        .map_or(html.len(), |i| start + i);
    let documents = BLOCK
        .captures_iter(&html[start..end])
        .map(|c| CcomptesDocument {
            heading: inline(&c[1]),
            label: inline(&c[4]),
            href: c[3].to_string(),
            items: ITEM
                .captures_iter(&c[2])
                .map(|i| inline(&i[1]))
                .filter(|i| !i.is_empty())
                .collect(),
        })
        .collect();
    Some(CcomptesPage {
        node: field("idPublication")?,
        title: field("titrePublication")?,
        issuer: field("emetteurPublication").unwrap_or_default(),
        kind: field("documentPublication").unwrap_or_default(),
        date: DATE.captures(html).map(|c| c[1].to_string()),
        documents,
    })
}

/// The ruling a document's heading names: `Jugement`, `Arrêt`, `Arrêt d'appel`, `Ordonnance`.
pub fn ruling_kind(heading: &str) -> Option<&'static str> {
    let h = heading.trim().replace('\u{2019}', "'").to_lowercase();
    if h.contains("communiqué") {
        None
    } else if h.starts_with("arrêt d'appel") {
        Some("Arrêt d'appel")
    } else if h.starts_with("arrêt") {
        Some("Arrêt")
    } else if h.starts_with("jugement") {
        Some("Jugement")
    } else if h.starts_with("ordonnance") {
        Some("Ordonnance")
    } else {
        None
    }
}

impl CcomptesPage {
    /// The ruling the page publishes: its first document whose heading names one.
    pub fn ruling(&self) -> Option<&CcomptesDocument> {
        self.documents
            .iter()
            .find(|d| ruling_kind(&d.heading).is_some())
    }
}

/// The PDF a document page of the site links, `/fr/documents/9304`.
pub fn ccomptes_document_pdf(html: &str) -> Option<String> {
    static PDF: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<a href="([^"]+\.pdf)"[^>]*class="btn""#).expect("regex"));
    PDF.captures(html).map(|c| c[1].to_string())
}

/// A docket as the court writes it: the Cour des comptes' `S 2016-2901` and `S2026-0624` as
/// `S-2016-2901`, any other without its spaces.
fn docket_form(raw: &str) -> String {
    static ROLL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(S)\s*-?\s*(\d{4})\s*-\s*(\d+)$").expect("regex"));
    let raw = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    match ROLL.captures(&raw) {
        Some(c) => format!("{}-{}-{}", &c[1], &c[2], &c[3]),
        None => raw.replace(' ', ""),
    }
}

/// The ruling's number from its label or heading, else its text's head, else its file's name.
pub fn ccomptes_docket(document: &CcomptesDocument, text: &str) -> Option<String> {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(?:arr[êe]t|jugement|ordonnance)(?:\s+d'appel)?\s+(?:n\s*[°o]\s*)?([A-Z]?\s?-?\s?\d[\d\s/-]*\d)\s*$")
            .expect("regex")
    });
    static HEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(?:arr[êe]t|jugement|ordonnance)\s+n\s*[°o]\s*([A-Z]?\s?-?\s?\d[\d/-]*\d)|(?-i:\bN°)\s*(\d+-\d+)\b")
            .expect("regex")
    });
    static FILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"/\d{8}-(S\d{4}-\d{3,5})-").expect("regex"));
    for line in [&document.label, &document.heading] {
        if let Some(c) = LABEL.captures(line.trim()) {
            return Some(docket_form(&c[1]));
        }
    }
    let head: String = text.chars().take(3_000).collect();
    if let Some(c) = HEAD.captures(&head) {
        return c.get(1).or(c.get(2)).map(|m| docket_form(m.as_str()));
    }
    FILE.captures(&document.href).map(|c| docket_form(&c[1]))
}

/// `Date de séance : 30.08.2007` read off a document's lines, as ISO.
fn listed_date(items: &[String], name: &str) -> Option<String> {
    items.iter().find_map(|i| {
        let rest = i.strip_prefix(name)?.trim_start().strip_prefix(':')?;
        parse_date_fr(&rest.trim().replace('.', "/")).map(|d| d.to_string())
    })
}

/// The fields a ruling keeps beside its text: its page's, its document's and its PDF's address.
pub fn ccomptes_source_fields(
    page: &CcomptesPage,
    document: &CcomptesDocument,
    url: &str,
    pdf: &str,
    docket: Option<&str>,
) -> Value {
    let keywords: Vec<&String> = document
        .items
        .iter()
        .filter(|i| !i.starts_with("Date de "))
        .collect();
    json!({
        "node": page.node,
        "url_site": url,
        "title": page.title,
        "issuer": page.issuer,
        "kind": ruling_kind(&document.heading),
        "heading": document.heading,
        "label": document.label,
        "document": ccomptes_url(&document.href),
        "pdf": ccomptes_url(pdf),
        "seance": listed_date(&document.items, "Date de séance"),
        "lecture": listed_date(&document.items, "Date de lecture"),
        "date": page.date,
        "keywords": keywords,
        "docket": docket,
    })
}

/// A site's link as an address, `/fr/documents/9304` as `https://www.ccomptes.fr/fr/documents/9304`.
pub fn ccomptes_url(href: &str) -> String {
    if href.starts_with("http") {
        href.to_string()
    } else {
        format!("{CCOMPTES_SITE}{href}")
    }
}

fn inline(html: &str) -> String {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("regex"));
    html_escape::decode_html_entities(&TAG.replace_all(html, " "))
        .replace('\u{a0}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn from_source_fields_ccomptes(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let court = source_fields["issuer"].as_str().and_then(financial_court);
    let docket = source_fields["docket"].as_str().map(str::to_string);
    let seance = source_fields["seance"].as_str().map(str::to_string);
    let lecture = source_fields["lecture"]
        .as_str()
        .map(str::to_string)
        .or_else(|| seance.clone())
        .or_else(|| source_fields["date"].as_str().map(str::to_string));
    Decision {
        source_uid: source_uid.to_string(),
        member_name: source_fields["node"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        ecli: None,
        jurisdiction_source_code: None,
        chamber: None,
        nac: None,
        jurisdiction_name: court.as_ref().map(|c| c.label.clone()),
        jurisdiction_type: court.as_ref().map(|c| c.jurisdiction_type.to_string()),
        jurisdiction_location: None,
        numero_dossiers: docket.clone().map(|d| vec![d]),
        numero_dossier: docket,
        numero_role: None,
        date_lecture: lecture,
        date_audience: seance,
        date_mise_jour: None,
        formation: None,
        type_decision: source_fields["kind"].as_str().map(str::to_string),
        type_recours: None,
        solution: None,
        publication_codes: Vec::new(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        texte_integral_raw: full_text.to_string(),
        texte_integral_clean: full_text.to_string(),
        sections: extract_sections_xml(full_text),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FromSourceFields;

    #[test]
    fn issuers_name_their_court() {
        let c = |issuer: &str| financial_court(issuer).map(|c| (c.jurisdiction_type, c.code));
        assert_eq!(c("COUR DES COMPTES"), Some(("CCOMPTES", "ccomptes".into())));
        assert_eq!(c("COUR D'APPEL FINANCIÈRE"), Some(("CAF", "caf".into())));
        assert_eq!(c("CDBF"), Some(("CDBF", "cdbf".into())));
        assert_eq!(
            c("CRC PROVENCE-ALPES-CÔTE D'AZUR"),
            Some(("CRTC", "crc_provence_alpes_cote_d_azur".into()))
        );
        assert_eq!(
            c("CTC POLYNÉSIE FRANÇAISE"),
            Some(("CRTC", "ctc_polynesie_francaise".into()))
        );
        assert_eq!(c("CCOGDA"), None);
        assert_eq!(c("CRC ATLANTIDE"), None);
        let bretagne = financial_court("CRC BRETAGNE").unwrap();
        assert_eq!(bretagne.label, "Chambre régionale des comptes Bretagne");
        assert_eq!(financial_court_of("CRTC", &bretagne.label), Some(bretagne));
    }

    /// The page of a CRC jugement of 2007, cut to what the parser reads.
    const JUGEMENT: &str = r#"<script>window.dataLayer = window.dataLayer || []; window.dataLayer.push({"typeContenu":"Publication","titrePublication":"Commune de Sellières (CIAS) (Jura) (3e jugement)","datePublication":"2020\/02\/10","idPublication":"42057","longueurPublication":5,"emetteurPublication":"CRC BOURGOGNE-FRANCHE-COMTÉ","documentPublication":"Jugement","institution":"CRC","categoriePage":"contenu"});</script>
        <p><time class="date section" datetime="2007-08-30">30.08.2007</time></p>
        <div class="block-after-publication-links">
          <div class="doc-type-icon"><a href="/fr/documents/9304" title="Jugement" aria-hidden="true" tabindex="-1"></a></div>
          <div class="side">
          <h2 class="title">Jugement</h2>
            <div class="list-wrapper"><div class="list-item">
                Date de séance : 30.08.2007
            </div><div class="list-item">
                 Date de lecture : 04.10.2007
            </div><div class="list-item">
                Débet
            </div></div>
            <a href="/fr/documents/9304" class="btn" title="(nouvelle fenêtre)" target="_blank" data-document="Jugement">
              Lire le document
            </a>
        </div>
        <div class="layout-publ-container">"#;

    #[test]
    fn a_jugement_page_reads_into_a_decision() {
        let page = ccomptes_page(JUGEMENT).unwrap();
        assert_eq!(page.node, "42057");
        assert_eq!(page.issuer, "CRC BOURGOGNE-FRANCHE-COMTÉ");
        let doc = page.ruling().unwrap();
        assert_eq!(doc.href, "/fr/documents/9304");
        assert_eq!(
            doc.items,
            [
                "Date de séance : 30.08.2007",
                "Date de lecture : 04.10.2007",
                "Débet"
            ]
        );
        let text = "J2007-0192\nChambre régionale des comptes\nDE FRANCHE-COMTE\nJugement n° 2007-0192\ndu 30 août 2007";
        let docket = ccomptes_docket(doc, text);
        assert_eq!(docket.as_deref(), Some("2007-0192"));
        let fields = ccomptes_source_fields(
            &page,
            doc,
            "https://www.ccomptes.fr/fr/publications/commune-de-sellieres-cias-jura-3e-jugement",
            "/sites/default/files/EzPublish/FCJ2007-0192.pdf",
            docket.as_deref(),
        );
        assert_eq!(fields["keywords"], json!(["Débet"]));
        let d = Decision::from_source_fields(text, &fields, "ccomptes/42057");
        assert_eq!(d.jurisdiction_type.as_deref(), Some("CRTC"));
        assert_eq!(
            d.jurisdiction_name.as_deref(),
            Some("Chambre régionale des comptes Bourgogne-Franche-Comté")
        );
        assert_eq!(d.date_lecture.as_deref(), Some("2007-10-04"));
        assert_eq!(d.date_audience.as_deref(), Some("2007-08-30"));
        assert_eq!(d.type_decision.as_deref(), Some("Jugement"));
        assert_eq!(d.numero_dossier.as_deref(), Some("2007-0192"));
    }

    #[test]
    fn a_ruling_s_docket_comes_from_its_label_its_text_or_its_file() {
        let doc = |heading: &str, href: &str| CcomptesDocument {
            heading: heading.into(),
            label: heading.into(),
            href: href.into(),
            items: Vec::new(),
        };
        let d = |document: CcomptesDocument, text: &str| ccomptes_docket(&document, text);
        assert_eq!(
            d(doc("Arrêt n° 70580", "/fr/documents/27829"), "").as_deref(),
            Some("70580")
        );
        assert_eq!(
            d(doc("Arrêt S 2016-2901", "/fr/documents/33151"), "").as_deref(),
            Some("S-2016-2901")
        );
        assert_eq!(
            d(
                doc("Jugement", "/fr/documents/2"),
                "DE FRANCHE-COMTE\nJugement n° J2007-0083\n"
            )
            .as_deref(),
            Some("J2007-0083")
        );
        assert_eq!(
            d(
                doc("Arrêt", "/fr/documents/1"),
                "COUR DES COMPTES\nArrêt n° 65535\n"
            )
            .as_deref(),
            Some("65535")
        );
        assert_eq!(
            d(
                doc("Arrêt", "/fr/documents/1"),
                "Cour de discipline budgétaire et financière\nArrêt du\nN° 16-43\n"
            )
            .as_deref(),
            Some("16-43")
        );
        assert_eq!(
            d(
                doc(
                    "Arrêt",
                    "/sites/default/files/2026-05/20260529-S2026-0624-arret-Commune-de-Kourou.pdf"
                ),
                "sans numéro"
            )
            .as_deref(),
            Some("S-2026-0624")
        );
    }

    #[test]
    fn a_communique_is_not_the_ruling() {
        assert_eq!(ruling_kind("Arrêt d'appel"), Some("Arrêt d'appel"));
        assert_eq!(ruling_kind("Arrêt S-2016-0269"), Some("Arrêt"));
        assert_eq!(ruling_kind("Communiqué"), None);
        assert_eq!(
            ruling_kind("Arrêt Commune de Kourou (Guyane), communiqué"),
            None
        );
        assert_eq!(ruling_kind("Rapport d'observations définitives"), None);
    }
}
