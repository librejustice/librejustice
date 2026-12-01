//! An arrêt of the Belgian Conseil d'État (`raadvst-consetat.be`): its search rows and PDF texts.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use lj_core::decision::Decision;

use crate::juportal::{belgian_court, BelgianCourt};
use crate::reflow_page_text;

pub const RAADVST_BASE_URL: &str = "https://www.raadvst-consetat.be";

/// A language the court rules in, and a text of an arrêt is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RaadvstLanguage {
    French,
    Dutch,
    German,
}

/// The court's name in each language, spaces and apostrophes removed.
const HEADINGS: [(&str, RaadvstLanguage); 4] = [
    ("RAADVANSTATE", RaadvstLanguage::Dutch),
    ("CONSEILDÉTAT", RaadvstLanguage::French),
    ("CONSEILDETAT", RaadvstLanguage::French),
    ("STAATSRAT", RaadvstLanguage::German),
];

/// Words each language writes often and the other two hardly ever.
const MARKERS: [(RaadvstLanguage, &[&str]); 3] = [
    (
        RaadvstLanguage::French,
        &[
            "le", "la", "les", "des", "du", "une", "est", "qui", "aux", "dans", "pour", "sur",
        ],
    ),
    (
        RaadvstLanguage::Dutch,
        &[
            "het", "een", "niet", "zijn", "wordt", "werd", "deze", "ook", "naar", "bij", "voor",
            "worden",
        ],
    ),
    (
        RaadvstLanguage::German,
        &[
            "der", "und", "das", "nicht", "ist", "wird", "dem", "eine", "auf", "für", "wurde",
            "nach",
        ],
    ),
];

/// The languages in the order the stock reads them.
pub const RAADVST_LANGUAGES: [RaadvstLanguage; 3] = [
    RaadvstLanguage::French,
    RaadvstLanguage::Dutch,
    RaadvstLanguage::German,
];

impl RaadvstLanguage {
    /// The Publications Office code, `fra`.
    pub fn code(self) -> &'static str {
        match self {
            RaadvstLanguage::French => "fra",
            RaadvstLanguage::Dutch => "nld",
            RaadvstLanguage::German => "deu",
        }
    }

    /// The site's code, `fr`, which its search filters by and a provenance ends on.
    pub fn short(self) -> &'static str {
        match self {
            RaadvstLanguage::French => "fr",
            RaadvstLanguage::Dutch => "nl",
            RaadvstLanguage::German => "de",
        }
    }

    pub fn from_short(short: &str) -> Option<Self> {
        RAADVST_LANGUAGES.into_iter().find(|l| l.short() == short)
    }

    /// The language a text is written in: the court's name it opens on, else the words of each
    /// it uses, `None` under 5 of them. A Dutch asylum arrêt quotes more French than Dutch.
    pub fn of_text(text: &str) -> Option<Self> {
        let opening: String = text
            .chars()
            .take(400)
            .filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '\u{2019}'))
            .flat_map(char::to_uppercase)
            .collect();
        if let Some((_, language)) = HEADINGS
            .iter()
            .filter_map(|(name, language)| opening.find(name).map(|at| (at, *language)))
            .min_by_key(|(at, _)| *at)
        {
            return Some(language);
        }
        let mut counts = [0usize; 3];
        for word in text.split(|c: char| !c.is_alphabetic()) {
            let word = word.to_lowercase();
            for (i, (_, words)) in MARKERS.iter().enumerate() {
                if words.contains(&word.as_str()) {
                    counts[i] += 1;
                }
            }
        }
        let (i, &most) = counts.iter().enumerate().max_by_key(|(_, n)| **n)?;
        (most >= 5).then_some(MARKERS[i].0)
    }

    /// `/arresten/{n}` serves the Dutch text, `/arrets/{n}/de` the German, `/arrets/{n}` the French
    /// or, for an arrêt with no French text, its original.
    pub fn of_path(path: &str) -> Option<(u32, Self)> {
        let (language, rest) = if let Some(rest) = path.strip_prefix("/arresten/") {
            (RaadvstLanguage::Dutch, rest)
        } else {
            let rest = path.strip_prefix("/arrets/")?;
            match rest.strip_suffix("/de") {
                Some(number) => (RaadvstLanguage::German, number),
                None => (RaadvstLanguage::French, rest),
            }
        };
        Some((rest.parse().ok()?, language))
    }
}

