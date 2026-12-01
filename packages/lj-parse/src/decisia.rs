//! An item's page on a Canadian court's Decisia site into a [`Decision`] and its `source_fields`,
//! its information table read under the labels of A2AJ's header.

use serde_json::{json, Value};

use lj_core::decision::Decision;
use lj_core::official_url::{decisia_site, DecisiaSite};

use crate::a2aj::{a2aj_court, A2ajCourt, A2ajLanguage};

/// What an item's page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisiaPage {
    /// The item's number on the site, which its French and English pages share.
    pub id: u64,
    /// The style of cause, `Québec (Procureur général) c. SGS Canada inc.`.
    pub title: String,
    /// The rows of the information table, by label, a row's lines joined by a newline.
    pub fields: Vec<(String, String)>,
    /// The ruling, one paragraph a line.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisiaRefused {
    NoDate,
    NoText,
    /// The page serves the other language's text: the ruling has no version in its own yet.
    OtherLanguage,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisiaDecision {
    pub court: &'static A2ajCourt,
    pub decision: Decision,
    pub source_fields: Value,
}

/// The non-blank characters a ruling holds at least.
pub(crate) const DECISION_FLOOR: usize = 200;

/// `fc-cf/531930/fr`.
pub fn decisia_source_uid(site: &DecisiaSite, id: u64, language: A2ajLanguage) -> String {
    format!("{}/{id}/{}", site.source, language.suffix())
}

/// The Decisia site a provenance's uid names, `None` for another source's.
pub fn decisia_site_of_uid(source_uid: &str) -> Option<&'static DecisiaSite> {
    decisia_site(source_uid.split('/').next()?)
}

/// Whether English function words outnumber French ones over the text's first 5,000 words.
pub(crate) fn english(text: &str) -> bool {
    let (fr, en) = function_words(text);
    en > fr
}

/// Whether French function words outnumber English ones over the text's first 5,000 words.
pub(crate) fn french(text: &str) -> bool {
    let (fr, en) = function_words(text);
    fr > en
}

/// The French and the English function words among the text's first 5,000 words.
fn function_words(text: &str) -> (usize, usize) {
    const FRENCH: [&str; 12] = [
        "le", "la", "les", "des", "du", "et", "que", "qui", "est", "dans", "pour", "une",
    ];
    const ENGLISH: [&str; 12] = [
        "the", "of", "and", "to", "that", "is", "for", "by", "this", "with", "was", "which",
    ];
    let (mut fr, mut en) = (0usize, 0usize);
    for word in text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .take(5_000)
    {
        let word = word.to_lowercase();
        fr += usize::from(FRENCH.contains(&word.as_str()));
        en += usize::from(ENGLISH.contains(&word.as_str()));
    }
    (fr, en)
}

fn court(site: &DecisiaSite) -> &'static A2ajCourt {
    a2aj_court(site.dataset)
        .unwrap_or_else(|| panic!("{} is a court of A2AJ's table", site.dataset))
}

