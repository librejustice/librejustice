//! Luxembourg's treaties, each read once from the Mémorial printing it after the act approving it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use anyhow::{anyhow, Result};
use lj_bucket::{key, Bucket};
use lj_fold::fold;
use lj_norm::treaty_parties::states_named;
use lj_sources::legilux::{LegiluxClient, LuTreaty};
use lj_store::repository::DecisionRepository;
use regex::Regex;

use super::super::legal_corpus::{load_articles, load_doc, CorpusArticle, CorpusDoc};
use super::sgg_bj::article;
use super::treaties::without_conclusion;
use super::{refused, LuListed, Run, Tally, Target};
use crate::ocr::{self, Ocr};

pub(super) const SOURCE: &str = "legilux-treaties";

/// The characters under which a page's text layer is a scan's.
const SCAN: usize = 100;
/// The line standing for a scan no OCR answer holds.
const UNREAD: &str = "[scan not read]";

static FURNITURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:\d{1,5}|[A-Z] \d+ - \d+|journal officiel.*|m[ée]morial.*|amtsblatt.*|des gro(?:ß|ss)herzogtums.*|du grand-duch[ée] de\s*|luxembourg|luxemburg|recueil de l[ée]gislation.*|[A-Z] [-\x{2013}\x{2014}]+ n° \d+.*|(?:eu|ue|ce)/\S+ \d+)$")
        .expect("furniture pattern")
});
static APPROVAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"approbation|approuv").expect("approval pattern"));
static LAW_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:doc\.\s*parl\.|mandons et ordonnons)").expect("law end pattern")
});
/// A signature line, which names the parties of the treaty it closes.
static SIGNATURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:pour |fait |done |for the )").expect("signature pattern")
});
static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:art(?:icle|\.)|artikel)\s*\d+").expect("article head pattern")
});
/// A first article in the languages the Mémorial prints a treaty in, `ARTICLE1` as a scan reads,
/// not `Article 1.5` nor `Article 1 8`, which a text layer gives for the 15th and 18th.
static FIRST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:art(?:icle|\.)|artikel)(?:\s*(?:1er|1)|\s+(?:premier|i))(?:[.:]?\s*$|[.:]?\s*[-\x{2013}(]|[.:]?\s+[^\d\s])")
        .expect("first article pattern")
});
/// The title opening a Luxembourg act, whose articles follow it.
static ACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:loi|r[èe]glement grand-ducal|arr[êe]t[ée] grand-ducal|r[èe]glement minist[ée]riel|arr[êe]t[ée] minist[ée]riel) du \d{1,2}(?:er)? \p{L}+ \d{4}")
        .expect("act pattern")
});
/// France, which the table of states leaves out.
static FRANCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bfrance\b|\brepublique francaise\b").expect("france pattern"));
/// A testimonium in the languages the Mémorial prints a treaty in, or the Union's signature block,
/// which opens in Bulgarian, in Spanish before 2007.
static WITNESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:en foi de quoi|in witness whereof|ten blijke waarvan|zu urkund dessen|съставено в|hecho en)")
        .expect("witness pattern")
});
static ANNEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(ANNEXES?)((?: [IVX\d]+)?)$").expect("annex pattern"));
static TRANSLATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\(?traduction\b").expect("translation pattern"));
static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z]{4,}").expect("word pattern"));
static FRENCH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:le|la|les|des|du|et|aux|est|sont)\b").expect("french"));
static FOREIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:the|and|shall|het|een|van|und|der|die|das)\b").expect("foreign")
});

fn words(text: &str) -> HashSet<String> {
    WORD.find_iter(&fold(text))
        .map(|w| w.as_str().to_string())
        .collect()
}

fn french(lines: &[&str]) -> bool {
    let text = fold(&lines.join(" "));
    FRENCH.find_iter(&text).count() > 2 * FOREIGN.find_iter(&text).count()
}

/// The lines before a first article searched for the treaty's name.
const HEADING: usize = 40;

/// A table of contents: two more article heads within the few short lines after `first`.
fn contents(lines: &[&str], first: usize) -> bool {
    let after = &lines[first + 1..(first + 8).min(lines.len())];
    after.iter().filter(|l| HEAD.is_match(l)).count() >= 2
        && after.iter().all(|l| l.chars().count() < 80)
}

/// The share of the words `named` the line `at` and the five after it hold.
fn share(lines: &[&str], at: usize, named: &HashSet<String>) -> f64 {
    let window = words(&lines[at..(at + 6).min(lines.len())].join(" "));
    named.intersection(&window).count() as f64 / named.len().max(1) as f64
}

/// The states `text` names besides Luxembourg.
fn states(text: &str) -> BTreeSet<&'static str> {
    let mut found: BTreeSet<&'static str> = states_named(text)
        .into_iter()
        .filter(|s| *s != "LU")
        .collect();
    if FRANCE.is_match(&fold(text)) {
        found.insert("FR");
    }
    found
}