/// A document of the site's search: an arrêt in one language, its original or a translation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaadvstRow {
    pub number: u32,
    /// The language its path names, its text's unless the site serves an original at `/arrets/{n}`.
    pub language: RaadvstLanguage,
    /// `/arresten/199085`.
    pub path: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// `VIII`, `Vbis`, `AGAV`.
    pub chamber: Option<String>,
    /// The case numbers, `A. 249.209/VIII-13.550`: the search lists a joined arrêt once for each.
    pub dockets: Vec<String>,
    pub subject: Option<String>,
}

/// A page of the search: the documents it counts over all its pages, and this page's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaadvstListing {
    pub total: usize,
    pub rows: Vec<RaadvstRow>,
    /// The rows naming an arrêt with no document to open yet.
    pub unlinked: usize,
}

/// A document row whose path names no language the site serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaadvstUnknownPath(pub String);

static TOTAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<strong>([\d.]+)</strong>\s*r(?:&#xE9;|é)sultats").expect("raadvst total regex")
});
static TITLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<a href="([^"]+)" class="o-card__title-link""#).expect("raadvst title regex")
});
static DETAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<dt>([^<]*)</dt>\s*<dd>([^<]*)</dd>").expect("raadvst detail regex")
});
static SUBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<p class="text-body-s text-black/60 m-0">(.*?)</p>"#)
        .expect("raadvst subject regex")
});
static YEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?s)<a href="[^"]*[?&](?:amp;)?year=(\d{4})"[^>]*>.*?c-search-filters__count">([\d.]+)</span>"#,
    )
    .expect("raadvst year regex")
});

fn count(dotted: &str) -> Option<usize> {
    dotted.replace('.', "").parse().ok()
}

fn decoded(raw: &str) -> Option<String> {
    let value = html_escape::decode_html_entities(raw.trim())
        .trim()
        .to_string();
    (!value.is_empty()).then_some(value)
}

/// `24-11-2026` as `2026-11-24`.
fn iso_date(date: &str) -> Option<String> {
    let mut parts = date.trim().split('-');
    let (day, month, year) = (parts.next()?, parts.next()?, parts.next()?);
    (day.len() == 2 && month.len() == 2 && year.len() == 4 && parts.next().is_none())
        .then(|| format!("{year}-{month}-{day}"))
}

/// A page of the search, `None` when it states no total, which none of its pages omits.
pub fn parse_raadvst_listing(html: &str) -> Option<Result<RaadvstListing, RaadvstUnknownPath>> {
    let total = count(&TOTAL.captures(html)?[1])?;
    let mut rows = Vec::new();
    let mut unlinked = 0;
    for item in html
        .split("<article class=\"o-card c-search-result")
        .skip(1)
    {
        let Some(path) = TITLE.captures(item).map(|c| c[1].to_string()) else {
            unlinked += 1;
            continue;
        };
        let Some((number, language)) = RaadvstLanguage::of_path(&path) else {
            return Some(Err(RaadvstUnknownPath(path)));
        };
        let mut date = None;
        let mut chamber = None;
        let mut docket = None;
        for detail in DETAIL.captures_iter(item) {
            let value = decoded(&detail[2]);
            match html_escape::decode_html_entities(detail[1].trim()).as_ref() {
                "Date:" => date = value.as_deref().and_then(iso_date),
                "Chambre:" => chamber = value,
                "Numéro de rôle:" => docket = value,
                _ => {}
            }
        }
        let Some(date) = date else { continue };
        rows.push(RaadvstRow {
            number,
            language,
            path,
            date,
            chamber,
            dockets: docket.into_iter().collect(),
            subject: SUBJECT.captures(item).and_then(|c| decoded(&c[1])),
        });
    }
    Some(Ok(RaadvstListing {
        total,
        rows,
        unlinked,
    }))
}

