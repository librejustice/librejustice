//! The International Court of Justice's decisions, from its case pages and the PDFs staged.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Value};

use lj_core::decision::Decision;
use lj_core::error::{CoreError, Result};

use crate::build_source_fields;
use crate::european::extract_sections_europe;
use crate::reflow::reflow_page_text;

pub const CIJ_TYPE: &str = "CIJ";
pub const CIJ_CODE: &str = "cij";
pub const CIJ_LABEL: &str = "Cour internationale de justice";
pub const ICJ_SITE: &str = "https://www.icj-cij.org";
const TEXT_FLOOR: usize = 400;

/// The Court's name in Dutch and in German.
pub fn icj_names() -> Vec<(&'static str, Value)> {
    vec![(
        CIJ_CODE,
        json!({ "nl": { "name": "Internationaal Gerechtshof" }, "de": { "name": "Internationaler Gerichtshof" } }),
    )]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IcjKind {
    Judgment,
    Order,
    AdvisoryOpinion,
}

impl IcjKind {
    fn of(code: &str) -> Option<Self> {
        match code.to_ascii_uppercase().as_str() {
            "JUD" => Some(Self::Judgment),
            "ORD" => Some(Self::Order),
            "ADV" => Some(Self::AdvisoryOpinion),
            _ => None,
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Judgment => "judgment",
            Self::Order => "order",
            Self::AdvisoryOpinion => "advisory-opinion",
        }
    }

    /// The French name a citation closes on.
    fn nature(self) -> &'static str {
        match self {
            Self::Judgment => "arrêt",
            Self::Order => "ordonnance",
            Self::AdvisoryOpinion => "avis consultatif",
        }
    }
}

/// A PDF of the site, in French or in English.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcjFile {
    pub lang: &'static str,
    pub name: String,
    pub url: String,
}

/// A separate opinion or declaration, its title in each language the pages give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcjOpinion {
    pub titles: BTreeMap<&'static str, String>,
    pub files: Vec<IcjFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcjDecision {
    /// `143-20120203-JUD-01`: the case, the day, the kind and the rank among that day's.
    pub key: String,
    pub kind: IcjKind,
    pub date: String,
    pub titles: BTreeMap<&'static str, String>,
    pub subtitles: BTreeMap<&'static str, String>,
    pub files: Vec<IcjFile>,
    pub opinions: Vec<IcjOpinion>,
}

impl IcjDecision {
    /// An order that only fixes or extends time-limits.
    pub fn fixes_time_limits(&self) -> bool {
        self.kind == IcjKind::Order && self.subtitles.values().any(|s| TIME_LIMITS.is_match(s))
    }

    fn removes_the_case(&self) -> bool {
        self.kind == IcjKind::Order && self.subtitles.values().any(|s| REMOVAL.is_match(s))
    }

    /// The files a text in `lang` is read from: the decision's, then each opinion's.
    pub fn files_in(&self, lang: &str) -> Vec<&IcjFile> {
        self.files
            .iter()
            .chain(self.opinions.iter().flat_map(|o| o.files.iter()))
            .filter(|f| f.lang == lang)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IcjCase {
    pub number: u32,
    pub titles: BTreeMap<&'static str, String>,
    pub decisions: Vec<IcjDecision>,
}

static TIME_LIMITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)time[- ]limits?|\bdélais?\b").unwrap());
static REMOVAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)removal from (?:the )?list|discontinuance|radiation|désistement").unwrap()
});
static DOCUMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<div class="cases-document">"#).unwrap());
static FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"href="([^"]*/((\d+)-(\d{8})-([A-Za-z]{3})-(\d\d)-(\d\d)-([A-Za-z]+)\.pdf))""#)
        .unwrap()
});
static TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)class="title"[^>]*>(.*?)</a>"#).unwrap());
static SUBTITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<h6 class="other-title\s*">(.*?)</h6>"#).unwrap());
static OPINION_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<h6>(.*?)</h6>").unwrap());
static PAGE_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?s)<h1 class="title">(.*?)</h1>"#).unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());