/// A French text after an approval act, first article to testimonium.
struct Candidate<'a> {
    text: String,
    translated: bool,
    /// The lines before its first article, which name the treaty.
    heading: Vec<&'a str>,
}

/// The French texts printed after the approval act ending at `end`, each from its first article
/// to its testimonium, else to the next first article, but those of a Luxembourg act other than
/// one approving the treaty whose title's words are `named`.
fn candidates<'a>(lines: &[&'a str], end: usize, named: &HashSet<String>) -> Vec<Candidate<'a>> {
    let mut found = Vec::new();
    let (mut from, mut top, mut toc) = (end + 1, end + 1, None);
    while let Some(first) = (from..lines.len()).find(|&j| FIRST.is_match(lines[j])) {
        let next = (first + 1..lines.len())
            .find(|&j| FIRST.is_match(lines[j]))
            .unwrap_or(lines.len());
        let witness = (first + 1..next).find(|&j| WITNESS.is_match(lines[j]));
        let stop = witness.unwrap_or(next);
        let segment = &lines[first..stop];
        if !french(segment) {
            from = next;
            continue;
        }
        if contents(lines, first) {
            toc.get_or_insert(first);
            from = next;
            continue;
        }
        let latin = segment
            .iter()
            .rposition(|l| l.chars().any(|c| c.is_ascii_alphabetic()))
            .expect("a segment read as French holds Latin letters");
        let translated = lines[first.saturating_sub(30).max(end)..first]
            .iter()
            .any(|l| TRANSLATION.is_match(l));
        let start = toc.take().unwrap_or(first);
        let window = start.saturating_sub(HEADING).max(top)..first;
        let heading: Vec<&str> = lines[window.clone()]
            .iter()
            .filter(|l| !SIGNATURE.is_match(l))
            .copied()
            .collect();
        let act = window
            .into_iter()
            .any(|i| ACT.is_match(lines[i]) && share(lines, i, named) < 0.5);
        if !act {
            let text = &segment[..=latin];
            let last = text.iter().rposition(|l| french(std::slice::from_ref(l)));
            let tail = last.map_or(0, |l| {
                FOREIGN.find_iter(&fold(&text[l + 1..].join(" "))).count()
            });
            let text = match last {
                Some(l) if tail >= 3 => &text[..=l],
                _ => text,
            };
            found.push(Candidate {
                text: text.join("\n"),
                translated,
                heading,
            });
        }
        // A text without a testimonium may end in the heading of the next.
        top = witness.unwrap_or(first + 1);
        from = witness.map_or(next, |w| w + 1);
    }
    found
}

/// The states the line of `heading` nearest the first article naming one names.
fn nearest(heading: &[&str]) -> Option<BTreeSet<&'static str>> {
    heading
        .iter()
        .rev()
        .map(|line| states(line))
        .find(|named| !named.is_empty())
}

/// Which of `titles` the text under `heading` is: the one party to the states named nearest its
/// first article, else among those, or the titles naming no state when no title names them, the
/// one whose own words come nearest, else the one with no word of its own; `None` when that leaves
/// several or none.
fn owner(heading: &[&str], titles: &[String]) -> Option<usize> {
    let parties: Vec<BTreeSet<&str>> = titles.iter().map(|t| states(t)).collect();
    let named = nearest(heading).unwrap_or_default();
    let group: Vec<usize> = (0..titles.len())
        .filter(|&i| !parties[i].is_disjoint(&named))
        .collect();
    let group = match group.len() {
        1 => return Some(group[0]),
        0 => (0..titles.len())
            .filter(|&i| parties[i].is_empty())
            .collect(),
        _ => group,
    };
    let vocab: Vec<HashSet<String>> = titles.iter().map(|t| words(t)).collect();
    let own: Vec<HashSet<&String>> = group
        .iter()
        .map(|&i| {
            vocab[i]
                .iter()
                .filter(|w| (0..titles.len()).all(|j| j == i || !vocab[j].contains(*w)))
                .collect()
        })
        .collect();
    let near = heading.iter().rev().find_map(|line| {
        let said = words(line);
        let hit: Vec<usize> = (0..group.len())
            .filter(|&k| own[k].iter().any(|w| said.contains(*w)))
            .collect();
        (!hit.is_empty()).then_some(hit)
    });
    let left: Vec<usize> = match near {
        Some(hit) => hit,
        None => (0..group.len()).filter(|&k| own[k].is_empty()).collect(),
    };
    (left.len() == 1).then(|| group[left[0]])
}

