//! An avis, conseil or sanction of the CADA, from a row of its data.gouv file or its cada.fr page.

use std::sync::LazyLock;

use lj_core::dates::parse_date_fr;
use lj_core::decision::Decision;
use regex::Regex;
use serde_json::{json, Map, Value};

use crate::extract_sections_xml;

pub const CADA_SITE: &str = "https://www.cada.fr";
const AUTHORITY: &str = "Commission d'accès aux documents administratifs";
const NUMBER_FIELD: &str = "Numéro de dossier";
const TEXT_FIELD: &str = "Avis";

pub(crate) fn source_uid_is_cada(source_uid: &str) -> bool {
    source_uid.starts_with("cada/")
}

/// The dossier number as the CADA writes it today, the year then five digits. Its file writes the
/// sequence on four digits up to 2023, `20184184`, a form its site redirects to `201804184`.
pub fn cada_number(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match raw.len() {
        9 => Some(raw.to_string()),
        8 => Some(format!("{}0{}", &raw[..4], &raw[4..])),
        _ => None,
    }
}

pub fn cada_record_number(record: &Value) -> Option<String> {
    record[NUMBER_FIELD].as_str().and_then(cada_number)
}

pub fn cada_text(record: &Value) -> Option<&str> {
    record[TEXT_FIELD].as_str()
}

/// Every field of the record but its text.
pub fn cada_source_fields(record: &Value) -> Value {
    let mut fields: Map<String, Value> = record.as_object().cloned().unwrap_or_default();
    fields.remove(TEXT_FIELD);
    Value::Object(fields)
}

/// A listing page of cada.fr: the numbers of its entries in their order, and the count it states.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CadaListing {
    pub numbers: Vec<String>,
    pub total: Option<usize>,
}

pub fn cada_listing(html: &str) -> CadaListing {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"<h2 class="title">\s*<a href="/(\d{8,9})""#).expect("regex")
    });
    static TOTAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(\d+) résultat\(s\)").expect("regex"));
    CadaListing {
        numbers: ENTRY
            .captures_iter(html)
            .filter_map(|c| cada_number(&c[1]))
            .collect(),
        total: TOTAL.captures(html).and_then(|c| c[1].parse().ok()),
    }
}

/// A page of cada.fr as a record of the file: its number, type, séance, administration, keywords
/// and text, and its address. `None` when the page holds no avis.
pub fn cada_page_record(html: &str) -> Option<Value> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"<h1 class="title">\s*<div>(\w+) (\d{8,9}) - Séance du\s*(\d{2}/\d{2}/\d{4})?\s*</div>"#,
        )
        .expect("regex")
    });
    static ADMINISTRATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)<div class="field-administration">\s*<div class="field-item">(.*?)</div>"#,
        )
        .expect("regex")
    });
    static KEYWORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<div class="field-mots-cles[^"]*">(.*?)</ul>"#).expect("regex")
    });
    static KEYWORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?s)<li><a [^>]*>(.*?)</a></li>").expect("regex"));
    static BODY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?s)<div>\s*<div>(<p>.*?)</div>\s*</div>\s*<div id="link-return">"#)
            .expect("regex")
    });
    let title = TITLE.captures(html)?;
    let number = cada_number(&title[2])?;
    let text = paragraphs(&BODY.captures(html)?[1]);
    let mut record = Map::new();
    record.insert(NUMBER_FIELD.into(), json!(number));
    record.insert("Type".into(), json!(&title[1]));
    if let Some(seance) = title.get(3) {
        record.insert("Séance".into(), json!(seance.as_str()));
    }
    if let Some(administration) = ADMINISTRATION.captures(html) {
        record.insert("Administration".into(), json!(inline(&administration[1])));
    }
    if let Some(block) = KEYWORDS.captures(html) {
        let keywords: Vec<String> = KEYWORD
            .captures_iter(&block[1])
            .map(|c| inline(&c[1]))
            .collect();
        record.insert("Mots clés".into(), json!(keywords.join(", ")));
    }
    record.insert("url_site".into(), json!(format!("{CADA_SITE}/{number}")));
    record.insert(TEXT_FIELD.into(), json!(text));
    Some(Value::Object(record))
}

/// The text of `<p>` blocks, a line per `<br>`, a blank line between blocks.
fn paragraphs(html: &str) -> String {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").expect("regex"));
    static BLOCK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</p>").expect("regex"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("regex"));
    let html = BREAK.replace_all(html, "\n");
    let html = BLOCK.replace_all(&html, "\n\n");
    let text = TAG.replace_all(&html, "");
    let lines: Vec<String> = html_escape::decode_html_entities(&text)
        .replace(['\u{a0}', '\u{feff}'], " ")
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    let mut out = String::new();
    for block in lines.split(|l| l.is_empty()).filter(|b| !b.is_empty()) {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&block.join("\n"));
    }
    out
}

