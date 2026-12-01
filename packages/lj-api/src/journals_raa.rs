//! The `raa` fond, the prefectures' recueils searched by their words, newest first: the
//! département is their one axis, and a recueil taken down is neither listed nor counted.

use std::collections::HashMap;
use std::sync::LazyLock;

use chrono::NaiveDate;
use lj_dtos::{
    journal_acteur_role, journal_fond_label, FacetChoice, FacetTag, JournalFacetAxis, JournalHit,
    JournalSearchRequest,
};
use lj_norm::referential_labels::departement_label;
use lj_store::repository::{DecisionRepository, RaaFilter, RaaHitRow};
use lj_textsearch::highlight::Highlight;
use lj_vocab::JOURNAL_FOND_RAA;
use regex::Regex;

use crate::error::{ApiError, Result};
use crate::journals_gazette::by_count;
use crate::raa_acts;
use crate::state::AppState;

fn question(req: &JournalSearchRequest) -> Option<&str> {
    req.q.as_deref().map(str::trim).filter(|q| !q.is_empty())
}

/// A page of the fond, newest first, and its total. Under another fond's filter it answers nothing.
pub async fn page(
    state: &AppState,
    req: &JournalSearchRequest,
    avec_hits: bool,
) -> Result<(Vec<JournalHit>, i64)> {
    if !req.famille.is_empty()
        || !req.cpv.is_empty()
        || !req.metier.is_empty()
        || req.echeance_jours.is_some()
    {
        return Ok((Vec::new(), 0));
    }
    let f = filter(req);
    let conn = state.pool.get().await?;
    let repo = DecisionRepository::new(&conn);
    let total = repo.raa_total(&f).await?;
    if !avec_hits {
        return Ok((Vec::new(), total));
    }
    let rows = repo
        .raa_search(&f, i64::from(req.limit.min(100)), i64::from(req.offset))
        .await?;
    Ok((rows.iter().map(hit_from).collect(), total))
}

fn filter(req: &JournalSearchRequest) -> RaaFilter<'_> {
    let (date_from, date_to) = crate::journals::dates(req);
    RaaFilter {
        text: question(req),
        depts: &req.zone,
        date_from,
        date_to,
    }
}

/// The département axis, counted without its own filter.
pub async fn axes(state: &AppState, req: &JournalSearchRequest) -> Result<Vec<JournalFacetAxis>> {
    let conn = state.pool.get().await?;
    let counts = DecisionRepository::new(&conn)
        .raa_depts(&filter(req))
        .await?;
    Ok(vec![JournalFacetAxis {
        key: "zone".to_string(),
        label: "Département".to_string(),
        choices: by_count(
            counts
                .into_iter()
                .map(|(code, count)| FacetChoice {
                    label: departement_label(&code).unwrap_or(&code).to_string(),
                    value: code,
                    count,
                    parent: None,
                    hint: None,
                })
                .collect(),
        ),
    }])
}

/// The pages of recueil `id`, each empty while it awaits its OCR; none when it is not read.
pub async fn pages(state: &AppState, id: i64) -> Result<Vec<Option<String>>> {
    let conn = state.pool.get().await?;
    let mut rows = DecisionRepository::new(&conn).raa_pages(&[id]).await?;
    Ok(rows.pop().map(|(_, pages)| pages).unwrap_or_default())
}

/// A recueil hit landed on the page of the act holding the question's words.
pub struct Landed {
    pub page: usize,
    /// The act's number and title.
    pub act: Option<(String, Option<String>)>,
    pub passage: String,
}