/// An HTML fragment's text on one line.
fn text_of(fragment: &str) -> String {
    let bare = TAG.replace_all(fragment, " ");
    html_escape::decode_html_entities(&bare)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `fr` for `FR`, `FRC` or `FRE`, `en` for their English twins, and whether it is the plain one.
fn file_lang(code: &str) -> Option<(&'static str, bool)> {
    let code = code.to_ascii_uppercase();
    let lang = match code.get(..2)? {
        "FR" => "fr",
        "EN" => "en",
        _ => return None,
    };
    code[2..]
        .chars()
        .all(|c| c == 'C' || c == 'E')
        .then_some((lang, code.len() == 2))
}

fn absolute(href: &str) -> String {
    if href.starts_with("http") {
        href.to_string()
    } else {
        format!("{ICJ_SITE}{href}")
    }
}

/// The French and English PDFs a fragment links, one per language, by opinion rank.
fn files_by_rank(fragment: &str) -> BTreeMap<String, Vec<IcjFile>> {
    let mut picked: BTreeMap<(String, &'static str), (bool, IcjFile)> = BTreeMap::new();
    for c in FILE.captures_iter(fragment) {
        let Some((lang, plain)) = file_lang(&c[8]) else {
            continue;
        };
        let file = IcjFile {
            lang,
            name: c[2].to_string(),
            url: absolute(&c[1]),
        };
        let slot = (c[7].to_string(), lang);
        if picked.get(&slot).is_none_or(|(held, _)| plain && !held) {
            picked.insert(slot, (plain, file));
        }
    }
    let mut out: BTreeMap<String, Vec<IcjFile>> = BTreeMap::new();
    for ((rank, _), (_, file)) in picked {
        out.entry(rank).or_default().push(file);
    }
    for files in out.values_mut() {
        files.sort_by_key(|f| f.lang != "fr");
    }
    out
}

/// The decisions a case page lists in `lang`; one listed twice keeps its fuller listing.
fn page_decisions(page: &str, lang: &'static str) -> BTreeMap<String, IcjDecision> {
    let starts: Vec<usize> = DOCUMENT.find_iter(page).map(|m| m.end()).collect();
    let mut out: BTreeMap<String, IcjDecision> = BTreeMap::new();
    for (i, start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(page.len());
        let block = &page[*start..end];
        let Some(head) = FILE.captures(block) else {
            continue;
        };
        let Some(kind) = IcjKind::of(&head[5]) else {
            continue;
        };
        if &head[7] != "00" {
            continue;
        }
        let key = format!(
            "{}-{}-{}-{}",
            &head[3],
            &head[4],
            head[5].to_ascii_uppercase(),
            &head[6]
        );
        let mut parts = block.split(r#"<div class="subdocument"#);
        let main = parts.next().unwrap_or_default();
        let files = files_by_rank(main).remove("00").unwrap_or_default();
        let opinions: Vec<IcjOpinion> = parts
            .filter_map(|part| {
                let files: Vec<IcjFile> = files_by_rank(part).into_values().next()?;
                let title = OPINION_TITLE.captures(part).map(|c| text_of(&c[1]))?;
                Some(IcjOpinion {
                    titles: BTreeMap::from([(lang, title)]),
                    files,
                })
            })
            .collect();
        let one = |re: &Regex| {
            re.captures(main)
                .map(|c| text_of(&c[1]))
                .filter(|t| !t.is_empty())
                .map(|t| BTreeMap::from([(lang, t)]))
                .unwrap_or_default()
        };
        let day = &head[4];
        let decision = IcjDecision {
            key: key.clone(),
            kind,
            date: format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]),
            titles: one(&TITLE),
            subtitles: one(&SUBTITLE),
            files,
            opinions,
        };
        let links = |d: &IcjDecision| {
            d.files.len() + d.opinions.iter().map(|o| o.files.len()).sum::<usize>()
        };
        if out
            .get(&key)
            .is_none_or(|held| links(held) < links(&decision))
        {
            out.insert(key, decision);
        }
    }
    out
}

/// A case from its English page, the French one adding its titles to the same files.
pub fn icj_case(number: u32, english: &str, french: Option<&str>) -> IcjCase {
    let mut titles = BTreeMap::new();
    let mut decisions = page_decisions(english, "en");
    titles.extend(PAGE_TITLE.captures(english).map(|c| ("en", text_of(&c[1]))));
    if let Some(french) = french {
        titles.extend(PAGE_TITLE.captures(french).map(|c| ("fr", text_of(&c[1]))));
        for (key, fr) in page_decisions(french, "fr") {
            let Some(decision) = decisions.get_mut(&key) else {
                continue;
            };
            decision.titles.extend(fr.titles);
            decision.subtitles.extend(fr.subtitles);
            for opinion in &mut decision.opinions {
                let twin = fr.opinions.iter().find(|o| {
                    o.files
                        .iter()
                        .any(|f| opinion.files.iter().any(|g| g.name == f.name))
                });
                if let Some(twin) = twin {
                    opinion.titles.extend(twin.titles.clone());
                }
            }
        }
    }
    titles.retain(|_, t| !t.is_empty());
    IcjCase {
        number,
        titles,
        decisions: decisions.into_values().collect(),
    }
}

static CASE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"href="(?:https://www\.icj-cij\.org)?/?case/(\d+)""#).unwrap());

/// The case numbers a page links, each once, in order.
pub fn icj_case_numbers(page: &str) -> Vec<u32> {
    let mut numbers: Vec<u32> = CASE_LINK
        .captures_iter(page)
        .filter_map(|c| c[1].parse().ok())
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

static LISTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/case-related/\d+/(\d+)-(\d{8})-([A-Za-z]{3})-(\d\d)-00-[A-Za-z]+\.pdf").unwrap()
});

/// The decisions the site's listing of its latest ones names, keyed, with their case.
pub fn icj_listed(page: &str) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = LISTED
        .captures_iter(page)
        .filter(|c| IcjKind::of(&c[3]).is_some())
        .filter_map(|c| {
            let key = format!(
                "{}-{}-{}-{}",
                &c[1],
                &c[2],
                c[3].to_ascii_uppercase(),
                &c[4]
            );
            Some((key, c[1].parse().ok()?))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn icj_source_uid(key: &str, lang: &str) -> String {
    format!("icj/{key}/{lang}")
}

static PRINTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:.{0,40}\.indb\s+\d+|\d\d/\d\d/\d\d\s+\d\d:\d\d|-?\s*\d{1,4}\s*-?)$").unwrap()
});