/// The documents of each year the search's filters count, `(2026, 1615)`.
pub fn raadvst_year_counts(html: &str) -> Vec<(u16, usize)> {
    YEAR.captures_iter(html)
        .filter_map(|c| Some((c[1].parse().ok()?, count(&c[2])?)))
        .collect()
}

/// An arrêt's document as the search gives it, with the language of the arrêt itself.
#[derive(Debug, Clone, Copy)]
pub struct RaadvstArret<'a> {
    pub row: &'a RaadvstRow,
    /// A document in another language than this is the arrêt's translation.
    pub original: RaadvstLanguage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaadvstRefused {
    /// The PDF holds no text layer worth the name: a scan.
    NoText,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RaadvstParsed {
    pub decision: Decision,
    pub source_fields: Value,
    /// The language its text is written in.
    pub language: RaadvstLanguage,
}

/// The non-blank characters an arrêt holds at least.
const DECISION_FLOOR: usize = 200;

/// `XIII - 8728 - 1/3`, `IX-10.102-1/23`, `106.212/Vbis-35d - 1/7`, `- 1/8` under its case line.
static FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[-\x{2013}]?\s*(?:[A-Za-z0-9./]+(?:\s*[-\x{2013}]\s*[A-Za-z0-9./]+)*\s*)?[-\x{2013}]\s*\d{1,3}\s*/\s*\d{1,3}$",
    )
    .expect("raadvst footer regex")
});

/// The rule under the parties, which `pdftotext` glues to the first heading.
static GLUED_RULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\x0C?[-_]{10,})(\S.*)$").expect("raadvst rule regex"));

/// A short line ending on a page counter, `VI vac - VI - 22.624 - 2/34`: what precedes it, the page, the pages.
static PAGED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.{0,60}?)[\s\-\x{2010}\x{2013}]*(\d{1,3})\s*/\s*(\d{1,3})$")
        .expect("raadvst paged regex")
});

static PROSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\p{Ll}{7,}").expect("raadvst prose regex"));

/// The arrêt's ECLI the court prints alone on a line of each page, or of the first.
static PAGE_ECLI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^ECLI:BE:RVSCE:\d{4}:ARR\.[\d.]+$").expect("raadvst page ecli regex")
});

/// The barcode the court prints on each page, `‡CJDRJBFFJ-BCJAFAV‡`, alone or inside a line.
static BARCODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*‡[A-Z]+-[A-Z]+‡").expect("raadvst barcode regex"));

/// A footer `pdftotext` glued to the end of a line of text, `de ambteX-6896-5/7`.
static GLUED_FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[IVXL]+(?:bis)?\s*[-\x{2013}]\s*[\d.]+[a-z]{0,2}\s*[-\x{2013}]\s*\d{1,3}\s*/\s*\d{1,3}$",
    )
    .expect("raadvst glued footer regex")
});

static ROMAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[IVXL]+$").expect("raadvst roman regex"));

/// The court's row of the Belgian table, which juportal's arrêts of the court carry too.
pub fn raadvst_court() -> &'static BelgianCourt {
    belgian_court("RVSCE").expect("the Conseil d'État is a Belgian court of the table")
}

pub fn raadvst_source_uid(number: u32, language: RaadvstLanguage) -> String {
    format!("raadvst-consetat/{number}/{}", language.short())
}

/// The arrêt's number as the court prints it, `249.237`.
pub fn raadvst_dotted(number: u32) -> String {
    let digits = number.to_string();
    let mut dotted = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            dotted.push('.');
        }
        dotted.push(c);
    }
    dotted
}

/// The ECLI juportal gives the arrêt, `ECLI:BE:RVSCE:2020:ARR.249.237`, the year its date's.
pub fn raadvst_ecli(number: u32, date: &str) -> String {
    format!(
        "ECLI:BE:RVSCE:{}:ARR.{}",
        &date[..4],
        raadvst_dotted(number)
    )
}