/// Where each recueil of `ids` lands for `question`, read from its pages.
pub async fn landings(
    state: &AppState,
    ids: &[i64],
    question: &str,
) -> Result<HashMap<i64, Landed>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = {
        let conn = state.pool.get().await?;
        DecisionRepository::new(&conn).raa_pages(ids).await?
    };
    let query = Highlight::parse(question);
    tokio::task::spawn_blocking(move || {
        rows.into_iter()
            .filter_map(|(id, pages)| {
                let pages: Vec<&str> = pages
                    .iter()
                    .map(|p| p.as_deref().unwrap_or_default())
                    .collect();
                let acts = raa_acts::acts(&pages);
                let landing = raa_acts::land(&pages, &acts, &query)?;
                let act = landing
                    .act
                    .map(|i| (acts[i].number.clone(), acts[i].title.clone()));
                Some((
                    id,
                    Landed {
                        page: landing.page,
                        act,
                        passage: landing.passage,
                    },
                ))
            })
            .collect()
    })
    .await
    .map_err(|e| ApiError::Internal(format!("raa landing task: {e}")))
}

/// Tantivy escapes the snippet it cuts as HTML.
pub(crate) fn unescape(snippet: &str) -> String {
    snippet
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

fn hit_from(r: &RaaHitRow) -> JournalHit {
    JournalHit {
        uid: format!("raa:{}", r.id),
        fond: JOURNAL_FOND_RAA.to_string(),
        fond_label: journal_fond_label(JOURNAL_FOND_RAA)
            .unwrap_or_default()
            .to_string(),
        titre: title(&r.title, r.published, r.head.as_deref()),
        description: r
            .excerpt
            .as_deref()
            .map(unescape)
            .filter(|e| !e.trim().is_empty()),
        acteur: crate::notices::prefecture(&r.publisher).unwrap_or_default(),
        acteur_role: journal_acteur_role(JOURNAL_FOND_RAA).to_string(),
        jurisdiction: "FR".to_string(),
        journal: None,
        zones: r
            .dept
            .iter()
            .map(|code| FacetTag {
                key: code.clone(),
                label: departement_label(code).unwrap_or(code).to_string(),
            })
            .collect(),
        famille: None,
        cpv: None,
        cpv_deduit: false,
        metiers: Vec::new(),
        metiers_deduits: false,
        date_publication: r.published.map(|d| d.to_string()).unwrap_or_default(),
        echeance: None,
        closed: false,
        attribue: false,
        url_action: r.url.clone(),
        reference: None,
        procedure: None,
        first_seen_at: None,
        canaux: vec!["raa".to_string()],
    }
}

/// The cover the State's publishing tool prints on a recueil: « RECUEIL DES ACTES
/// ADMINISTRATIFS SPÉCIAL (NOMINATIFS) N°17-2026-095 PUBLIÉ LE 24 MARS 2026 ».
static COVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"RECUEIL DES ACTES ADMINISTRATIFS\s*(SP[ÉE]CIAL)?\s*(\(NOMINATIFS\))?\s*N\s*°\s*([A-Z0-9]+(?:-[A-Z0-9]+){1,4})\s+PUBLI[ÉE]E?\s+LE\s+(\d{1,2}(?:ER)?\s+\p{L}+\s+\d{4})",
    )
    .unwrap()
});

/// A recueil's title. A prefecture that titles it with its file name gets one composed from
/// the cover its body opens on, else from the number and the kind the file name gives.
pub(crate) fn title(given: &str, published: Option<NaiveDate>, head: Option<&str>) -> String {
    let given = given.trim();
    let spaced = given.contains(char::is_whitespace);
    if spaced && !slug(given.split_whitespace().next().unwrap_or_default()) {
        return given.to_string();
    }
    let head = head.map(|h| h.char_indices().nth(300).map_or(h, |(at, _)| &h[..at]));
    if let Some(c) = head.and_then(|h| COVER.captures(h)) {
        let kind = Kind {
            special: c.get(1).is_some(),
            nominative: c.get(2).is_some(),
            part: None,
        };
        let date = c[4].split_whitespace().collect::<Vec<_>>().join(" ");
        return kind.title(Some(&c[3]), Some(&date.to_lowercase()));
    }
    let name = NamedRecueil::read(given);
    let date = published.map(|d| lj_core::titles::format_fr_date(&d.to_string()));
    match name {
        Some(n) if !spaced || n.number.is_some() => {
            n.kind.title(n.number.as_deref(), date.as_deref())
        }
        _ => given.to_string(),
    }
}

