//! Luxembourg's acts Legilux holds only in a Mémorial issue, each cut from its issue's text.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use futures::StreamExt;
use lj_bucket::{key, Bucket};
use lj_sources::legilux::{IssueAct, LegiluxClient, LegiluxWork};
use lj_store::repository::DecisionRepository;
use regex::Regex;
use serde_json::Value;

use super::super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc};
use super::legilux::{individual, nature};
use super::sgg_bj::article;
use super::{refused, Run, Tally, LUXEMBOURG};
use crate::ocr::{self, Ocr};

pub(super) const SOURCE: &str = "legilux-memorial";
/// Issues read at once, one for each of the three `Ocr` accounts.
const READERS: usize = 3;
/// A year in a title: an act names its date, a notice (« Santé - Pharmaciens. ») does not.
static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b1[789]\d\d\b|\b20\d\d\b").unwrap());
/// A page-sized picture, in pixels a side.
const SCAN_SIDE: u32 = 1000;

pub(super) struct Work {
    key: String,
    title: String,
    kind: String,
    adopted: Option<String>,
}

/// The works with no file but their issue's, the individual measures left out.
pub(super) fn works(all: Vec<LegiluxWork>, selected: &dyn Fn(&str) -> bool) -> Vec<Work> {
    all.into_iter()
        .filter(|w| {
            w.states.is_empty()
                && selected(&w.key)
                && YEAR.is_match(&w.title)
                && !individual(&w.title)
                && !LUXEMBOURG
                    .iter()
                    .any(|f| f.text_uid == format!("LU/{}", w.key))
        })
        .map(|w| Work {
            key: w.key,
            title: w.title,
            kind: w.kind,
            adopted: w.adopted.map(|d| d.to_string()),
        })
        .collect()
}

enum Read {
    Pages {
        pages: Vec<String>,
        by_ocr: bool,
        read: usize,
    },
    /// The portal serves no PDF for the issue.
    Gone,
    /// A scan with no answer kept, and no OCR to read it: left to a later run.
    Unread,
}

/// An OCR'd page's text under its printed number, which the OCR lifts out of the page with the
/// running head it is printed in.
fn page_text(page: &Value) -> String {
    let number = page["header"]
        .as_str()
        .into_iter()
        .flat_map(str::lines)
        .find(|l| lj_parse::memorial_page_number(l).is_some());
    match number {
        Some(number) => format!("{number}\n{}", ocr::markdown(page)),
        None => ocr::markdown(page),
    }
}

fn checksum(act: &IssueAct) -> u64 {
    xxhash_rust::xxh3::xxh3_64(format!("{}{}{}", act.issue, act.hid, act.title).as_bytes())
}

fn scanned(pdf: &[u8]) -> Result<bool> {
    let count = lj_sources::pdf::page_count(pdf)?;
    let pictured: HashSet<u32> = lj_sources::pdf::pdfimages_list(pdf)?
        .lines()
        .skip(2)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let side = |i: usize| f.get(i).and_then(|v| v.parse::<u32>().ok());
            (side(3)? >= SCAN_SIDE && side(4)? >= SCAN_SIDE).then(|| f[0].parse().ok())?
        })
        .collect();
    Ok(pictured.len() * 2 > count as usize)
}

fn doc(work: &Work, issue: &str, text: &str, by_ocr: bool) -> Result<CorpusDoc> {
    let text = match by_ocr {
        true => lj_parse::clean_ocr_markdown(text),
        false => text.to_string(),
    };
    let numbered: Vec<CorpusArticle> = lj_parse::journal_text_articles(&text)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    let articles = match numbered.is_empty() {
        true => vec![article(
            String::new(),
            Some("body".to_string()),
            &lj_parse::journal_text_body(&text),
            None,
        )],
        false => numbered,
    };
    let path = match work.key.starts_with("adm/") {
        true => format!("{}/jo", work.key),
        false => format!("leg/{}/jo", work.key),
    };
    Ok(CorpusDoc {
        text_uid: format!("LU/{}", work.key),
        source: SOURCE.to_string(),
        jurisdiction: "LU".to_string(),
        title: match work.title.contains("Luxembourg") {
            true => work.title.clone(),
            false => format!("{} (Luxembourg)", work.title),
        },
        title_key: None,
        nature: nature(&work.kind, &work.key).to_string(),
        translation: "officiel".to_string(),
        source_url: Some(format!("https://legilux.public.lu/eli/etat/{path}")),
        source_asof: None,
        source_upstream_url: Some(lj_sources::legilux::issue_pdf_url(issue)?),
        date_texte: work.adopted.clone(),
        effect_date: work.adopted.clone(),
        detect_abrogation: false,
        num_prefix_agnostic: false,
        articles,
        links: Vec::new(),
    })
}