/// `VIII` reads `VIIIe chambre`, `VIIIe kamer`, `VIII. Kammer`; `AGAV` or `Vbis` stay as written.
fn chamber_name(chamber: &str, language: RaadvstLanguage) -> String {
    if !ROMAN.is_match(chamber) {
        return chamber.to_string();
    }
    match language {
        RaadvstLanguage::French => format!("{chamber}e chambre"),
        RaadvstLanguage::Dutch => format!("{chamber}e kamer"),
        RaadvstLanguage::German => format!("{chamber}. Kammer"),
    }
}

/// The lines whose page counter runs through the document, `- 1/30` then `- 2/30`, whatever their
/// case line, `VIII - 11.026 & 12.208` or `VIrect 22.553`.
fn page_counters(lines: &[&str]) -> HashSet<usize> {
    let mut by_total: HashMap<u32, (HashSet<u32>, Vec<usize>)> = HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(c) = PAGED.captures(line.trim()) else {
            continue;
        };
        let (Ok(page), Ok(pages)) = (c[2].parse::<u32>(), c[3].parse::<u32>()) else {
            continue;
        };
        if page == 0 || page > pages || PROSE.is_match(&c[1]) {
            continue;
        }
        let (seen, at) = by_total.entry(pages).or_default();
        seen.insert(page);
        at.push(i);
    }
    by_total
        .into_values()
        .filter(|(seen, _)| seen.len() >= 2)
        .flat_map(|(_, at)| at)
        .collect()
}

/// The court's fonts give `‟` for the apostrophe.
fn clean_text(pdf_text: &str) -> String {
    let lines: Vec<&str> = pdf_text.lines().collect();
    let counters = page_counters(&lines);
    let bare: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !counters.contains(i) && !FOOTER.is_match(l.trim()))
        .filter_map(|(_, l)| {
            let unmarked = BARCODE.replace_all(l, "");
            (l.trim().is_empty() || !unmarked.trim().is_empty()).then_some(unmarked)
        })
        .flat_map(|l| {
            let l = GLUED_FOOTER
                .replace(l.trim_end(), "")
                .replace('\u{201F}', "\u{2019}");
            match GLUED_RULE.captures(&l) {
                Some(c) => vec![c[1].to_string(), c[2].to_string()],
                None => vec![l],
            }
        })
        .filter(|l| !PAGE_ECLI.is_match(l.trim()))
        .collect();
    reflow_page_text(&bare.join("\n"))
}