/// A word cut like a file name: three parts or more, letters and digits.
fn slug(word: &str) -> bool {
    word.split(['-', '_']).count() >= 3
        && word.chars().any(char::is_alphabetic)
        && word.chars().any(|c| c.is_ascii_digit())
}

struct Kind {
    special: bool,
    nominative: bool,
    part: Option<String>,
}

impl Kind {
    fn title(&self, number: Option<&str>, date: Option<&str>) -> String {
        let mut t = "Recueil des actes administratifs".to_string();
        if self.special {
            t.push_str(" spécial");
        }
        if self.nominative {
            t.push_str(" (nominatifs)");
        }
        if let Some(n) = number {
            t.push_str(&format!(" n° {n}"));
        }
        if let Some(d) = date {
            t.push_str(&format!(" du {d}"));
        }
        if let Some(p) = &self.part {
            t.push_str(&format!(", partie {p}"));
        }
        t
    }
}

/// What a recueil's file name says of it.
struct NamedRecueil {
    number: Option<String>,
    kind: Kind,
}

impl NamedRecueil {
    /// `None` when the name is no recueil's, such as an act's (`AP_derogation_bruit`).
    fn read(name: &str) -> Option<Self> {
        let stem = name
            .strip_suffix(".pdf")
            .or_else(|| name.strip_suffix(".PDF"))
            .unwrap_or(name);
        let words: Vec<String> = stem
            .split(|c: char| matches!(c, '-' | '_' | '.' | '(' | ')') || c.is_whitespace())
            .filter(|w| !w.is_empty())
            .map(|w| {
                let w = w.to_lowercase();
                w.strip_prefix("n°").map_or(w.clone(), str::to_string)
            })
            .collect();
        if !words
            .iter()
            .any(|w| w == "raa" || w == "raae" || w.starts_with("recueil"))
        {
            return None;
        }
        let ordinal = || {
            stem.split(['-', '_', ' ']).find_map(|w| {
                let n = w.strip_prefix("n°").or_else(|| w.strip_prefix("N°"))?;
                (!n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| n.to_string())
            })
        };
        Some(Self {
            number: tool_number(&words).or_else(ordinal),
            kind: Kind {
                special: words
                    .iter()
                    .any(|w| matches!(w.as_str(), "special" | "spécial" | "spe")),
                nominative: words
                    .iter()
                    .any(|w| matches!(w.as_str(), "nominatifs" | "nominatif")),
                part: words
                    .windows(2)
                    .find(|p| p[0] == "partie" && p[1].bytes().all(|b| b.is_ascii_digit()))
                    .map(|p| p[1].clone()),
            },
        })
    }
}