fn decision_of(
    site: &DecisiaSite,
    id: u64,
    language: A2ajLanguage,
    date: String,
    dockets: Vec<String>,
    text: String,
) -> Decision {
    let court = court(site);
    Decision {
        source_uid: decisia_source_uid(site, id, language),
        member_name: id.to_string(),
        ecli: None,
        jurisdiction_source_code: Some(court.code.to_string()),
        chamber: None,
        nac: None,
        jurisdiction_name: Some(court.label.to_string()),
        jurisdiction_type: Some(court.jurisdiction_type.to_string()),
        jurisdiction_location: None,
        numero_dossier: dockets.first().cloned(),
        numero_dossiers: (!dockets.is_empty()).then_some(dockets),
        numero_role: None,
        date_lecture: Some(date),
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
        texte_integral_raw: text.clone(),
        texte_integral_clean: text,
        sections: Vec::new(),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

pub(crate) fn strings(source_fields: &Value, key: &str) -> Vec<String> {
    source_fields
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// A row's values: its lines, or its `;`-separated items, each once.
pub(crate) fn items(value: Option<&str>, separators: &[char]) -> Vec<String> {
    let mut items: Vec<String> = Vec::new();
    for item in value
        .into_iter()
        .flat_map(|v| v.split(|c| c == '\n' || separators.contains(&c)))
        .map(str::trim)
        .filter(|i| !i.is_empty())
    {
        if !items.iter().any(|i| i == item) {
            items.push(item.to_string());
        }
    }
    items
}

/// The ruling `page` shows in `language`, on `site`.
pub fn decisia_decision(
    site: &DecisiaSite,
    language: A2ajLanguage,
    page: &DecisiaPage,
) -> Result<DecisiaDecision, DecisiaRefused> {
    let labels = language.labels();
    let field = |set: &[&str]| {
        page.fields
            .iter()
            .find(|(l, _)| set.contains(&l.as_str()))
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    };
    let date = field(labels.date)
        .filter(|d| d.parse::<jiff::civil::Date>().is_ok())
        .ok_or(DecisiaRefused::NoDate)?;
    if page.text.chars().filter(|c| !c.is_whitespace()).count() < DECISION_FLOOR {
        return Err(DecisiaRefused::NoText);
    }
    if language.foreign(&page.text) {
        return Err(DecisiaRefused::OtherLanguage);
    }
    let dockets = items(field(labels.dockets), &[',', ';']);
    let source_fields = json!({
        "item": page.id,
        "title": page.title,
        "date": date,
        "neutral_citation": field(labels.neutral),
        "report_citation": field(labels.report),
        "dockets": dockets,
        "judges": items(field(labels.judges), &[';']),
        "appeal_from": field(labels.appeal_from),
        "subjects": items(field(labels.subjects), &[]),
        "source_url": site.item_url(&page.id.to_string(), language.suffix()),
        "lang": language.iso(),
    });
    Ok(DecisiaDecision {
        court: court(site),
        decision: decision_of(
            site,
            page.id,
            language,
            date.to_string(),
            dockets,
            page.text.clone(),
        ),
        source_fields,
    })
}

/// Branch of [`Decision::from_source_fields`] for a Decisia site's pages, on what the parse stored.
pub(crate) fn from_source_fields_decisia(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let (site, id, language) = match source_uid.split('/').collect::<Vec<_>>()[..] {
        [source, id, lang] => (
            decisia_site(source),
            id.parse::<u64>().ok(),
            match lang {
                "fr" => Some(A2ajLanguage::French),
                "en" => Some(A2ajLanguage::English),
                _ => None,
            },
        ),
        _ => (None, None, None),
    };
    let (Some(site), Some(id), Some(language)) = (site, id, language) else {
        panic!("a Decisia uid is its site, its item and its language ({source_uid})")
    };
    let date = source_fields
        .get("date")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("source_fields of a Decisia page without a date ({source_uid})"));
    decision_of(
        site,
        id,
        language,
        date.to_string(),
        strings(source_fields, "dockets"),
        full_text.to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRENCH: &str = "Le pourvoi est rejeté. La Cour d'appel a conclu que les relations de \
        travail de la succursale relèvent de la compétence fédérale dérivée, et que le tribunal \
        n'avait pas compétence sur la requête en accréditation présentée par le syndicat pour \
        représenter les inspecteurs de grains qui travaillent dans les silos du fleuve.";

    const ENGLISH: &str = "The appeal is dismissed. The Court of Appeal held that the labour \
        relations of the branch fall under derivative federal jurisdiction, and that the tribunal \
        had no jurisdiction over the certification application which was filed by the union to \
        represent the grain inspectors working for the elevators along the river.";

    fn page(fields: &[(&str, &str)], text: &str) -> DecisiaPage {
        DecisiaPage {
            id: 21749,
            title: "Québec (Procureur général) c. SGS Canada inc.".into(),
            fields: fields
                .iter()
                .map(|(l, v)| (l.to_string(), v.to_string()))
                .collect(),
            text: text.into(),
        }
    }

    fn scc() -> &'static DecisiaSite {
        decisia_site("scc-csc").unwrap()
    }

    #[test]
    fn a_translated_judgment_keeps_french_as_its_language_and_its_citations() {
        let text = format!("COUR SUPRÊME DU CANADA\nTraduction française officielle\n{FRENCH}");
        let parsed = decisia_decision(
            scc(),
            A2ajLanguage::French,
            &page(
                &[
                    ("Date", "2026-11-06"),
                    ("Référence neutre", "2026 CSC 37"),
                    ("Numéro de dossier", "41334, 41335"),
                    ("Juges", "Wagner, Richard; Karakatsanis, Andromache"),
                    ("Sujets", "Droit constitutionnel\nRelations de travail"),
                ],
                &text,
            ),
        )
        .unwrap();
        let sf = &parsed.source_fields;
        assert_eq!(sf.get("original_lang"), None);
        assert_eq!(sf["lang"], "fra");
        assert_eq!(sf["neutral_citation"], "2026 CSC 37");
        assert_eq!(sf["report_citation"], Value::Null);
        assert_eq!(sf["judges"][1], "Karakatsanis, Andromache");
        assert_eq!(sf["subjects"][1], "Relations de travail");
        let d = &parsed.decision;
        assert_eq!(d.source_uid, "scc-csc/21749/fr");
        assert_eq!(parsed.court.code, "ca_cour_supreme");
        assert_eq!(
            d.numero_dossiers,
            Some(vec!["41334".to_string(), "41335".to_string()])
        );
        let rebuilt = from_source_fields_decisia(&d.texte_integral_clean, sf, &d.source_uid);
        assert_eq!(&rebuilt, d);
    }

    #[test]
    fn a_report_era_judgment_has_its_report_citation_and_no_docket() {
        let fields = [("Date", "1970-12-21"), ("Recueil", "[1971] RCS 321")];
        let parsed = decisia_decision(scc(), A2ajLanguage::French, &page(&fields, FRENCH)).unwrap();
        assert_eq!(parsed.source_fields["report_citation"], "[1971] RCS 321");
        assert_eq!(parsed.decision.numero_dossiers, None);
    }

    #[test]
    fn a_federal_court_s_english_page_is_read_under_its_labels() {
        let fc = decisia_site("fc-cf").unwrap();
        let parsed = decisia_decision(
            fc,
            A2ajLanguage::English,
            &page(
                &[
                    ("Court (s) Database", "Federal Court Decisions"),
                    ("Date", "2026-11-20"),
                    ("Neutral citation", "2026 FC 1437"),
                    ("File numbers", "T-2218-26"),
                ],
                ENGLISH,
            ),
        )
        .unwrap();
        assert_eq!(parsed.decision.source_uid, "fc-cf/21749/en");
        assert_eq!(parsed.court.code, "ca_tribunal_premiere_instance_federale");
        assert_eq!(parsed.source_fields["dockets"], json!(["T-2218-26"]));
        assert_eq!(parsed.source_fields["lang"], "eng");
        assert_eq!(
            parsed.source_fields["source_url"],
            "https://decisions.fct-cf.gc.ca/fc-cf/decisions/en/item/21749/index.do"
        );
    }

    #[test]
    fn a_page_serving_the_other_language_is_refused() {
        assert_eq!(
            decisia_decision(
                scc(),
                A2ajLanguage::French,
                &page(&[("Date", "1985-03-01")], ENGLISH)
            ),
            Err(DecisiaRefused::OtherLanguage)
        );
        assert_eq!(
            decisia_decision(
                scc(),
                A2ajLanguage::English,
                &page(&[("Date", "1985-03-01")], FRENCH)
            ),
            Err(DecisiaRefused::OtherLanguage)
        );
        assert_eq!(
            decisia_decision(scc(), A2ajLanguage::French, &page(&[], FRENCH)),
            Err(DecisiaRefused::NoDate)
        );
    }
}