/// A PDF's text without its running heads, page numbers and printer's marks, in paragraphs.
pub fn icj_text(raw: &str) -> String {
    let pages: Vec<Vec<&str>> = raw.split('\x0c').map(|p| p.lines().collect()).collect();
    let head = |line: &str| {
        line.trim()
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim()
            .to_lowercase()
    };
    let mut heads: HashMap<String, usize> = HashMap::new();
    for page in &pages {
        for line in page.iter().filter(|l| !l.trim().is_empty()).take(2) {
            *heads.entry(head(line)).or_default() += 1;
        }
    }
    let mut kept: Vec<&str> = Vec::new();
    for page in &pages {
        let mut top = 0;
        for line in page {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                kept.push(line);
                continue;
            }
            top += 1;
            if PRINTER.is_match(trimmed) {
                continue;
            }
            let h = head(line);
            if top <= 2 && (h.is_empty() || heads.get(&h).copied().unwrap_or(0) >= 2) {
                continue;
            }
            kept.push(line);
        }
        kept.push("");
    }
    reflow_page_text(&kept.join("\n"))
}

pub struct IcjParsed {
    pub decision: Decision,
    pub source_fields: Value,
}

/// A decision's text in `lang`: its own PDF's, then each staged opinion's, in order.
pub fn parse_icj_decision(
    case: &IcjCase,
    decision: &IcjDecision,
    lang: &'static str,
    texts: &[(&IcjFile, String)],
) -> Result<IcjParsed> {
    let own = texts
        .iter()
        .find(|(f, _)| decision.files.contains(f))
        .map(|(_, t)| icj_text(t))
        .filter(|t| t.chars().count() >= TEXT_FLOOR)
        .ok_or_else(|| CoreError::Xml(format!("icj {} {lang}: no decision text", decision.key)))?;
    let mut opinions: Vec<String> = Vec::new();
    let mut opinion_titles: Vec<String> = Vec::new();
    for opinion in &decision.opinions {
        let Some((_, raw)) = texts.iter().find(|(f, _)| opinion.files.contains(f)) else {
            continue;
        };
        opinions.push(icj_text(raw));
        opinion_titles.extend(
            opinion
                .titles
                .get(lang)
                .or_else(|| opinion.titles.values().next())
                .cloned(),
        );
    }
    let full_text = std::iter::once(own.trim())
        .chain(opinions.iter().map(|o| o.trim()))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let in_lang =
        |m: &BTreeMap<&'static str, String>| m.get(lang).or_else(|| m.values().next()).cloned();
    let files: Vec<&str> = texts.iter().map(|(f, _)| f.name.as_str()).collect();
    let page = match lang {
        "fr" => format!("{ICJ_SITE}/fr/affaire/{}", case.number),
        _ => format!("{ICJ_SITE}/case/{}", case.number),
    };
    let mut fields = json!({
        "key": decision.key,
        "case": case.number,
        "kind": decision.kind.slug(),
        "type": decision.kind.nature(),
        "date": decision.date,
        "dockets": [case.number.to_string()],
        "case_name": in_lang(&case.titles),
        "title": in_lang(&decision.titles),
        "subtitle": in_lang(&decision.subtitles),
        "opinions": opinion_titles,
        "files": files,
        "outcome": decision.removes_the_case().then_some("Radiation"),
        "lang": if lang == "fr" { "fra" } else { "eng" },
        "url_site": page,
    });
    let parsed = decision_of(&icj_source_uid(&decision.key, lang), &fields, &full_text);
    if let Some(sections) = build_source_fields(&json!({}), &parsed.sections).get("sections") {
        fields["sections"] = sections.clone();
    }
    Ok(IcjParsed {
        decision: parsed,
        source_fields: fields,
    })
}