impl Run<'_> {
    /// Reads the works `asked` names, else those this lane never visited.
    pub(super) async fn memorial_lane(
        &self,
        client: &LegiluxClient,
        works: &[Work],
        asked: bool,
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self.memorial(client, works, asked, limit, &mut tally).await {
            tracing::error!(publisher = self.source, error = %e, "Mémorial run stopped");
            tally.failed.push(SOURCE.to_string());
        }
        tally
    }

    /// The issue's pages: the OCR's answer kept, else pdftotext's when it was born digital, else
    /// the OCR's reading now. Its PDF is put in the bucket, and the copy in the cache deleted.
    async fn memorial_read(
        &self,
        client: &LegiluxClient,
        ocr: Option<&Ocr>,
        bucket: &Bucket,
        issue: &str,
    ) -> Result<Read> {
        let name = lj_sources::legilux::issue_pdf_name(issue)?;
        let file = format!("legilux/{name}");
        let answer = key::ocr(file.trim_end_matches(".pdf"));
        if let Some(pages) = ocr::kept::<Vec<Value>>(bucket, &answer).await? {
            return Ok(Read::Pages {
                pages: pages.iter().map(page_text).collect(),
                by_ocr: true,
                read: 0,
            });
        }
        let pdf = match bucket.get(&file).await? {
            Some(pdf) => pdf.to_vec(),
            None => {
                let local = self.cache.join("legilux").join(format!("{name}.zst"));
                let pdf = match local.exists() {
                    true => Some(zstd::decode_all(std::fs::File::open(&local)?)?),
                    false => client.issue_pdf(issue).await?,
                };
                let Some(pdf) = pdf.filter(|p| p.starts_with(b"%PDF")) else {
                    return Ok(Read::Gone);
                };
                bucket.put(&file, pdf.clone()).await?;
                if local.exists() {
                    std::fs::remove_file(&local)?;
                }
                pdf
            }
        };
        let bytes = std::sync::Arc::new(pdf);
        let probe = bytes.clone();
        if !tokio::task::spawn_blocking(move || scanned(&probe))
            .await
            .map_err(|e| anyhow!("scan probe task: {e}"))??
        {
            let text =
                tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_extract(&bytes))
                    .await
                    .map_err(|e| anyhow!("pdftotext task: {e}"))??;
            return Ok(Read::Pages {
                pages: text.split('\x0c').map(str::to_string).collect(),
                by_ocr: false,
                read: 0,
            });
        }
        let Some(ocr) = ocr.filter(|o| !o.spent()) else {
            return Ok(Read::Unread);
        };
        let reading = ocr.document_kept(bucket, &answer, &bytes, &name).await?;
        // A refused page is missing from the reading, and every page after it would shift.
        if !reading.refused.is_empty() {
            return Ok(Read::Unread);
        }
        Ok(Read::Pages {
            pages: reading.pages.iter().map(page_text).collect(),
            by_ocr: true,
            read: reading.pages.len(),
        })
    }

    async fn memorial(
        &self,
        client: &LegiluxClient,
        works: &[Work],
        asked: bool,
        limit: Option<usize>,
        tally: &mut Tally,
    ) -> Result<()> {
        let mut to_read: Vec<&Work> = works
            .iter()
            .filter(|w| {
                asked
                    || self.visits.get(&w.key).is_none_or(|v| {
                        self.relist_before
                            .is_some_and(|before| v.visited_at < before)
                    })
            })
            .collect();
        tally.unchanged = works.len() - to_read.len();
        if let Some(limit) = limit {
            to_read.truncate(limit);
        }
        let keys: Vec<String> = to_read.iter().map(|w| w.key.clone()).collect();
        let listed = client.issue_acts(&keys).await?;
        let wanted: HashMap<&str, &Work> = to_read.iter().map(|w| (w.key.as_str(), *w)).collect();
        let mut issues: BTreeMap<&str, Vec<&IssueAct>> = BTreeMap::new();
        for act in &listed {
            issues.entry(act.issue.as_str()).or_default().push(act);
        }
        issues.retain(|_, acts| acts.iter().any(|a| wanted.contains_key(a.key.as_str())));
        let in_issue: HashSet<&str> = listed.iter().map(|a| a.key.as_str()).collect();
        tracing::info!(
            publisher = self.source,
            works = works.len(),
            unchanged = tally.unchanged,
            to_read = to_read.len(),
            issues = issues.len(),
            no_issue = to_read
                .iter()
                .filter(|w| !in_issue.contains(w.key.as_str()))
                .count(),
            "Mémorial issues listed"
        );
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let ocr =
            match &self.ocr_tenant {
                Some(tenant) => Some(Ocr::tenants(&repo, tenant).await?.ok_or_else(|| {
                    anyhow!("no Vibe key in the pool for the tenants {tenant:?}")
                })?),
                None => None,
            };
        let bucket = crate::config::Settings::from_env()?.bucket()?;
        let mut reads = futures::stream::iter(issues)
            .map(|(issue, acts)| {
                let (ocr, bucket) = (ocr.as_ref(), &bucket);
                async move {
                    let read = self.memorial_read(client, ocr, bucket, issue).await;
                    (issue, acts, read)
                }
            })
            .buffer_unordered(READERS);
        let (mut pages_read, mut left, mut uncut, mut articles) = (0usize, 0usize, 0usize, 0usize);
        let mut visited: Vec<(String, u64)> = Vec::new();
        while let Some((issue, mut acts, read)) = reads.next().await {
            let (pages, by_ocr) = match read {
                Ok(Read::Pages {
                    pages,
                    by_ocr,
                    read,
                }) => {
                    pages_read += read;
                    (pages, by_ocr)
                }
                Ok(Read::Unread) => {
                    left += 1;
                    continue;
                }
                Ok(Read::Gone) => {
                    tracing::warn!(
                        publisher = self.source,
                        issue,
                        "the portal serves no PDF for a Mémorial issue"
                    );
                    visited.extend(
                        acts.iter()
                            .filter(|a| wanted.contains_key(a.key.as_str()))
                            .map(|a| (a.key.clone(), checksum(a))),
                    );
                    continue;
                }
                Err(e) => {
                    tracing::error!(publisher = self.source, issue, error = %e, "Mémorial issue failed");
                    tally.failed.push(issue.to_string());
                    if refused(&e) {
                        break;
                    }
                    continue;
                }
            };
            acts.sort_by_key(|a| a.page());
            let heads: Vec<lj_parse::MemorialAct> = acts
                .iter()
                .map(|a| lj_parse::MemorialAct {
                    page: a.page().map_or(0, |(page, _)| page),
                    title: &a.title,
                })
                .collect();
            let cut = lj_parse::memorial_acts(&pages, &heads);
            for (act, text) in acts.iter().zip(cut) {
                let Some(work) = wanted.get(act.key.as_str()) else {
                    continue;
                };
                tally.listed += 1;
                let visit = (work.key.clone(), checksum(act));
                let Some(text) = text else {
                    uncut += 1;
                    tracing::warn!(
                        publisher = self.source,
                        key = work.key,
                        issue,
                        hid = act.hid,
                        "no heading of a Mémorial act found in its issue, not written"
                    );
                    visited.push(visit);
                    continue;
                };
                let doc = doc(work, issue, &text, by_ocr)?;
                articles += doc.articles.len();
                tracing::info!(
                    publisher = self.source,
                    key = work.key,
                    hid = act.hid,
                    articles = doc.articles.len(),
                    chars = text.len(),
                    by_ocr,
                    "Mémorial act read"
                );
                if self.dry_run {
                    continue;
                }
                match load_doc(
                    &repo,
                    &doc,
                    self.read_on,
                    self.source,
                    &mut tally.publie_targets,
                )
                .await
                {
                    Ok(_) => {
                        tally.written += 1;
                        visited.push(visit);
                    }
                    Err(e) => {
                        tracing::error!(publisher = self.source, key = work.key, error = %e, "followed text failed");
                        tally.failed.push(work.key.clone());
                    }
                }
                if visited.len() >= 100 {
                    repo.put_norm_visits(self.source, &visited)
                        .await
                        .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
                    visited.clear();
                }
            }
        }
        drop(reads);
        if !self.dry_run {
            repo.put_norm_visits(self.source, &visited)
                .await
                .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
        }
        self.budget_spent(self.jurisdiction, left);
        if let Some(ocr) = &ocr {
            ocr.park_spent(&repo).await?;
        }
        tracing::info!(
            publisher = self.source,
            read = tally.listed,
            uncut,
            articles,
            pages = pages_read,
            left,
            dry_run = self.dry_run,
            "Mémorial acts read"
        );
        Ok(())
    }
}
