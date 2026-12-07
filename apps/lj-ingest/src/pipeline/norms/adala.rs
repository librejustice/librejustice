//! Morocco's texts as the Adala portal holds them: one version each, the consolidation its PDF
//! names, its French text and its Arabic one.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use chrono::Datelike;
use lj_bucket::Bucket;
use lj_norm::text_aliases::{self, TextAlias};
use lj_parse::{AdalaFile, AdalaIdentity, ConsolidatedArticle};
use lj_sources::adala::AdalaClient;
use lj_store::repository::{ArticleLanguageWrite, DecisionRepository};
use regex::Regex;
use serde_json::Value;

use super::super::legal_corpus::{load_doc, write_aliases, CorpusArticle, CorpusDoc};
use super::{refused, Run, Tally};

pub(super) const SOURCE: &str = "adala";
/// Where an Arabic file whose text layer garbles its figures is kept with its OCR answer,
/// `sources/ma/adala-ar-<id>.pdf` beside `sources/ma/adala-ar-<id>.ocr.json.zst`.
const OCR_KEPT: &str = "sources/ma/adala-ar-";
/// Fewer characters a page than this, and a PDF is a scan.
const NATIVE_CHARS_PER_PAGE: usize = 200;
/// A Gregorian day in brackets, `(3 février 2004)` or `(4-4-2019)`.
static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\(\s*(?:(1er|\d{1,2})\s+(\p{L}+)\s+(\d{4})|(\d{1,2})-(\d{1,2})-(\d{4}))\s*\)")
        .unwrap()
});

fn uid(identity: &AdalaIdentity) -> String {
    match &identity.number {
        Some(n) => format!("MA/{}-{}", identity.code, lj_parse::journal_number_key(n)),
        None => format!("MA/{}", identity.code),
    }
}

/// A convention takes its own kind as its nature, whatever the act that publishes it.
fn nature(f: &AdalaFile, identity: &AdalaIdentity) -> &'static str {
    match f.convention {
        true => lj_parse::adala_convention_nature(&f.name),
        false => identity.nature,
    }
}

fn checksum(f: &AdalaFile) -> u64 {
    xxhash_rust::xxh3::xxh3_64(format!("{}|{}|{:?}", f.name, f.path, f.updated).as_bytes())
}

/// The Gregorian day a Moroccan act gives after its Hegirian one, `(24 mai 2022)`.
fn days(s: &str) -> impl Iterator<Item = String> + '_ {
    DAY.captures_iter(s).filter_map(|c| {
        let day = match c.get(1) {
            Some(d) => format!("{} {} {}", d.as_str(), &c[2], &c[3]),
            None => format!("{}-{:0>2}-{:0>2}", &c[6], &c[5], &c[4]),
        };
        lj_core::dates::parse_date_fr(&day).map(|d| d.to_string())
    })
}

fn article(
    num: String,
    num_key: Option<String>,
    texte: &str,
    path: Option<String>,
) -> CorpusArticle {
    CorpusArticle {
        num,
        num_key,
        texte: Some(lj_core::normalizer::normalize_chars(texte)),
        texte_original: None,
        lang_original: None,
        translation: None,
        nota: None,
        versions: None,
        title_path: path,
    }
}

fn articles(parsed: Vec<ConsolidatedArticle>, body: impl FnOnce() -> String) -> Vec<CorpusArticle> {
    match parsed.is_empty() {
        false => parsed
            .into_iter()
            .map(|a| article(a.num, None, &a.texte, a.title_path))
            .collect(),
        true => vec![article(
            String::new(),
            Some("body".to_string()),
            &body(),
            None,
        )],
    }
}