/// The publishing tool's number, département, year and rank (`14-2026-484`, `r02-2025-182`,
/// `idf-036-2023-12`), told apart from a date written the same way (`93-2026-03-05`).
fn tool_number(words: &[String]) -> Option<String> {
    let digits = |w: &str, n: std::ops::RangeInclusive<usize>| {
        n.contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit())
    };
    let place =
        |w: &str| matches!(w, "2a" | "2b") || digits(w.strip_prefix('r').unwrap_or(w), 2..=3);
    words.windows(3).enumerate().find_map(|(i, w)| {
        let year = digits(&w[1], 4..=4) && (w[1].starts_with("19") || w[1].starts_with("20"));
        let date = w[2].len() == 2 && words.get(i + 3).is_some_and(|d| digits(d, 2..=2));
        let region = match i.checked_sub(1).map(|p| words[p].as_str()) {
            Some("idf") => "IDF-",
            _ => "",
        };
        (place(&w[0]) && year && digits(&w[2], 2..=4) && !date)
            .then(|| format!("{region}{}-{}-{}", w[0].to_uppercase(), w[1], w[2]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(given: &str, published: &str) -> String {
        title(
            given,
            NaiveDate::parse_from_str(published, "%Y-%m-%d").ok(),
            None,
        )
    }

    #[test]
    fn a_file_name_title_is_composed_from_the_cover() {
        let head = "CHARENTE-MARITIME RECUEIL DES ACTES ADMINISTRATIFS SPÉCIAL (NOMINATIFS) \
                    N°17-2026-095\nPUBLIÉ LE 24 MARS 2026 Sommaire";
        assert_eq!(
            title("Recueil-26-03-24-095-nominatifs", None, Some(head)),
            "Recueil des actes administratifs spécial (nominatifs) n° 17-2026-095 du 24 mars 2026"
        );
        let head = "PRÉFET DE LA MARTINIQUE RECUEIL DES ACTES ADMINISTRATIFS N°R02-2026-161 \
                    PUBLIÉ LE 1ER MAI 2026";
        assert_eq!(
            title(
                "recueil-r02-2026-161-recueil-des-actes-administratifs",
                None,
                Some(head)
            ),
            "Recueil des actes administratifs n° R02-2026-161 du 1er mai 2026"
        );
    }

    #[test]
    fn a_title_the_prefecture_wrote_is_kept_whatever_the_cover() {
        let head = "RECUEIL DES ACTES ADMINISTRATIFS N°72-2026-160 PUBLIÉ LE 27 JUILLET 2026";
        assert_eq!(
            title("RAA n°160 du 27 juillet 2026", None, Some(head)),
            "RAA n°160 du 27 juillet 2026"
        );
    }

    #[test]
    fn without_a_cover_the_file_name_gives_the_number_and_the_kind() {
        assert_eq!(
            named(
                "recueil-76-2026-406-recueil-des-actes-administratifs",
                "2026-11-27"
            ),
            "Recueil des actes administratifs n° 76-2026-406 du 27 novembre 2026"
        );
        assert_eq!(
            named(
                "recueil-2a-2024-001-recueil-des-actes-administratifs-special-1",
                "2024-01-02"
            ),
            "Recueil des actes administratifs spécial n° 2A-2024-001 du 2 janvier 2024"
        );
        assert_eq!(
            named("2025_11_17_RAA_N°73-2025-256-special", "2025-11-17"),
            "Recueil des actes administratifs spécial n° 73-2025-256 du 17 novembre 2025"
        );
        assert_eq!(
            named("Recueil_n°239_du_28_novembre_2025_Partie_1", "2025-11-28"),
            "Recueil des actes administratifs n° 239 du 28 novembre 2025, partie 1"
        );
        assert_eq!(
            named(
                "recueil-idf-036-2023-12-RAA-nominatifs du 19.12.2023",
                "2023-12-19"
            ),
            "Recueil des actes administratifs (nominatifs) n° IDF-036-2023-12 du 19 décembre 2023"
        );
        assert_eq!(
            named("20251223_RAA_spécial", "2025-12-23"),
            "Recueil des actes administratifs spécial du 23 décembre 2025"
        );
    }

    #[test]
    fn a_date_written_like_a_number_is_no_number() {
        assert_eq!(
            named(
                "recueil-93-2026-03-05-recueil-des-actes-administratifs",
                "2026-03-05"
            ),
            "Recueil des actes administratifs du 5 mars 2026"
        );
    }

    #[test]
    fn a_name_spaced_after_its_file_name_is_composed_only_on_a_number() {
        assert_eq!(
            named(
                "recueilDS-75-2024-527-recueil-des-actes-administratifs-special du 21.08.2024",
                "2024-08-21"
            ),
            "Recueil des actes administratifs spécial n° 75-2024-527 du 21 août 2024"
        );
        assert_eq!(
            named("2025-06-02-RAA spécial- AP indemnisation CE", "2025-06-02"),
            "2025-06-02-RAA spécial- AP indemnisation CE"
        );
    }

    #[test]
    fn an_act_s_file_name_is_kept() {
        assert_eq!(
            named("AP_derogation_bruit_EIFFAGE", "2024-05-07"),
            "AP_derogation_bruit_EIFFAGE"
        );
    }
}