fn decision_of(source_uid: &str, fields: &Value, full_text: &str) -> Decision {
    let dockets: Vec<String> = fields["dockets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    Decision {
        source_uid: source_uid.to_string(),
        member_name: fields["key"].as_str().unwrap_or_default().to_string(),
        ecli: None,
        jurisdiction_source_code: Some(CIJ_CODE.to_string()),
        chamber: None,
        nac: None,
        jurisdiction_name: Some(CIJ_LABEL.to_string()),
        jurisdiction_type: Some(CIJ_TYPE.to_string()),
        jurisdiction_location: None,
        numero_dossier: dockets.first().cloned(),
        numero_dossiers: (!dockets.is_empty()).then_some(dockets),
        numero_role: None,
        date_lecture: fields["date"].as_str().map(str::to_string),
        date_audience: None,
        date_mise_jour: None,
        formation: None,
        type_decision: None,
        type_recours: None,
        solution: fields["outcome"].as_str().map(str::to_string),
        publication_codes: Vec::new(),
        avocat_requerant: None,
        listed_counsel: Vec::new(),
        themes: Vec::new(),
        attacked: None,
        texte_integral_raw: full_text.to_string(),
        texte_integral_clean: full_text.to_string(),
        sections: extract_sections_europe(full_text),
        metadata_header: String::new(),
        parse_warnings: Vec::new(),
    }
}

pub(crate) fn source_uid_is_icj(source_uid: &str) -> bool {
    source_uid.starts_with("icj/")
}