/// An Arabic file's act, its text in Arabic and its days read as a French file's are.
fn arabic_doc(
    f: &AdalaFile,
    identity: &AdalaIdentity,
    url: &str,
    text: &str,
    until: i32,
) -> CorpusDoc {
    let head: String = text.chars().take(1500).collect();
    let (law, signed) = match lj_parse::adala_arabic_promulgation(text) {
        Some((at, signed)) => (&text[at..], Some(signed)),
        None => (text, None),
    };
    let date_texte = lj_parse::adala_signed_on(
        identity,
        until,
        lj_parse::adala_own_line(text, identity)
            .into_iter()
            .chain(lj_parse::adala_arabic_signature(text))
            .flat_map(|s| lj_parse::adala_arabic_days(s, until)),
    )
    .or_else(|| {
        lj_parse::adala_dated(
            identity,
            until,
            lj_parse::adala_arabic_days(&f.name, until)
                .chain(
                    signed
                        .into_iter()
                        .flat_map(|s| lj_parse::adala_arabic_days(s, until)),
                )
                .chain(lj_parse::adala_arabic_days(&head, until)),
        )
    });
    CorpusDoc {
        text_uid: uid(identity),
        source: SOURCE.to_string(),
        jurisdiction: "MA".to_string(),
        title: f.name.clone(),
        title_key: None,
        nature: nature(f, identity).to_string(),
        translation: "officiel".to_string(),
        source_url: Some(url.to_string()),
        source_asof: None,
        source_upstream_url: None,
        effect_date: lj_parse::adala_arabic_consolidated(text, until)
            .or_else(|| date_texte.clone())
            .or_else(|| {
                lj_parse::adala_signed_on(
                    identity,
                    until,
                    lj_parse::adala_published(text)
                        .into_iter()
                        .flat_map(|s| lj_parse::adala_arabic_days(s, until)),
                )
            }),
        date_texte,
        detect_abrogation: false,
        num_prefix_agnostic: false,
        articles: articles(lj_parse::adala_arabic_articles(law), || {
            lj_parse::adala_arabic_body(law)
        }),
        links: Vec::new(),
    }
}

/// What a visit adds for a text the OCR read, so a file read again by the OCR is written again.
fn read_by(ocr: bool) -> &'static str {
    match ocr {
        true => "ocr",
        false => "",
    }
}

/// The ids of the Arabic files whose OCR answer the bucket keeps.
async fn ocr_kept(bucket: &Bucket) -> Result<HashSet<u64>> {
    Ok(bucket
        .keys(OCR_KEPT)
        .await?
        .iter()
        .filter_map(|k| {
            k.strip_prefix(OCR_KEPT)?
                .strip_suffix(".ocr.json.zst")?
                .parse()
                .ok()
        })
        .collect())
}

/// A file's text read from the OCR answer the bucket keeps, in place of its text layer.
async fn ocr_text(bucket: &Bucket, id: u64) -> Result<String> {
    let answer = lj_bucket::key::ocr(&format!("{OCR_KEPT}{id}"));
    let pages = crate::ocr::kept::<Vec<Value>>(bucket, &answer)
        .await?
        .ok_or_else(|| anyhow!("{answer}: not in the bucket"))?;
    Ok(lj_parse::adala_arabic_text(&lj_parse::clean_ocr_markdown(
        &crate::ocr::text(&pages),
    )))
}