/// The French text of `title` after its approval act, and whether it is printed as a translation:
/// the first whose heading names a state its title names, else the first when no heading names a
/// state, and the one that is its own when the act approves its `siblings` too.
fn cut(pages: &[String], title: &str, siblings: &[&str]) -> Option<(String, bool)> {
    let lines: Vec<&str> = pages
        .iter()
        .flat_map(|p| p.lines())
        .map(|l| l.trim().trim_matches(|c| c == '*' || c == '_').trim())
        .filter(|l| !l.is_empty() && !FURNITURE.is_match(l))
        .collect();
    let named = words(title);
    let law = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| APPROVAL.is_match(&fold(l)))
        .map(|(i, _)| (share(&lines, i, &named), i))
        .filter(|(share, _)| *share >= 0.5)
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))?
        .1;
    let end = (law..lines.len()).find(|&j| LAW_END.is_match(lines[j]))?;
    let found = candidates(&lines, end, &named);
    let at = match siblings.is_empty() {
        true => {
            let parties = states(&without_conclusion(title));
            let heard: Vec<BTreeSet<&str>> = found
                .iter()
                .map(|c| states(&c.heading.join("\n")))
                .collect();
            match parties.is_empty() {
                true => 0,
                false => heard
                    .iter()
                    .position(|h| !h.is_disjoint(&parties))
                    .or_else(|| heard.iter().all(BTreeSet::is_empty).then_some(0))?,
            }
        }
        false => {
            let titles: Vec<String> = std::iter::once(title)
                .chain(siblings.iter().copied())
                .map(without_conclusion)
                .collect();
            found
                .iter()
                .position(|c| owner(&c.heading, &titles) == Some(0))?
        }
    };
    found.into_iter().nth(at).map(|c| (c.text, c.translated))
}

/// The French text of `title` in `pages`, `Err` with the scans to read when one not read may hold it.
fn french_text(
    pages: &Pages,
    title: &str,
    siblings: &[&str],
) -> std::result::Result<Option<(String, bool)>, usize> {
    match cut(&pages.pages, title, siblings) {
        Some((text, _)) if text.contains(UNREAD) => Err(pages.unread),
        None if pages.unread > 0 => Err(pages.unread),
        found => Ok(found),
    }
}

/// The articles of a French text, the annex its last article runs into under a heading in capitals
/// cut apart as an `Annexe`.
fn articles(text: &str) -> Vec<CorpusArticle> {
    let mut found = lj_parse::journal_text_articles(text);
    let annex = found.last_mut().and_then(|last| {
        let lines: Vec<&str> = last.texte.lines().collect();
        let at = (1..lines.len()).find(|&i| ANNEX.is_match(lines[i].trim()))?;
        let head = ANNEX.captures(lines[at].trim()).expect("an annex heading");
        let num = format!("A{}{}", head[1][1..].to_lowercase(), &head[2]);
        let body = lines[at + 1..].join("\n");
        last.texte = lines[..at].join("\n");
        Some(article(num, None, &body, None))
    });
    found
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .chain(annex)
        .collect()
}

/// An approval act's pages, as its text layer gives them, then as the OCR reads its scans.
struct Pages {
    pages: Vec<String>,
    /// The pages, from 1, whose text layer is a scan's.
    scans: Vec<u32>,
    pdf: Arc<Vec<u8>>,
    read: bool,
    /// The scans no OCR answer holds, each standing as [`UNREAD`].
    unread: usize,
}

enum Read {
    Doc(Box<CorpusDoc>, u64),
    NoText(&'static str),
    /// Its text may lie in scans no OCR answer holds, so many.
    Unread(usize),
}

impl Run<'_> {
    pub(super) async fn lu_intl_lane(
        &self,
        client: &LegiluxClient,
        listed: &LuListed,
        targets: &[Target],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self
            .lu_treaties(client, listed, targets, limit, &mut tally)
            .await
        {
            tracing::error!(publisher = SOURCE, error = %e, "treaties run stopped");
            tally.failed.push(SOURCE.to_string());
        }
        tally
    }