fn inline(html: &str) -> String {
    paragraphs(html)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn from_source_fields_cada(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let published = source_fields[NUMBER_FIELD].as_str().map(str::trim);
    let number = published.and_then(cada_number);
    let numbers = number.as_deref().map(|n| {
        let mut numbers = vec![n.to_string()];
        numbers.extend(published.filter(|p| *p != n).map(str::to_string));
        numbers
    });
    Decision {
        source_uid: source_uid.to_string(),
        member_name: number.clone().unwrap_or_default(),
        ecli: None,
        jurisdiction_source_code: None,
        chamber: None,
        nac: None,
        jurisdiction_name: Some(AUTHORITY.to_string()),
        jurisdiction_type: Some("CADA".to_string()),
        jurisdiction_location: None,
        numero_dossiers: numbers,
        numero_dossier: number,
        numero_role: None,
        date_lecture: source_fields["Séance"]
            .as_str()
            .and_then(parse_date_fr)
            .map(|d| d.to_string()),
        date_audience: None,
        date_mise_jour: None,
        formation: None,
        type_decision: None,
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
    fn a_file_number_reads_in_the_form_the_site_gives() {
        assert_eq!(cada_number("20184184").as_deref(), Some("201804184"));
        assert_eq!(cada_number("19840002").as_deref(), Some("198400002"));
        assert_eq!(cada_number("202307220").as_deref(), Some("202307220"));
        assert_eq!(cada_number("2018418"), None);
        assert_eq!(cada_number("2018-4184"), None);
    }

    #[test]
    fn a_row_of_the_file_reads_as_an_avis_of_its_seance() {
        let record = json!({
            "Numéro de dossier": "20184184",
            "Administration": "Mairie de Paris",
            "Type": "Avis",
            "Année": "2018",
            "Séance": "06/12/2018",
            "Partie": "II",
            "Avis": "Monsieur X a saisi la commission d'accès aux documents administratifs.",
        });
        let fields = cada_source_fields(&record);
        assert!(fields.get(TEXT_FIELD).is_none());
        let d =
            Decision::from_source_fields(cada_text(&record).unwrap(), &fields, "cada/201804184");
        assert_eq!(d.jurisdiction_type.as_deref(), Some("CADA"));
        assert_eq!(d.jurisdiction_name.as_deref(), Some(AUTHORITY));
        assert_eq!(d.numero_dossier.as_deref(), Some("201804184"));
        assert_eq!(
            d.numero_dossiers,
            Some(vec!["201804184".to_string(), "20184184".to_string()])
        );
        assert_eq!(d.date_lecture.as_deref(), Some("2018-12-06"));
    }

    #[test]
    fn a_listing_page_gives_its_numbers_and_its_count() {
        let html = r#"<header>
            1685 résultat(s) pour vos critères de recherche
        </header>
        <div class="avis-conseil views-row">
  <div class="col-sm-12 col-lg-10">
    <h2 class="title"> <a href="/202607044" hreflang="fr">Avis 202607044 - Séance du 29/10/2026</a></h2>
      Madame XX, a saisi la Commission d&#039;accès aux documents administratifs,…
  </div>
</div>
    <div class="avis-conseil views-row">
  <div class="col-sm-12 col-lg-10">
    <h2 class="title"> <a href="/202606290" hreflang="fr">Avis 202606290 - Séance du </a></h2>
  </div>
</div>"#;
        assert_eq!(
            cada_listing(html),
            CadaListing {
                numbers: vec!["202607044".to_string(), "202606290".to_string()],
                total: Some(1685),
            }
        );
    }

    /// Conseil 202608308 as cada.fr serves it, its text cut short.
    #[test]
    fn a_site_page_reads_as_a_record_of_the_file() {
        let html = r#"<article>
                    <div class="field-mots-cles col-12 col-sm-3">
            <h2>Mots clés</h2>
            <ul>
                                    <li><a href=https://www.cada.fr/resultats-rechercher-un-avis?field_type_target_id=All&amp;field_theme_sous_theme_tid=All&amp;field_mots_cles_target_id=35702>Permis de construire</a></li>
                            </ul>
        </div>
        <div class="col-12 col-sm-9">
            <h1 class="title">
            <div>Conseil 202608308 - Séance du 08/10/2026</div>
      </h1>
        <div class="field-administration">
            <div class="field-item">Mairie de Fos-sur-Mer</div>
        </div>
        <div>

            <div><p>La Commission d'accès aux documents administratifs a examiné au cours de sa séance du 8 octobre 2026 votre demande de conseil.<br><br>La commission vous rappelle, tout d’abord, qu’elle considère que les recours gracieux sont des documents administratifs. <br>1) les arrêtés ;<br></p></div>

        </div>
        <div id="link-return"></div>
    </div>
</article>"#;
        let record = cada_page_record(html).unwrap();
        assert_eq!(
            record,
            json!({
                "Numéro de dossier": "202608308",
                "Type": "Conseil",
                "Séance": "08/10/2026",
                "Administration": "Mairie de Fos-sur-Mer",
                "Mots clés": "Permis de construire",
                "url_site": "https://www.cada.fr/202608308",
                "Avis": "La Commission d'accès aux documents administratifs a examiné au cours de sa séance du 8 octobre 2026 votre demande de conseil.\n\nLa commission vous rappelle, tout d’abord, qu’elle considère que les recours gracieux sont des documents administratifs.\n1) les arrêtés ;",
            })
        );
        let d = Decision::from_source_fields(
            cada_text(&record).unwrap(),
            &cada_source_fields(&record),
            "cada/202608308",
        );
        assert_eq!(d.date_lecture.as_deref(), Some("2026-10-08"));
        assert_eq!(d.numero_dossiers, Some(vec!["202608308".to_string()]));
    }

    /// Avis 202606290 is served with no séance.
    #[test]
    fn a_page_without_a_seance_reads_undated() {
        let html = r#"<h1 class="title">
            <div>Avis 202606290 - Séance du </div>
      </h1>
        <div class="field-administration">
            <div class="field-item">Métropole Aix-Marseille-Provence</div>
        </div>
        <div>
            <div><p>Monsieur X a saisi la commission.</p></div>
        </div>
        <div id="link-return"></div>"#;
        let record = cada_page_record(html).unwrap();
        assert!(record.get("Séance").is_none());
        assert!(record.get("Mots clés").is_none());
        assert_eq!(
            cada_text(&record),
            Some("Monsieur X a saisi la commission.")
        );
    }
}