/// A file's text cached under its checksum, the first line the checksum; an empty text is a scan.
fn cached(cache: &Path, f: &AdalaFile) -> Result<Option<String>> {
    match std::fs::read(cache.join(format!("{}.txt.zst", f.id))) {
        Ok(bytes) => {
            let text = String::from_utf8(zstd::decode_all(&bytes[..])?)?;
            let (head, body) = text.split_once('\n').unwrap_or((&text, ""));
            Ok((head == format!("{:016x}", checksum(f))).then(|| body.to_string()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn cache(cache: &Path, f: &AdalaFile, text: &str) -> Result<()> {
    std::fs::create_dir_all(cache)?;
    let path = cache.join(format!("{}.txt.zst", f.id));
    let partial = path.with_extension("partial");
    let content = format!("{:016x}\n{text}", checksum(f));
    std::fs::write(&partial, zstd::encode_all(content.as_bytes(), 3)?)?;
    std::fs::rename(&partial, &path)?;
    Ok(())
}

fn doc(f: &AdalaFile, identity: &AdalaIdentity, url: &str, text: &str, until: i32) -> CorpusDoc {
    let head: String = text.chars().take(1500).collect();
    let (law, signed) = match lj_parse::adala_promulgation(text) {
        Some((at, signed)) => (&text[at..], Some(signed)),
        None => (text, None),
    };
    let articles = articles(lj_parse::journal_text_articles(law), || {
        lj_parse::journal_text_body(law)
    });
    let date_texte = lj_parse::adala_signed_on(
        identity,
        until,
        lj_parse::adala_own_line(text, identity)
            .into_iter()
            .chain(lj_parse::adala_signature(text))
            .flat_map(days),
    )
    .or_else(|| {
        lj_parse::adala_dated(
            identity,
            until,
            days(&f.name)
                .chain(signed.into_iter().flat_map(days))
                .chain(days(&head)),
        )
    })
    .or_else(|| lj_parse::adala_named_day(&f.name).map(str::to_string));
    CorpusDoc {
        text_uid: uid(identity),
        source: SOURCE.to_string(),
        jurisdiction: "MA".to_string(),
        title: f.name.clone(),
        title_key: None,
        nature: nature(f, identity).to_string(),
        translation: "officiel".to_string(),
        source_url: Some(url.to_string()),
        source_asof: None,
        source_upstream_url: None,
        effect_date: lj_parse::adala_consolidated(text)
            .or_else(|| date_texte.clone())
            .or_else(|| {
                lj_parse::adala_signed_on(
                    identity,
                    until,
                    lj_parse::adala_published(text).into_iter().flat_map(days),
                )
            }),
        date_texte,
        detect_abrogation: false,
        num_prefix_agnostic: false,
        articles,
        links: Vec::new(),
    }
}

/// The Arabic text of each version in force of a text the base holds, matched on its article.
fn hang(
    versions: &[(i64, String, Option<chrono::NaiveDate>)],
    articles: &[CorpusArticle],
    checksum: u64,
) -> Vec<ArticleLanguageWrite> {
    let keyed: HashMap<String, &CorpusArticle> = articles
        .iter()
        .map(|a| (lj_norm::article_key::identity_key(&a.num), a))
        .collect();
    let mut rows: Vec<ArticleLanguageWrite> = versions
        .iter()
        .filter(|(_, _, fin)| fin.is_none())
        .filter_map(|(id, num, _)| {
            let a = keyed.get(&lj_norm::article_key::identity_key(num))?;
            Some(ArticleLanguageWrite {
                article_id: *id,
                text_status: "official".to_string(),
                texte: a.texte.clone()?,
                title_path: a.title_path.clone(),
                content_checksum: i64::from_ne_bytes(checksum.to_ne_bytes()),
            })
        })
        .collect();
    rows.sort_by_key(|r| r.article_id);
    rows
}

impl Run<'_> {
    pub(super) async fn adala_lane(
        &self,
        client: &AdalaClient,
        only: &[u64],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self.adala(client, only, limit, &mut tally).await {
            tracing::error!(publisher = self.source, error = %e, "Adala run stopped");
            tally.failed.push("adala".to_string());
        }
        if let Err(e) = self.adala_arabic(client, only, limit, &mut tally).await {
            tracing::error!(publisher = self.source, error = %e, "Adala Arabic run stopped");
            tally.failed.push("adala-ar".to_string());
        }
        tally
    }

    /// Reads Adala's Arabic files: an act the base holds in French takes the Arabic text of each
    /// of its articles in force, an act it does not hold is written in Arabic, and so is a
    /// convention whose French holds one article at most, the act publishing or approving it,
    /// when its Arabic holds more. A file's text is kept in the cache, so an act is hung again
    /// without a request when its French changes.
    async fn adala_arabic(
        &self,
        client: &AdalaClient,
        only: &[u64],
        limit: Option<usize>,
        tally: &mut Tally,
    ) -> Result<()> {
        let mut files = client.files("AR").await?;
        files.sort_by_key(|f| std::cmp::Reverse(f.id));
        if !only.is_empty() {
            files.retain(|f| only.contains(&f.id));
        }
        let visited_as = |item: &str, visit: u64| {
            only.is_empty()
                && self
                    .visits
                    .get(item)
                    .is_some_and(|v| v.content_checksum == visit)
        };
        if let Some(limit) = limit {
            files.truncate(limit);
        }
        let cache_dir = self.cache.join("adala").join("ar");
        let bucket = crate::config::Settings::from_env()?.archive()?;
        let read_by_ocr = ocr_kept(&bucket).await?;
        let (mut scans, mut repealed, mut unkeyed, mut twice) = (0, 0, 0, 0);
        let (mut left, mut fetched, mut ocr) = (0, 0, 0);
        let mut acts: HashMap<String, (&AdalaFile, AdalaIdentity, CorpusDoc, bool)> =
            HashMap::new();
        for f in &files {
            let by_ocr = read_by_ocr.contains(&f.id);
            let text = match by_ocr {
                true => {
                    ocr += 1;
                    ocr_text(&bucket, f.id).await?
                }
                false => match cached(&cache_dir, f)? {
                    Some(text) => text,
                    None if self
                        .deadline
                        .is_some_and(|d| std::time::Instant::now() >= d) =>
                    {
                        left += 1;
                        continue;
                    }
                    None => {
                        let url = AdalaClient::pdf_url(&f.path);
                        let bytes = match client.pdf(&url).await {
                            Ok(bytes) => bytes,
                            Err(e) => {
                                let e = anyhow!("{url}: {e}");
                                tracing::error!(publisher = self.source, id = f.id, error = %e, "followed text failed");
                                tally.failed.push(format!("ar:{}", f.id));
                                if refused(&e) {
                                    break;
                                }
                                continue;
                            }
                        };
                        fetched += 1;
                        let laid = lj_sources::pdf::page_count(&bytes)
                            .and_then(|pages| Ok((pages, lj_sources::rtl::rtl_text(&bytes)?)));
                        let text = match laid {
                            Ok((pages, text)) => {
                                let text = lj_parse::adala_arabic_text(&text);
                                let chars: usize = text.split_whitespace().map(str::len).sum();
                                match chars < NATIVE_CHARS_PER_PAGE * pages.max(1) as usize {
                                    true => String::new(),
                                    false => text,
                                }
                            }
                            Err(e) => {
                                tracing::warn!(publisher = self.source, id = f.id, url, error = %e, "unreadable PDF kept as a scan");
                                String::new()
                            }
                        };
                        cache(&cache_dir, f, &text)?;
                        text
                    }
                },
            };
            if text.is_empty() {
                scans += 1;
                continue;
            }
            if lj_parse::adala_arabic_repealed(&f.name) {
                repealed += 1;
                continue;
            }
            let Some(identity) =
                lj_parse::adala_arabic_identity(&f.name, &f.path, &text, self.read_on.year())
            else {
                tracing::warn!(
                    publisher = self.source,
                    id = f.id,
                    name = f.name,
                    "file names no act"
                );
                unkeyed += 1;
                continue;
            };
            let doc = arabic_doc(
                f,
                &identity,
                &AdalaClient::pdf_url(&f.path),
                &text,
                self.read_on.year(),
            );
            if let Some((_, _, held, _)) = acts.get(&doc.text_uid) {
                twice += 1;
                if held.articles.len() >= doc.articles.len() {
                    continue;
                }
            }
            acts.insert(doc.text_uid.clone(), (f, identity, doc, by_ocr));
        }
        tracing::info!(
            publisher = self.source,
            listed = files.len(),
            fetched,
            ocr,
            acts = acts.len(),
            "Adala Arabic files read"
        );
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let (mut hung, mut written, mut replaced, mut articles_hung) = (0usize, 0, 0, 0);
        let mut undated = 0;
        let mut visited: Vec<(String, u64)> = Vec::new();
        let mut titles: Vec<(&str, String)> = Vec::new();
        for (key, (f, identity, doc, by_ocr)) in &acts {
            let languages = repo
                .texte_languages(key)
                .await
                .map_err(|e| anyhow!("texte_languages {key}: {e}"))?;
            let french = languages.iter().any(|l| l != "ar");
            if !french && doc.date_texte.is_none() && doc.effect_date.is_none() {
                tracing::info!(
                    publisher = self.source,
                    id = f.id,
                    key = key.as_str(),
                    "no day dates this act"
                );
                undated += 1;
                continue;
            }
            let item = format!("ar:{key}");
            let load = async {
                let versions = match french {
                    true => repo
                        .article_version_ends(key)
                        .await
                        .map_err(|e| anyhow!("article_version_ends {key}: {e}"))?,
                    false => Vec::new(),
                };
                let in_force = versions.iter().filter(|v| v.2.is_none()).count();
                let replaces = french && f.convention && in_force <= 1 && doc.articles.len() > 1;
                if french && !replaces {
                    titles.push((key, f.name.split_whitespace().collect::<Vec<_>>().join(" ")));
                    let rows = hang(&versions, &doc.articles, checksum(f));
                    let ids: Vec<i64> = rows.iter().map(|r| r.article_id).collect();
                    let visit = xxhash_rust::xxh3::xxh3_64(
                        format!("{}{key}{ids:?}{}", checksum(f), read_by(*by_ocr)).as_bytes(),
                    );
                    if visited_as(&item, visit) {
                        return anyhow::Ok(None);
                    }
                    if self.dry_run {
                        tracing::info!(
                            publisher = self.source,
                            id = f.id,
                            key = key.as_str(),
                            articles = doc.articles.len(),
                            in_force,
                            hung = rows.len(),
                            "Adala Arabic text hung"
                        );
                    } else {
                        repo.replace_language_texts(key, "ar", &rows)
                            .await
                            .map_err(|e| anyhow!("replace_language_texts {key}: {e}"))?;
                    }
                    return anyhow::Ok(Some((visit, Some(rows.len()))));
                }
                let visit = xxhash_rust::xxh3::xxh3_64(
                    format!("{}{key}texte{}", checksum(f), read_by(*by_ocr)).as_bytes(),
                );
                if !replaces && visited_as(&item, visit) {
                    return anyhow::Ok(None);
                }
                replaced += usize::from(replaces);
                if self.dry_run {
                    tracing::info!(publisher = self.source, id = f.id, key = key.as_str(), nature = doc.nature, articles = doc.articles.len(), effect = ?doc.effect_date, replaces, "Adala Arabic text read");
                } else {
                    load_doc(
                        &repo,
                        doc,
                        self.read_on,
                        self.source,
                        &mut tally.publie_targets,
                    )
                    .await?;
                    repo.set_texte_language(key, "ar")
                        .await
                        .map_err(|e| anyhow!("set_texte_language {key}: {e}"))?;
                    let aliases = [
                        text_aliases::of(key),
                        identity
                            .number
                            .iter()
                            .map(|n| TextAlias::number(n))
                            .collect(),
                    ]
                    .concat();
                    write_aliases(&repo, key, &aliases).await?;
                }
                anyhow::Ok(Some((visit, None)))
            };
            match load.await {
                Ok(None) => tally.unchanged += 1,
                Ok(Some((visit, n))) => {
                    match n {
                        Some(n) => {
                            hung += 1;
                            articles_hung += n;
                        }
                        None => written += 1,
                    }
                    tally.written += 1;
                    visited.push((item, visit));
                }
                Err(e) => {
                    tracing::error!(publisher = self.source, key = key.as_str(), error = %e, "followed text failed");
                    tally.failed.push(item);
                }
            }
            if visited.len() >= 100 && !self.dry_run {
                repo.put_norm_visits(self.source, &visited)
                    .await
                    .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
                visited.clear();
            }
        }
        // Set again at every run: the French pass rewrites the names of an act it reloads.
        let titled = match self.dry_run {
            true => 0,
            false => {
                repo.put_norm_visits(self.source, &visited)
                    .await
                    .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
                let titles: Vec<(&str, &str)> =
                    titles.iter().map(|(k, t)| (*k, t.as_str())).collect();
                repo.put_language_titles("ar", &titles)
                    .await
                    .map_err(|e| anyhow!("put_language_titles: {e}"))?
            }
        };
        self.budget_spent("adala-ar", left);
        tracing::info!(
            publisher = self.source,
            hung,
            titled,
            articles_hung,
            written,
            replaced,
            scans,
            repealed,
            unkeyed,
            twice,
            undated,
            "Adala Arabic acts"
        );
        Ok(())
    }

    async fn adala(
        &self,
        client: &AdalaClient,
        only: &[u64],
        limit: Option<usize>,
        tally: &mut Tally,
    ) -> Result<()> {
        let mut files = client.files("FR").await?;
        files.sort_by_key(|f| std::cmp::Reverse(f.id));
        let listed = files.len();
        files.retain(|f| {
            if !only.is_empty() {
                return only.contains(&f.id);
            }
            let unchanged = self
                .visits
                .get(&f.id.to_string())
                .is_some_and(|v| v.content_checksum == checksum(f));
            tally.unchanged += usize::from(unchanged);
            !unchanged
        });
        if let Some(limit) = limit {
            files.truncate(limit);
        }
        tracing::info!(
            publisher = self.source,
            listed,
            to_read = files.len(),
            "Adala files listed"
        );
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let (mut scans, mut unkeyed, mut twice, mut undated) = (0usize, 0usize, 0usize, 0usize);
        let mut written: HashMap<String, u64> = HashMap::new();
        let mut visited: Vec<(String, u64)> = Vec::new();
        let mut left = 0usize;
        for f in &files {
            if self.left_for_later(&f.id.to_string()) {
                left += 1;
                continue;
            }
            tally.listed += 1;
            let url = AdalaClient::pdf_url(&f.path);
            let read = async {
                let bytes = client.pdf(&url).await?;
                let pages =
                    lj_sources::pdf::page_count(&bytes).map_err(|e| anyhow!("{url}: {e}"))?;
                let text = lj_sources::pdf::pdftotext_extract(&bytes)
                    .map_err(|e| anyhow!("{url}: {e}"))?;
                anyhow::Ok((pages, lj_parse::adala_french_text(&text)))
            };
            let (pages, text) = match read.await {
                Ok(read) => read,
                Err(e) => {
                    tracing::error!(publisher = self.source, id = f.id, error = %e, "followed text failed");
                    tally.failed.push(f.id.to_string());
                    if refused(&e) {
                        break;
                    }
                    continue;
                }
            };
            let visit = (f.id.to_string(), checksum(f));
            let chars: usize = text.split_whitespace().map(str::len).sum();
            if chars < NATIVE_CHARS_PER_PAGE * pages.max(1) as usize {
                scans += 1;
                visited.push(visit);
                continue;
            }
            let Some(identity) = lj_parse::adala_identity(&f.name, &f.path, &text) else {
                tracing::warn!(
                    publisher = self.source,
                    id = f.id,
                    name = f.name,
                    "file names no act"
                );
                unkeyed += 1;
                visited.push(visit);
                continue;
            };
            let doc = doc(f, &identity, &url, &text, self.read_on.year());
            if doc.date_texte.is_none() && doc.effect_date.is_none() {
                tracing::info!(
                    publisher = self.source,
                    id = f.id,
                    key = doc.text_uid,
                    "no day dates this act"
                );
                undated += 1;
                visited.push(visit);
                continue;
            }
            if let Some(other) = written.get(&doc.text_uid) {
                tracing::warn!(
                    publisher = self.source,
                    id = f.id,
                    other,
                    key = doc.text_uid,
                    "a newer file holds this text"
                );
                twice += 1;
                visited.push(visit);
                continue;
            }
            written.insert(doc.text_uid.clone(), f.id);
            if self.dry_run {
                tracing::info!(publisher = self.source, id = f.id, key = doc.text_uid, nature = doc.nature, effect = ?doc.effect_date, articles = doc.articles.len(), "Adala text read");
                continue;
            }
            let aliases = [
                text_aliases::of(&doc.text_uid),
                identity
                    .number
                    .iter()
                    .map(|n| TextAlias::number(n))
                    .collect(),
            ]
            .concat();
            let load = async {
                load_doc(
                    &repo,
                    &doc,
                    self.read_on,
                    self.source,
                    &mut tally.publie_targets,
                )
                .await?;
                write_aliases(&repo, &doc.text_uid, &aliases).await
            };
            match load.await {
                Ok(_) => {
                    tally.written += 1;
                    visited.push(visit);
                }
                Err(e) => {
                    tracing::error!(publisher = self.source, key = doc.text_uid, error = %e, "followed text failed");
                    tally.failed.push(doc.text_uid);
                }
            }
            if visited.len() >= 100 {
                repo.put_norm_visits(self.source, &visited)
                    .await
                    .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
                visited.clear();
            }
        }
        if !self.dry_run {
            repo.put_norm_visits(self.source, &visited)
                .await
                .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
        }
        self.budget_spent(self.jurisdiction, left);
        if scans + unkeyed + twice + undated > 0 {
            tracing::warn!(
                publisher = self.source,
                scans,
                unkeyed,
                twice,
                undated,
                "files visited and not written"
            );
        }
        Ok(())
    }
}