fn decision_of(
    number: u32,
    language: RaadvstLanguage,
    date: &str,
    chamber: Option<&str>,
    case_dockets: &[String],
    text: String,
) -> Decision {
    let court = raadvst_court();
    let dotted = raadvst_dotted(number);
    let ecli = raadvst_ecli(number, date);
    let mut dockets = vec![dotted.clone()];
    dockets.extend(case_dockets.iter().cloned());
    Decision {
        source_uid: raadvst_source_uid(number, language),
        member_name: ecli.clone(),
        ecli: Some(ecli),
        jurisdiction_source_code: Some(court.code.to_string()),
        chamber: chamber.map(|c| chamber_name(c, language)),
        nac: None,
        jurisdiction_name: Some(court.label.to_string()),
        jurisdiction_type: Some(court.jurisdiction_type.to_string()),
        jurisdiction_location: None,
        numero_dossier: Some(dotted),
        numero_dossiers: Some(dockets),
        numero_role: None,
        date_lecture: Some(date.to_string()),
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

/// Parses a document of an arrêt from its row of the search and the text of its PDF.
pub fn parse_raadvst(
    arret: &RaadvstArret<'_>,
    pdf_text: &str,
) -> Result<RaadvstParsed, RaadvstRefused> {
    let text = clean_text(pdf_text);
    if text.chars().filter(|c| !c.is_whitespace()).count() < DECISION_FLOOR {
        return Err(RaadvstRefused::NoText);
    }
    let row = arret.row;
    let language = RaadvstLanguage::of_text(&text).unwrap_or(row.language);
    let source_fields = json!({
        "number": row.number,
        "ecli": raadvst_ecli(row.number, &row.date),
        "date": row.date,
        "chamber": row.chamber,
        "dockets": row.dockets,
        "subject": row.subject,
        "url_site": format!("{RAADVST_BASE_URL}{}", row.path),
        "lang": language.code(),
        "original_lang": arret.original.code(),
    });
    Ok(RaadvstParsed {
        decision: decision_of(
            row.number,
            language,
            &row.date,
            row.chamber.as_deref(),
            &row.dockets,
            text,
        ),
        source_fields,
        language,
    })
}

/// Branch of [`Decision::from_source_fields`] for `raadvst-consetat/`, on what the parse stored.
pub(crate) fn from_source_fields_raadvst(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    let number = source_fields
        .get("number")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or_else(|| {
            panic!("source_fields raadvst-consetat without a number ({source_uid})")
        });
    let language = source_uid
        .rsplit('/')
        .next()
        .and_then(RaadvstLanguage::from_short)
        .unwrap_or_else(|| panic!("raadvst-consetat uid without a language ({source_uid})"));
    let field = |k: &str| source_fields.get(k).and_then(Value::as_str);
    let date = field("date")
        .unwrap_or_else(|| panic!("source_fields raadvst-consetat without a date ({source_uid})"));
    let dockets: Vec<String> = source_fields
        .get("dockets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    decision_of(
        number,
        language,
        date,
        field("chamber"),
        &dockets,
        full_text.to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r##"<p class="text-body-m text-gray-700" aria-live="polite">
                    <strong>2.676</strong>
                    r&#xE9;sultats
                </p>
                    <li>
                        <a href="/fr/recherche/arrets?language=fr&amp;pageSize=50&amp;year=2009"
                           hx-get="/fr/recherche/arrets?language=fr&amp;pageSize=50&amp;year=2009" hx-target="#search-results"
                           class="c-search-filters__option"
                           aria-pressed="false">
                            <span class="c-search-filters__marker" aria-hidden="true"></span>
                            <span class="c-search-filters__label" title="2009">2009</span>
                            <span class="c-search-filters__count">2.676</span>
                        </a>
                    </li>
                <ol class="space-y-4 list-none p-0 m-0">
                        <li>
                            <article class="o-card c-search-result">
    <div class="o-card__body">
        <div class="o-card__content">
            <h3 class="o-card__title">
                    <a href="/arresten/199085" class="o-card__title-link" target="_blank" rel="noopener">
                        Arr&#xEA;t 199.085 <span class="sr-only">(PDF, opent in een nieuw venster)</span>
                    </a>
            </h3>
            <dl class="c-search-result__details">
                    <div>
                        <dt>Date:</dt>
                        <dd>18-12-2009</dd>
                    </div>
                    <div>
                        <dt>Chambre:</dt>
                        <dd>VIII</dd>
                    </div>
                    <div>
                        <dt>Num&#xE9;ro de r&#xF4;le:</dt>
                        <dd>A. 156.280/VIII-4.724</dd>
                    </div>
            </dl>
                <p class="text-body-m m-0 line-clamp-2">In zake : DEBIE Jacques, rue de la Chaudronnerie 65</p>
                <p class="text-body-s text-black/60 m-0">
                    Fonction publique communautaire et r&#xE9;gionale - Recrutement et carri&#xE8;re
                </p>
        </div>
    </div>
</article>
                        </li>
                        <li>
                            <article class="o-card c-search-result">
            <h3 class="o-card__title">
                    <a href="/arrets/197277/de" class="o-card__title-link" target="_blank" rel="noopener">
                        Arr&#xEA;t 197.277</a>
            </h3>
            <dl class="c-search-result__details">
                    <div><dt>Date:</dt><dd>23-10-2009</dd></div>
                    <div><dt>Chambre:</dt><dd>Vbis</dd></div>
                    <div><dt>Num&#xE9;ro de r&#xF4;le:</dt><dd>A. 185.820/Vbis-16</dd></div>
            </dl>
</article>
                        </li>
                        <li>
                            <article class="o-card c-search-result">
            <h3 class="o-card__title">
                <span class="o-card__title-text">Arr&#xEA;t 266.858</span>
            </h3>
            <dl class="c-search-result__details">
                    <div><dt>Date:</dt><dd>29-05-2026</dd></div>
                    <div><dt>Chambre:</dt><dd>XV</dd></div>
            </dl>
</article>
                        </li>
                </ol>
<p class="c-footer__copyright">&#xA9; Conseil d&#x27;&#xC9;tat</p>"##;

    #[test]
    fn a_search_page_gives_its_total_its_years_and_each_document() {
        let listing = parse_raadvst_listing(PAGE).unwrap().unwrap();
        assert_eq!(listing.total, 2_676);
        assert_eq!(listing.unlinked, 1);
        assert_eq!(
            listing.rows,
            vec![
                RaadvstRow {
                    number: 199_085,
                    language: RaadvstLanguage::Dutch,
                    path: "/arresten/199085".into(),
                    date: "2009-12-18".into(),
                    chamber: Some("VIII".into()),
                    dockets: vec!["A. 156.280/VIII-4.724".into()],
                    subject: Some(
                        "Fonction publique communautaire et régionale - Recrutement et carrière"
                            .into()
                    ),
                },
                RaadvstRow {
                    number: 197_277,
                    language: RaadvstLanguage::German,
                    path: "/arrets/197277/de".into(),
                    date: "2009-10-23".into(),
                    chamber: Some("Vbis".into()),
                    dockets: vec!["A. 185.820/Vbis-16".into()],
                    subject: None,
                },
            ]
        );
        assert_eq!(raadvst_year_counts(PAGE), vec![(2009, 2_676)]);
        assert_eq!(parse_raadvst_listing("<html>Un instant</html>"), None);
        assert_eq!(
            parse_raadvst_listing(&PAGE.replace("/arrets/197277/de", "/avis/197277")),
            Some(Err(RaadvstUnknownPath("/avis/197277".into())))
        );
    }

    #[test]
    fn an_arret_s_ecli_is_juportal_s() {
        assert_eq!(
            raadvst_ecli(249_237, "2020-12-15"),
            "ECLI:BE:RVSCE:2020:ARR.249.237"
        );
        assert_eq!(
            raadvst_ecli(60_000, "1996-06-11"),
            "ECLI:BE:RVSCE:1996:ARR.60.000"
        );
        assert_eq!(raadvst_dotted(999), "999");
        assert_eq!(raadvst_dotted(1_000), "1.000");
    }

    const PDF_TEXT: &str = "CONSEIL D’ÉTAT, SECTION DU CONTENTIEUX ADMINISTRATIF
LE PRÉSIDENT DE LA XIIIe CHAMBRE
ARRÊT
no 249.237 du 15 décembre 2020
A. 228.733/XIII-8728
En cause : la société anonyme RENEWI,
contre :
la Région wallonne.
-----------------------------------------------------------------------------------------------------I. Objet de la requête
Par une requête introduite le 1er août 2019, la société anonyme Van Gansewinkel demande
l‟annulation de « l‟arrêté ministériel du 7 mai 2019 relatif à l‟adoption du périmètre de
reconnaissance de la zone d‟activité économique ».

XIII - 8728 - 1/3
\u{c}III. Désistement
Par un courrier du 9 octobre 2020, la partie requérante a informé le Conseil d‟État de son
souhait de se désister de son recours. Rien ne s‟y oppose.
XIII - 8728 - 2/3
";

    fn row(language: RaadvstLanguage, path: &str) -> RaadvstRow {
        RaadvstRow {
            number: 249_237,
            language,
            path: path.into(),
            date: "2020-12-15".into(),
            chamber: Some("XIII".into()),
            dockets: vec!["A. 228.733/XIII-8.728".into()],
            subject: Some("Plans d'aménagement".into()),
        }
    }

    #[test]
    fn a_document_loses_its_page_footers_and_reads_as_juportal_s_arret() {
        let row = row(RaadvstLanguage::French, "/arrets/249237");
        let arret = RaadvstArret {
            row: &row,
            original: RaadvstLanguage::French,
        };
        let parsed = parse_raadvst(&arret, PDF_TEXT).unwrap();
        let d = &parsed.decision;
        assert_eq!(d.source_uid, "raadvst-consetat/249237/fr");
        assert_eq!(d.ecli.as_deref(), Some("ECLI:BE:RVSCE:2020:ARR.249.237"));
        assert_eq!(
            d.numero_dossiers,
            Some(vec![
                "249.237".to_string(),
                "A. 228.733/XIII-8.728".to_string()
            ])
        );
        assert_eq!(d.chamber.as_deref(), Some("XIIIe chambre"));
        assert_eq!(
            d.jurisdiction_source_code.as_deref(),
            Some("be_cour_administrative_conseil_etat")
        );
        assert!(!d.texte_integral_clean.contains("8728 - 1/3"));
        assert!(!d.texte_integral_clean.contains("-----"));
        assert!(d
            .texte_integral_clean
            .lines()
            .any(|l| l == "I. Objet de la requête"));
        assert!(d
            .texte_integral_clean
            .contains("informé le Conseil d’État de son souhait"));
        assert_eq!(
            parsed.source_fields["url_site"],
            "https://www.raadvst-consetat.be/arrets/249237"
        );
        let restored = from_source_fields_raadvst(
            &d.texte_integral_clean,
            &parsed.source_fields,
            &d.source_uid,
        );
        assert_eq!(&restored, d);
    }

    const DUTCH_TEXT: &str = "RAAD VAN STATE, AFDELING BESTUURSRECHTSPRAAK
ARREST nr. 249.237 van 6 januari 2020 in de zaak A. 228.733/XIII-8.728
I. Voorwerp van de vordering
De vordering strekt tot de schorsing van de tenuitvoerlegging van het besluit van het college.
De verzoekende partij is van oordeel dat het besluit niet naar behoren werd gemotiveerd en dat
deze beslissing ook voor de buurt een ernstig nadeel zou zijn. Het verzoek wordt bij het college
ingediend. Een nota werd ingediend en de partijen zijn opgeroepen voor de terechtzitting. Het
middel is ernstig, want het besluit is niet afdoende gemotiveerd en het nadeel is niet te
herstellen. De verwerende partij heeft een nota ingediend en het administratief dossier is bij
de Raad neergelegd. Deze beslissing wordt niet geschorst.
";

    #[test]
    fn a_document_is_in_its_text_s_language_wherever_the_site_serves_it() {
        for (path, original) in [
            ("/arrets/249237", RaadvstLanguage::Dutch),
            ("/arresten/249237", RaadvstLanguage::French),
        ] {
            let row = row(RaadvstLanguage::of_path(path).unwrap().1, path);
            let arret = RaadvstArret {
                row: &row,
                original,
            };
            let parsed = parse_raadvst(&arret, DUTCH_TEXT).unwrap();
            assert_eq!(parsed.decision.source_uid, "raadvst-consetat/249237/nl");
            assert_eq!(parsed.decision.chamber.as_deref(), Some("XIIIe kamer"));
            assert_eq!(parsed.source_fields["lang"], "nld");
            assert_eq!(parsed.source_fields["original_lang"], original.code());
        }
    }

    #[test]
    fn a_text_is_in_the_language_of_the_court_s_name_it_opens_on() {
        let quoting = "RAAD VAN STATE\nARREST nr. 250.001\nDe bestreden beslissing luidt: « Le \
            Commissaire général estime que les déclarations du requérant sur les faits qui sont à \
            la base de sa demande ne sont pas crédibles, dans la mesure où il ne produit pour les \
            étayer aucun document et que ses déclarations sur la date de son départ et sur le \
            trajet qui l'a mené en Belgique sont contradictoires. » Het beroep is verworpen.";
        assert_eq!(
            RaadvstLanguage::of_text(quoting),
            Some(RaadvstLanguage::Dutch)
        );
        let short = "STAATSRAT\nURTEIL Nr. 250.002\nDie Klage wird zurückgewiesen.";
        assert_eq!(
            RaadvstLanguage::of_text(short),
            Some(RaadvstLanguage::German)
        );
        let translated =
            "Texte français, traduit du néerlandais\nCONSEIL D\u{2019}ÉTAT\nRAAD VAN STATE";
        assert_eq!(
            RaadvstLanguage::of_text(translated),
            Some(RaadvstLanguage::French)
        );
    }

    #[test]
    fn a_page_counter_running_through_the_text_is_a_footer_whatever_its_case_line() {
        let text = "En cause : la société anonyme X,
Me Sidney LEFEVRE, avocat, rue de Livourne 13-15/7
------------------------------------ECLI:BE:RVSCE:2025:ARR.262.000
VIII - 11.026 & 12.208 - 1/3
\u{c}----------------------------------------------------------------I. Objet des requêtes
Par une requête introduite le 1er juillet 2022, la partie requérante demande l’annulation.
ECLI:BE:RVSCE:2025:ARR.262.000

VI vac \u{2010} VI \u{2010} 22.624 - 2/3
\u{c}II. Procédure
La partie adverse a déposé un mémoire en réponse dans le délai ‡CJDRJBFFJ-BCJAFAV‡
‡CJDRJBFFJ-BCJAFAV‡
VIIIrect - 11.673 & 11.910 - 3/3
";
        let clean = clean_text(text);
        assert!(!clean.contains("/3"), "{clean}");
        assert!(!clean.contains("ECLI"), "{clean}");
        assert!(!clean.contains('‡'), "{clean}");
        assert!(clean.contains("dans le délai"), "{clean}");
        assert!(clean.contains("rue de Livourne 13-15/7"), "{clean}");
        assert!(!clean.contains("-----"), "{clean}");
        assert!(
            clean.lines().any(|l| l == "I. Objet des requêtes"),
            "{clean}"
        );
    }

    #[test]
    fn every_footer_the_court_wrote_is_one() {
        for footer in [
            "X-6509-1/4",
            "XIV-4857-10/10",
            "VIII-4724 \u{2013} 1/14",
            "VIII - 4724 - 1/11",
            "IX-10.102-1/23",
            "XIII - 10.824 - 4/4",
            "Vbis - 14fr - 1/7",
            "XIII - 2971-3162-3610-3617-3700 - 1/6",
            "106.212/Vbis-35d - 1/7",
            "187.224/Vbis-24fr-1/8",
            "- 24.029 - 1/6",
            "- 1/8",
        ] {
            assert!(FOOTER.is_match(footer), "{footer}");
        }
        for line in [
            "rue des Fories 2/10",
            "avenue du Château 22/15",
            "DEGUELLE 1/7/1981",
            "article 66, 6o, du règlement - 1/2 de la somme",
        ] {
            assert!(!FOOTER.is_match(line), "{line}");
        }
        assert_eq!(
            GLUED_FOOTER.replace("de formule bepaalt die \"de ambteX-6896-5/7", ""),
            "de formule bepaalt die \"de ambte"
        );
        assert_eq!(
            GLUED_FOOTER.replace("hun aanvraag tot inIV-16.091-13/16", ""),
            "hun aanvraag tot in"
        );
    }

    #[test]
    fn a_scan_is_refused() {
        let row = row(RaadvstLanguage::French, "/arrets/249237");
        let arret = RaadvstArret {
            row: &row,
            original: RaadvstLanguage::French,
        };
        assert_eq!(
            parse_raadvst(&arret, "XIII - 8728 - 1/3\n\u{c}XIII - 8728 - 2/3\n"),
            Err(RaadvstRefused::NoText)
        );
    }
}