/// Branch of [`crate::FromSourceFields`] for `icj/`, on what the parse stored.
pub(crate) fn from_source_fields_icj(
    full_text: &str,
    source_fields: &Value,
    source_uid: &str,
) -> Decision {
    decision_of(source_uid, source_fields, full_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const F: &str = "https://www.icj-cij.org/sites/default/files/case-related/143/";

    fn buttons(names: &[&str]) -> String {
        names
            .iter()
            .map(|n| format!(r#"<a href="{F}{n}" class="file-button" target="_blank">x</a> "#))
            .collect()
    }

    fn document(title: &str, subtitle: &str, own: &[&str], opinions: &[(&str, &[&str])]) -> String {
        let subs: String = opinions
            .iter()
            .map(|(t, names)| {
                format!(
                    r#"<div class="subdocument "> <a href="{F}{}" target="_blank"> <h6>{t}</h6> </a> <div class="file-buttons "> {} </div> </div> "#,
                    names[0],
                    buttons(names)
                )
            })
            .collect();
        format!(
            r#"<div class="cases-document"> <div class="title-wrapper"> <a href="{F}{}" class="title" target="_blank"> <p>{title}</p> </a> </div> <h6 class="other-title  ">{subtitle}</h6> <div class="file-buttons"> {} </div> <div class="subdocuments"> {subs} </div> </div>"#,
            own[0],
            buttons(own)
        )
    }

    fn pages() -> (String, String) {
        let judgment = |t: &str, a: &str, b: &str| {
            document(
                t,
                "",
                &[
                    "143-20120203-JUD-01-00-EN.pdf",
                    "143-20120203-JUD-01-00-FR.pdf",
                    "143-20120203-JUD-01-00-BI.pdf",
                ],
                &[
                    (
                        a,
                        &[
                            "143-20120203-JUD-01-01-EN.pdf",
                            "143-20120203-JUD-01-01-FR.pdf",
                        ],
                    ),
                    (
                        b,
                        &[
                            "143-20120203-JUD-01-02-EN.pdf",
                            "143-20120203-JUD-01-02-FRC.pdf",
                        ],
                    ),
                ],
            )
        };
        let english = format!(
            r#"<h1 class="title"><span>Jurisdictional Immunities of the State (Germany v. Italy: Greece intervening)</span></h1>
<h4 class="document-type">Latest Developments</h4>{}
<h4 class="document-type">Orders</h4>{}{}
<h4 class="document-type">Judgments</h4>{}"#,
            document(
                "Judgment of 3 February 2012",
                "",
                &["143-20120203-JUD-01-00-EN.pdf"],
                &[]
            ),
            document(
                "Order of 29 April 2009",
                "Fixing of time-limits: Memorial and Counter-Memorial",
                &[
                    "143-20090429-ORD-01-00-EN.pdf",
                    "143-20090429-ORD-01-00-FR.pdf"
                ],
                &[]
            ),
            document(
                "Order of 10 May 2012",
                "Removal from the List",
                &[
                    "143-20120510-ord-01-00-en.pdf",
                    "143-20120510-ord-01-00-fr.pdf"
                ],
                &[]
            ),
            judgment(
                "Judgment of 3 February 2012",
                "Separate opinion of Judge Koroma",
                "Dissenting opinion of Judge Yusuf"
            ),
        );
        let french = format!(
            r#"<h1 class="title"><span>Immunités juridictionnelles de l&#039;Etat (Allemagne c. Italie; Grèce (intervenant))</span></h1>
<h4 class="document-type">Arrêts</h4>{}"#,
            judgment(
                "Arrêt du 3 février 2012",
                "Opinion individuelle de M. le juge Koroma",
                "Opinion dissidente de M. le juge Yusuf"
            ),
        );
        (english, french)
    }

    #[test]
    fn a_case_page_lists_each_decision_once_with_its_opinions_in_both_languages() {
        let (english, french) = pages();
        let case = icj_case(143, &english, Some(&french));
        assert_eq!(
            case.titles["fr"],
            "Immunités juridictionnelles de l'Etat (Allemagne c. Italie; Grèce (intervenant))"
        );
        let keys: Vec<&str> = case.decisions.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "143-20090429-ORD-01",
                "143-20120203-JUD-01",
                "143-20120510-ORD-01"
            ]
        );
        let flags: Vec<bool> = case
            .decisions
            .iter()
            .map(IcjDecision::fixes_time_limits)
            .collect();
        assert_eq!(flags, [true, false, false]);
        let judgment = &case.decisions[1];
        assert_eq!(judgment.titles["fr"], "Arrêt du 3 février 2012");
        assert_eq!(judgment.opinions.len(), 2);
        assert_eq!(
            judgment.opinions[1].titles["fr"],
            "Opinion dissidente de M. le juge Yusuf"
        );
        let names = |lang| -> Vec<String> {
            judgment
                .files_in(lang)
                .iter()
                .map(|f| f.name.clone())
                .collect()
        };
        assert_eq!(
            names("fr"),
            [
                "143-20120203-JUD-01-00-FR.pdf",
                "143-20120203-JUD-01-01-FR.pdf",
                "143-20120203-JUD-01-02-FRC.pdf"
            ]
        );
        assert_eq!(names("en").len(), 3);
    }

    #[test]
    fn a_case_list_links_its_cases_relative_or_rooted() {
        let page = r#"<a href="case/1"><p>Corfu Channel</p></a>
<a href="/case/178">x</a><a href="https://www.icj-cij.org/case/3">x</a><a href="case/1">again</a>"#;
        assert_eq!(icj_case_numbers(page), [1, 3, 178]);
    }

    #[test]
    fn the_latest_listing_names_decisions_and_their_case() {
        let page = r#"<a href="/sites/default/files/case-related/178/178-20261119-jud-01-00-en.pdf">x</a>
<a href="/sites/default/files/case-related/178/178-20261119-jud-01-00-fr.pdf">x</a>
<a href="/sites/default/files/case-related/164/164-20261116-ord-01-00-en.pdf">x</a>
<a href="/sites/default/files/case-related/164/164-20261116-PRE-01-00-en.pdf">x</a>"#;
        assert_eq!(
            icj_listed(page),
            [
                ("164-20261116-ORD-01".to_string(), 164),
                ("178-20261119-JUD-01".to_string(), 178)
            ]
        );
    }

    #[test]
    fn a_text_loses_its_running_heads_page_numbers_and_printer_marks() {
        let raw = "SEPARATE OPINION OF JUDGE KOROMA\n\n1. I have voted in favour of the Court's Judgment.\n62\n\n6 CIJ1031.indb 120\n\n22/11/13 12:25\n\x0c158 \t jurisdictional immunities of the state (sep. op. koroma)\n\n2. The Court has made a finding.\n\x0c159 \t jurisdictional immunities of the state (sep. op. koroma)\n\n3. Germany has acknowledged it.\n";
        let text = icj_text(raw);
        assert!(text.contains("SEPARATE OPINION OF JUDGE KOROMA"));
        assert!(text.contains("2. The Court has made a finding."));
        for gone in ["sep. op. koroma", "indb", "12:25", "\n62\n"] {
            assert!(!text.contains(gone), "{gone}: {text}");
        }
    }

    #[test]
    fn a_text_joins_the_opinions_to_the_decision_and_a_removal_order_strikes_out() {
        let (english, french) = pages();
        let case = icj_case(143, &english, Some(&french));
        let judgment = &case.decisions[1];
        let body = |words: &str| format!("{words}\n\n{}", "Le texte de la Cour. ".repeat(30));
        let files = judgment.files_in("fr");
        let texts = vec![
            (files[0], body("ARRÊT")),
            (files[2], body("OPINION DISSIDENTE DE M. LE JUGE YUSUF")),
        ];
        let parsed = parse_icj_decision(&case, judgment, "fr", &texts).unwrap();
        let text = &parsed.decision.texte_integral_clean;
        assert!(text.starts_with("ARRÊT"));
        assert!(text.contains("OPINION DISSIDENTE DE M. LE JUGE YUSUF"));
        assert_eq!(parsed.decision.source_uid, "icj/143-20120203-JUD-01/fr");
        assert_eq!(parsed.decision.solution, None);
        assert_eq!(parsed.source_fields["type"], "arrêt");
        assert_eq!(
            parsed.source_fields["opinions"],
            json!(["Opinion dissidente de M. le juge Yusuf"])
        );
        assert_eq!(parsed.source_fields["case_name"], case.titles["fr"]);

        let removal = &case.decisions[2];
        let texts = vec![(removal.files_in("en")[0], body("ORDER"))];
        let parsed = parse_icj_decision(&case, removal, "en", &texts).unwrap();
        assert_eq!(parsed.decision.solution.as_deref(), Some("Radiation"));
        assert_eq!(parsed.decision.date_lecture.as_deref(), Some("2012-05-10"));
    }
}