    async fn approval_pages(&self, client: &LegiluxClient, url: &str) -> Result<Option<Pages>> {
        let Some(pdf) = client.file(url).await?.filter(|b| b.starts_with(b"%PDF")) else {
            return Ok(None);
        };
        let pdf = Arc::new(pdf);
        let bytes = pdf.clone();
        let text = tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_extract(&bytes))
            .await
            .map_err(|e| anyhow!("pdftotext task: {e}"))??;
        let mut pages: Vec<String> = text.split('\x0c').map(str::to_string).collect();
        if pages.last().is_some_and(|p| p.trim().is_empty()) {
            pages.pop();
        }
        let scans = (1u32..)
            .zip(&pages)
            .filter(|(_, p)| p.trim().chars().count() < SCAN)
            .map(|(n, _)| n)
            .collect();
        Ok(Some(Pages {
            pages,
            scans,
            pdf,
            read: false,
            unread: 0,
        }))
    }

    /// Reads the scans of `pages` once from the OCR answers kept, `ocr` asked for those none holds.
    async fn read_scans(
        &self,
        ocr: Option<&Ocr>,
        bucket: &Bucket,
        url: &str,
        pages: &mut Pages,
    ) -> Result<()> {
        let stem = url
            .rsplit('/')
            .next()
            .unwrap_or(url)
            .trim_end_matches(".pdf")
            .to_string();
        let answer = key::ocr(&format!("legilux/{stem}-scans"));
        if let Some(ocr) = ocr {
            let (pdf, scans) = (pages.pdf.clone(), pages.scans.clone());
            let part =
                tokio::task::spawn_blocking(move || lj_sources::pdf::pages_extract(&pdf, &scans))
                    .await
                    .map_err(|e| anyhow!("qpdf task: {e}"))??;
            ocr.document_kept(bucket, &answer, &part, &stem).await?;
        }
        let (kept, _) = ocr::kept_answer(bucket, &answer).await?;
        for (i, n) in (1u32..).zip(&pages.scans) {
            pages.pages[*n as usize - 1] = match kept.get(&i) {
                Some(page) => lj_parse::clean_ocr_markdown(&ocr::markdown(page)),
                None => {
                    pages.unread += 1;
                    UNREAD.to_string()
                }
            };
        }
        pages.read = true;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn lu_treaty(
        &self,
        client: &LegiluxClient,
        ocr: Option<&Ocr>,
        bucket: &Bucket,
        read: &mut HashMap<String, Option<Pages>>,
        listed: &LuListed,
        t: &Target,
        treaty: &LuTreaty,
    ) -> Result<Read> {
        let Some(url) = treaty.approval_pdf.as_deref() else {
            return Ok(Read::NoText("no approval act"));
        };
        if !read.contains_key(url) {
            let pages = self.approval_pages(client, url).await?;
            read.insert(url.to_string(), pages);
        }
        let Some(pages) = read.get_mut(url).and_then(Option::as_mut) else {
            return Ok(Read::NoText("no approval act's PDF"));
        };
        let siblings: Vec<&str> = listed
            .values()
            .filter(|l| l.id != treaty.id && l.approval_pdf.as_deref() == Some(url))
            .map(|l| l.title.as_str())
            .collect();
        let mut found = french_text(pages, &treaty.title, &siblings);
        if matches!(found, Ok(None)) && !pages.scans.is_empty() && !pages.read {
            let ocr = ocr.filter(|o| !o.spent() && !self.dry_run);
            self.read_scans(ocr, bucket, url, pages).await?;
            found = french_text(pages, &treaty.title, &siblings);
        }
        let (text, translated) = match found {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(Read::NoText("no French text")),
            Err(unread) => return Ok(Read::Unread(unread)),
        };
        let articles = articles(&text);
        if articles.is_empty() {
            return Ok(Read::NoText("no article"));
        }
        Ok(Read::Doc(
            Box::new(CorpusDoc {
                text_uid: t.text_uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: self.jurisdiction.to_string(),
                title: t.title.clone(),
                title_key: t.title_key.clone(),
                nature: t.nature.clone(),
                translation: match translated {
                    true => "non_officiel",
                    false => "officiel",
                }
                .to_string(),
                source_url: Some(t.url.clone()),
                source_asof: None,
                source_upstream_url: Some(url.to_string()),
                date_texte: treaty.signed.clone(),
                effect_date: None,
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles,
                links: Vec::new(),
            }),
            xxhash_rust::xxh3::xxh3_64(text.as_bytes()),
        ))
    }

    async fn lu_treaties(
        &self,
        client: &LegiluxClient,
        listed: &LuListed,
        targets: &[Target],
        limit: Option<usize>,
        tally: &mut Tally,
    ) -> Result<()> {
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let ocr = match &self.ocr_tenant {
            Some(tenant) => Some(
                Ocr::tenants(&repo, tenant)
                    .await?
                    .ok_or_else(|| anyhow!("no OCR key in the pool for the tenants {tenant:?}"))?,
            ),
            None => None,
        };
        let bucket = crate::config::Settings::from_env()?.archive()?;
        let (mut left, mut rows, mut unread, mut scans) = (0usize, 0usize, 0usize, 0usize);
        let mut no_text: HashMap<&str, usize> = HashMap::new();
        let mut read: HashMap<String, Option<Pages>> = HashMap::new();
        let mut visited: Vec<(String, u64)> = Vec::new();
        for t in targets {
            if self.named_only.contains(&t.text_uid) {
                continue;
            }
            let due = self.visits.get(&t.key).is_none_or(|v| {
                self.relist_before
                    .is_some_and(|before| v.visited_at < before)
            });
            if !due {
                tally.unchanged += 1;
                continue;
            }
            if limit.is_some_and(|l| tally.listed >= l) {
                break;
            }
            if self.left_for_later(&t.key) {
                left += 1;
                continue;
            }
            tally.listed += 1;
            let treaty = listed
                .get(&t.key)
                .ok_or_else(|| anyhow!("{} is not listed", t.key))?;
            let (doc, checksum) = match self
                .lu_treaty(client, ocr.as_ref(), &bucket, &mut read, listed, t, treaty)
                .await
            {
                Ok(Read::Doc(doc, checksum)) => (doc, checksum),
                Ok(Read::NoText(why)) => {
                    tracing::info!(
                        publisher = SOURCE,
                        key = t.key,
                        why,
                        "treaty without a text"
                    );
                    *no_text.entry(why).or_default() += 1;
                    visited.push((t.key.clone(), 0));
                    continue;
                }
                Ok(Read::Unread(pages)) => {
                    tracing::info!(
                        publisher = SOURCE,
                        key = t.key,
                        pages,
                        "treaty in scans left for the OCR"
                    );
                    unread += 1;
                    scans += pages;
                    continue;
                }
                Err(e) => {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "treaty failed");
                    tally.failed.push(t.key.clone());
                    if refused(&e) {
                        break;
                    }
                    continue;
                }
            };
            rows += doc.articles.len();
            tracing::info!(
                publisher = SOURCE,
                key = t.key,
                text_uid = t.text_uid,
                articles = doc.articles.len(),
                translation = doc.translation,
                "treaty read"
            );
            if self.dry_run {
                continue;
            }
            let written = match self.kept.contains(&t.text_uid) {
                true => load_articles(&repo, &doc, self.read_on).await,
                false => {
                    load_doc(&repo, &doc, self.read_on, SOURCE, &mut tally.publie_targets).await
                }
            };
            match written {
                Ok(()) => {
                    tally.written += 1;
                    visited.push((t.key.clone(), checksum));
                }
                Err(e) => {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "followed text failed");
                    tally.failed.push(t.key.clone());
                }
            }
        }
        if let Some(ocr) = &ocr {
            ocr.park_spent(&repo).await?;
        }
        if !self.dry_run {
            repo.put_norm_visits(SOURCE, &visited)
                .await
                .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
            let added = self.add_aliases(targets).await?;
            tracing::info!(publisher = SOURCE, added, "treaty aliases written");
        }
        self.budget_spent(SOURCE, left);
        for (why, treaties) in &no_text {
            tracing::info!(publisher = SOURCE, why, treaties, "treaties without a text");
        }
        tracing::info!(
            publisher = SOURCE,
            read = tally.listed,
            articles = rows,
            unread,
            scans,
            left,
            dry_run = self.dry_run,
            "treaties read"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_french_text_is_cut_after_its_approval_act_up_to_its_testimonium() {
        let pages = [
            "JOURNAL OFFICIEL\nDU GRAND-DUCHÉ DE LUXEMBOURG\nMÉMORIAL A\nN° 131 du 15 décembre 2000\nLoi du 7 décembre 2000 portant approbation de la Convention pour la protection du Rhin, signée à Berne, le 12 avril 1999.\nArticle unique. Est approuvée la Convention pour la protection du Rhin.\nMandons et ordonnons que la présente loi soit insérée au Mémorial.".to_string(),
            "2927\nArticle 1\nThe Parties shall protect the Rhine and the waters of its basin.\nIn witness whereof the undersigned have signed.\nCONVENTION POUR LA PROTECTION DU RHIN\nArticle premier\nDéfinitions\nAux fins de la présente Convention, les Parties et la Commission sont désignées.\nArticle 2\nLa Convention est applicable au Rhin et aux eaux de son bassin.\nEn foi de quoi, les soussignés ont signé la présente Convention.\nFait à Berne".to_string(),
        ];
        let (text, translated) = cut(
            &pages,
            "Convention pour la protection du Rhin, faite à Berne, le 12 avril 1999",
            &[],
        )
        .unwrap();
        assert!(!translated);
        assert!(text.starts_with("Article premier\nDéfinitions"));
        assert!(text.ends_with("aux eaux de son bassin."));
        assert_eq!(articles(&text).len(), 2);
        assert_eq!(
            cut(
                &pages,
                "Accord sur le transport aérien entre le Luxembourg et le Japon",
                &[],
            ),
            None
        );
    }

    #[test]
    fn a_text_without_a_testimonium_ends_where_the_next_language_opens() {
        let pages = [
            "Loi du 11 mars 2020 portant approbation du Protocole entre la République d'Arménie et les États Benelux relatif à la réadmission des personnes.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "PROTOCOLE\nARTICLE 1\nLes Parties échangeront les listes des autorités compétentes dans un délai de trente jours.\nARTICLE 2\nLes Parties désignent les points de passage frontaliers de la réadmission.\nFait à Bruxelles, le 20 juin 2018 en deux versions originales.\nPROTOCOL\nARTICLE 1\nThe Parties shall exchange the lists of the competent authorities within thirty days of the conclusion of this Protocol.\nARTICLE 2\nThe Parties shall designate the border crossing points that will be used for the readmission and transit of the persons.\nDone at Brussels, on 20 June 2018 in two original versions in the Armenian, Dutch, French and English languages.".to_string(),
        ];
        let (text, _) = cut(
            &pages,
            "Protocole entre la République d'Arménie et les États Benelux relatif à la réadmission des personnes, fait à Bruxelles, le 20 juin 2018",
            &[],
        )
        .unwrap();
        assert!(text.starts_with("ARTICLE 1\nLes Parties échangeront"));
        assert!(!text.contains("The Parties"));
        assert_eq!(articles(&text).len(), 2);
    }

    #[test]
    fn the_heading_of_a_version_printed_after_a_text_without_a_testimonium_is_left_out() {
        let pages = [
            "Loi du 11 juillet 2025 portant approbation de l'Accord entre la Mongolie et les États du Benelux relatif à l'exemption de l'obligation de visa.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "ACCORD\nArticle 1\nLes titulaires d'un passeport diplomatique et les titulaires d'un passeport de service sont exemptés de l'obligation de visa sur le territoire des autres Parties.\nArticle 2\nLa Partie qui suspend l'accord en informe les autres Parties et le Dépositaire.\nArticle 3\nLe Dépositaire informe les Parties de cette extension.\nOVEREENKOMST TUSSEN MONGOLIË EN DE BENELUX-STATEN\nPREAMBULE\nMongolië en de Benelux-Staten (die hierna worden aangeduid als de Partijen), verlangende de onderdanen van Mongolië makkelijker toegang te geven;\nKOMEN HIERBIJ het volgende OVEREEN:\nArtikel 1\nDe houders van een diplomatiek paspoort zijn vrijgesteld van de visumplicht.".to_string(),
        ];
        let (text, _) = cut(
            &pages,
            "Accord entre la Mongolie et les États du Benelux relatif à l'exemption de l'obligation de visa, fait à Bruxelles, le 9 janvier 2024",
            &[],
        )
        .unwrap();
        assert!(text.ends_with("Le Dépositaire informe les Parties de cette extension."));
    }

    #[test]
    fn versions_signed_on_one_page_give_the_french_one_not_the_next_instrument() {
        let pages = [
            "Loi du 11 juillet 2025 portant approbation de l'Accord entre la Mongolie et les États du Benelux concernant la réadmission des personnes en séjour irrégulier.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "AGREEMENT\nArticle 1\nThe Parties shall readmit the persons staying without authorisation on the territory of the other Party.\nArticle 2\nThe requested Party shall answer the request within thirty days.".to_string(),
            "ACCORD\nArticle 1\nLes Parties réadmettent les personnes en séjour irrégulier sur le territoire de l'autre Partie.\nArticle 2\nLa Partie requise répond à la demande dans les trente jours.".to_string(),
            "ДЭЭРХИЙГ НОТОЛЖ, төлөөлөгчид энэхүү хэлэлцээрт гарын үсэг зурав.\n*IN WITNESS WHEREOF the representatives of the Parties have signed this Agreement.*\n**EN FOI DE QUOI**, les représentants des Parties ont signé le présent Accord.".to_string(),
            "PROTOCOLE D'APPLICATION\nArticle 1\nLes autorités compétentes sont désignées à l'annexe 1 du présent protocole.\nArticle 2\nLa demande est transmise par écrit aux autorités de la Partie requise.".to_string(),
        ];
        let (text, _) = cut(
            &pages,
            "Accord entre la Mongolie et les États du Benelux concernant la réadmission des personnes en séjour irrégulier, fait à Bruxelles, le 9 janvier 2024",
            &[],
        )
        .unwrap();
        assert!(text.starts_with("Article 1\nLes Parties réadmettent"));
        assert!(text.ends_with("dans les trente jours."));
    }

    #[test]
    fn a_text_without_a_testimonium_ends_where_a_german_or_dutch_version_opens() {
        let pages = [
            "Loi du 14 décembre 2022 portant approbation du Traité concernant la reconnaissance automatique des qualifications de l'enseignement supérieur.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "Article 1er\nLes Parties reconnaissent les qualifications de niveau de l'enseignement supérieur.\nArticle 2\nLe présent Traité est conclu pour une durée indéterminée et les Parties le notifient.".to_string(),
            "Artikel 1\nDie Vertragsparteien erkennen die Abschlüsse der anderen Vertragsparteien an und die Behörden der Staaten arbeiten zusammen.\nArtikel 2\nDas Abkommen tritt am ersten Tag des zweiten Monats in Kraft, und die Staaten notifizieren das.".to_string(),
        ];
        let (text, _) = cut(
            &pages,
            "Traité concernant la reconnaissance automatique des qualifications de l'enseignement supérieur, fait à Bruxelles, le 29 juin 2021",
            &[],
        )
        .unwrap();
        assert!(text.ends_with("les Parties le notifient."));
        assert_eq!(articles(&text).len(), 2);
    }

    #[test]
    fn a_union_agreement_ends_at_its_signature_block_and_its_annex_stands_apart() {
        let pages = [
            "Loi du 31 mars 2025 portant approbation de l'Accord global dans le domaine du transport aérien entre les États membres de l'ASEAN et l'Union européenne.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "ARTICLE 1\nLes parties contractantes accordent les droits prévus par le présent accord.\nARTICLE 2\nAnnexe\nL'annexe du présent accord fait partie intégrante de celui-ci.\nEU/ASEAN/fr 67".to_string(),
            "ANNEXE\nARTICLE A\nTableau des routes\nLes transporteurs aériens de l'Union exploitent les routes vers les points en Indonésie.\nEU/ASEAN/Annexe/fr 12".to_string(),
            "Съставено в Бали, Индонезия на седемнадесети октомври две хиляди двадесет и втора година.\nHecho en Bali, Indonesia, el diecisiete de octubre de dos mil veintidós.\nFait à Bali, Indonésie, le dix-sept octobre deux mille vingt-deux.\nCOMPTE RENDU DES DÉCLARATIONS\nEN FOI DE QUOI, les soussignés ont signé le présent compte rendu.".to_string(),
        ];
        let (text, _) = cut(
            &pages,
            "Accord global dans le domaine du transport aérien entre les États membres de l'ASEAN et l'Union européenne, fait à Bali, le 17 octobre 2022",
            &[],
        )
        .unwrap();
        let articles = articles(&text);
        let nums: Vec<&str> = articles.iter().map(|a| a.num.as_str()).collect();
        assert_eq!(nums, ["1", "2", "Annexe"]);
        let texte = |i: usize| articles[i].texte.as_deref().unwrap();
        assert!(texte(1).ends_with("fait partie intégrante de celui-ci."));
        assert!(texte(2).starts_with("ARTICLE A\nTableau des routes"));
        assert!(!texte(2).contains("Bali"));
    }

    #[test]
    fn an_act_approving_several_treaties_gives_each_only_the_text_naming_its_party() {
        let pages = [
            "Loi du 26 octobre 2019 portant approbation des accords suivants :\nArt. 1er.\nEst approuvé l'Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de la République de Bulgarie relatif à la protection réciproque d'informations classifiées.\nArt. 2.\nEst approuvé l'Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Conseil des Ministres de la République d'Albanie relatif à la protection réciproque d'informations classifiées.\nArt. 3.\nEst approuvé l'Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de Hongrie relatif à la protection réciproque d'informations classifiées.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "ACCORD\nENTRE LE GOUVERNEMENT DU GRAND-DUCHÉ DE LUXEMBOURG\nET LE GOUVERNEMENT DE LA RÉPUBLIQUE DE BULGARIE\nArticle premier\nLes Parties protègent les informations classifiées échangées entre elles.\nEn foi de quoi, les soussignés ont signé le présent Accord.\nFait à Sofia, le 3 mai 2017.\nPour le Gouvernement\nde la République de Bulgarie".to_string(),
            "ACCORD\nENTRE LE GOUVERNEMENT DU GRAND-DUCHÉ DE LUXEMBOURG\nET LE CONSEIL DES MINISTRES DE LA RÉPUBLIQUE D'ALBANIE\nArticle 1\nLes Parties assurent la protection des informations classifiées de l'autre Partie.\nEn foi de quoi, les soussignés ont signé le présent Accord.".to_string(),
        ];
        let titles = [
            "Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de la République de Bulgarie relatif à la protection réciproque d'informations classifiées, fait à Sofia, le 3 mai 2017",
            "Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Conseil des Ministres de la République d'Albanie relatif à la protection réciproque d'informations classifiées, fait à Luxembourg, le 25 juin 2018",
            "Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de Hongrie relatif à la protection réciproque d'informations classifiées, fait à Budapest, le 5 septembre 2018",
        ];
        let text = |i: usize| {
            let siblings: Vec<&str> = (0..3).filter(|&j| j != i).map(|j| titles[j]).collect();
            cut(&pages, titles[i], &siblings).map(|(text, _)| text)
        };
        assert!(text(0).unwrap().contains("échangées entre elles"));
        assert!(text(1).unwrap().contains("de l'autre Partie"));
        assert_eq!(text(2), None);
    }

    #[test]
    fn an_act_printing_other_treaties_gives_the_text_whose_heading_names_its_party() {
        let law = "Loi du 30 juin 2021 portant approbation de l'Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de la République du Rwanda relatif aux services aériens.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.";
        let chile = "ACCORD\nENTRE LE GOUVERNEMENT DU GRAND-DUCHÉ DE LUXEMBOURG\nET LE GOUVERNEMENT DE LA RÉPUBLIQUE DU CHILI\nArticle 1\nLes Parties contractantes accordent les droits prévus par le présent accord.\nEn foi de quoi, les soussignés ont signé le présent Accord.";
        let rwanda = "ACCORD\nENTRE LE GOUVERNEMENT DU GRAND-DUCHÉ DE LUXEMBOURG\nET LE GOUVERNEMENT DE LA RÉPUBLIQUE DU RWANDA\nArticle 1\nChaque Partie contractante désigne les compagnies aériennes qui exploitent les services convenus.\nEn foi de quoi, les soussignés ont signé le présent Accord.";
        let title = "Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de la République du Rwanda relatif aux services aériens, fait à Kigali, le 2 mai 2019";
        let pages = |pages: &[&str]| pages.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let (text, _) = cut(&pages(&[law, chile, rwanda]), title, &[]).unwrap();
        assert!(text.contains("compagnies aériennes"));
        assert_eq!(cut(&pages(&[law, chile]), title, &[]), None);
    }

    #[test]
    fn a_convention_and_the_amendment_approved_with_it_are_told_apart_by_their_own_words() {
        let pages = [
            "Loi du 17 décembre 2021 portant approbation de la Convention entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de l'État du Koweït tendant à éviter les doubles impositions, ainsi que de l'Avenant modifiant la Convention entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de l'État du Koweït tendant à éviter les doubles impositions.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "CONVENTION\nENTRE LE GOUVERNEMENT DU GRAND-DUCHÉ DE LUXEMBOURG\nET LE GOUVERNEMENT DE L'ÉTAT DU KOWEÏT\nArticle 1\nLa présente Convention s'applique aux personnes qui sont des résidents d'un État contractant.\nEn foi de quoi, les soussignés ont signé la présente Convention.".to_string(),
            "AVENANT\nDÉSIREUX de conclure un Avenant modifiant la Convention entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de l'État du Koweït,\nsont convenus de ce qui suit :\nARTICLE 1\nL'article 26 de la Convention est remplacé par le texte suivant et les Parties en conviennent.\nEn foi de quoi, les soussignés ont signé le présent Avenant.".to_string(),
        ];
        let convention = "Convention entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de l'État du Koweït tendant à éviter les doubles impositions, faite à Luxembourg, le 11 décembre 2007";
        let avenant = "Avenant, fait à Luxembourg, le 25 mars 2021, modifiant la Convention entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de l'État du Koweït tendant à éviter les doubles impositions, faite à Luxembourg, le 11 décembre 2007";
        let text = |title, sibling| cut(&pages, title, &[sibling]).unwrap().0;
        assert!(text(convention, avenant).contains("résidents d'un État contractant"));
        assert!(text(avenant, convention).contains("L'article 26 de la Convention"));
    }

    #[test]
    fn a_table_of_contents_is_passed_over() {
        let pages = [
            "Loi du 11 septembre 2024 portant approbation de l'Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de la République du Panama relatif à des services aériens.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Journal officiel.".to_string(),
            "ACCORD RELATIF À DES SERVICES AÉRIENS\nARTICLE 1\nDéfinitions\nARTICLE 2\nOctroi des droits\nARTICLE 3\nDésignation et autorisation\nARTICLE 4\nInscription\nLE GOUVERNEMENT DU GRAND-DUCHÉ DE LUXEMBOURG ET LE GOUVERNEMENT DE LA RÉPUBLIQUE DU PANAMA\nsont convenus des dispositions suivantes :".to_string(),
            "ARTICLE 1\nDéfinitions\nPour l'application du présent Accord, sauf si le contexte exige une interprétation contraire, les termes suivants ont le sens indiqué.\nARTICLE 2\nOctroi des droits\nChaque Partie contractante accorde à l'autre Partie contractante les droits spécifiés dans le présent Accord pour les services aériens.\nEn foi de quoi, les soussignés ont signé le présent Accord.".to_string(),
        ];
        let (text, _) = cut(
            &pages,
            "Accord entre le Gouvernement du Grand-Duché de Luxembourg et le Gouvernement de la République du Panama relatif à des services aériens, fait à Panama, le 6 juin 2022",
            &[],
        )
        .unwrap();
        assert!(text.starts_with("ARTICLE 1\nDéfinitions\nPour l'application"));
        assert_eq!(articles(&text).len(), 2);
    }

    #[test]
    fn a_text_is_read_only_when_no_unread_scan_falls_in_it() {
        let law = "Loi du 7 décembre 2000 portant approbation de la Convention pour la protection du Rhin, signée à Berne, le 12 avril 1999.\nArticle unique.\nMandons et ordonnons que la présente loi soit insérée au Mémorial.";
        let first = "Article premier\nAux fins de la présente Convention, les Parties et la Commission sont désignées.";
        let second = "Article 2\nLa Convention est applicable au Rhin et aux eaux de son bassin.\nEn foi de quoi, les soussignés ont signé la présente Convention.";
        let title = "Convention pour la protection du Rhin, faite à Berne, le 12 avril 1999";
        let pages = |pages: &[&str]| Pages {
            pages: pages.iter().map(|p| p.to_string()).collect(),
            scans: Vec::new(),
            pdf: Arc::new(Vec::new()),
            read: true,
            unread: pages.iter().filter(|p| **p == UNREAD).count(),
        };
        let (text, _) = french_text(&pages(&[law, first, second, UNREAD]), title, &[])
            .unwrap()
            .unwrap();
        assert_eq!(articles(&text).len(), 2);
        assert_eq!(
            french_text(&pages(&[law, first, UNREAD, second]), title, &[]),
            Err(1)
        );
        assert_eq!(
            french_text(
                &pages(&[law, UNREAD]),
                "Accord sur le transport aérien avec le Japon",
                &[]
            ),
            Err(1)
        );
    }
}
