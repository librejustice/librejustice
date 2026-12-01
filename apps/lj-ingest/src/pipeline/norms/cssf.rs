//! The CSSF's circulars, each read from its page and its PDF, French first, its English text hung.

use anyhow::{anyhow, Result};
use lj_parse::{cssf_slug as slug, CssfCircular, CssfFile};
use lj_sources::cssf::CssfClient;
use lj_store::repository::{ArticleLanguageWrite, DecisionRepository};

use super::super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc, CorpusLink};
use super::{refused, Run, Tally};

pub(super) const SOURCE: &str = "cssf";
/// Fewer characters a page than this, and a PDF is a scan.
const TEXT_LAYER_FLOOR_PER_PAGE: usize = 100;

fn checksum(lastmod: &str) -> u64 {
    xxhash_rust::xxh3::xxh3_64(lastmod.as_bytes())
}

/// A PDF's text one paragraph a line, `None` for a scan.
fn native_text(pdf: &[u8]) -> Result<Option<String>> {
    let text = lj_sources::pdf::pdftotext_extract(pdf)?;
    let pages = text.matches('\x0c').count().max(1);
    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
    Ok((chars / pages >= TEXT_LAYER_FLOOR_PER_PAGE).then(|| lj_parse::reflow_page_text(&text)))
}

fn doc(c: &CssfCircular, page: &str, body: &str) -> CorpusDoc {
    CorpusDoc {
        text_uid: c.text_uid(),
        source: SOURCE.to_string(),
        jurisdiction: "LU".to_string(),
        title: c.title(),
        title_key: Some(c.name()),
        nature: "CIRCULAIRE".to_string(),
        translation: "officiel".to_string(),
        source_url: Some(page.to_string()),
        source_asof: c.updated.clone().or_else(|| c.published.clone()),
        source_upstream_url: None,
        date_texte: c.published.clone(),
        effect_date: c.published.clone(),
        detect_abrogation: false,
        num_prefix_agnostic: false,
        articles: vec![CorpusArticle {
            num: String::new(),
            num_key: Some("body".to_string()),
            texte: Some(lj_core::normalizer::normalize_chars(body)),
            texte_original: None,
            lang_original: None,
            translation: None,
            nota: None,
            versions: None,
            title_path: None,
        }],
        links: c
            .effects
            .iter()
            .map(|e| CorpusLink {
                verb: e.verb.to_string(),
                direction: "incoming".to_string(),
                target_text_uid: lj_parse::cssf_text_uid(&e.series, &e.number),
                target_label: format!("Circulaire {} {}", e.series, e.number),
                date: None,
            })
            .collect(),
    }
}

/// The circular's English text on its body, none when it has no English PDF.
async fn hang_english(
    repo: &DecisionRepository<'_>,
    uid: &str,
    english: Option<&str>,
) -> Result<()> {
    let versions = repo
        .article_version_ends(uid)
        .await
        .map_err(|e| anyhow!("article_version_ends {uid}: {e}"))?;
    let rows: Vec<ArticleLanguageWrite> = english
        .into_iter()
        .flat_map(|texte| {
            versions
                .iter()
                .filter(|(_, num, date_fin)| num.is_empty() && date_fin.is_none())
                .map(move |(id, _, _)| ArticleLanguageWrite {
                    article_id: *id,
                    text_status: "official".to_string(),
                    texte: lj_core::normalizer::normalize_chars(texte),
                    title_path: None,
                    content_checksum: i64::from_ne_bytes(
                        xxhash_rust::xxh3::xxh3_64(texte.as_bytes()).to_ne_bytes(),
                    ),
                })
        })
        .collect();
    repo.replace_language_texts(uid, "en", &rows)
        .await
        .map_err(|e| anyhow!("replace_language_texts {uid} en: {e}"))?;
    Ok(())
}

#[derive(Default)]
struct Passed {
    annexes: usize,
    without_pdf: usize,
    scans: usize,
}

impl Run<'_> {
    /// Reads the circulars `slugs` names, else those never visited or modified since their visit.
    pub(super) async fn cssf_lane(
        &self,
        client: &CssfClient,
        slugs: &[String],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self.cssf(client, slugs, limit, &mut tally).await {
            tracing::error!(publisher = self.source, error = %e, "CSSF run stopped");
            tally.failed.push("cssf".to_string());
        }
        tally
    }

    async fn cssf(
        &self,
        client: &CssfClient,
        slugs: &[String],
        limit: Option<usize>,
        tally: &mut Tally,
    ) -> Result<()> {
        let listed = client.circulars().await?;
        if let Some(asked) = slugs
            .iter()
            .find(|s| !listed.iter().any(|(url, _)| slug(url) == s.as_str()))
        {
            anyhow::bail!("no CSSF circular's page is {asked}");
        }
        let mut to_read: Vec<(&str, u64)> = Vec::new();
        for (url, lastmod) in &listed {
            let key = slug(url);
            let sum = checksum(lastmod);
            if !slugs.is_empty() && !slugs.iter().any(|s| s == key) {
                continue;
            }
            if slugs.is_empty()
                && self
                    .visits
                    .get(key)
                    .is_some_and(|v| v.content_checksum == sum)
            {
                tally.unchanged += 1;
                continue;
            }
            to_read.push((url.as_str(), sum));
        }
        if let Some(limit) = limit {
            to_read.truncate(limit);
        }
        tracing::info!(
            publisher = self.source,
            listed = listed.len(),
            to_read = to_read.len(),
            "CSSF circulars listed"
        );
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let mut visited: Vec<(String, u64)> = Vec::new();
        let mut passed = Passed::default();
        let mut left = 0usize;
        for (url, sum) in to_read {
            let key = slug(url);
            if self.left_for_later(key) {
                left += 1;
                continue;
            }
            tally.listed += 1;
            match self.cssf_read(client, &repo, url, &mut passed, tally).await {
                Ok(()) => visited.push((key.to_string(), sum)),
                Err(e) => {
                    tracing::error!(publisher = self.source, key, error = %e, "followed text failed");
                    tally.failed.push(key.to_string());
                    if refused(&e) {
                        break;
                    }
                }
            }
            if visited.len() >= 100 && !self.dry_run {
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
        if passed.annexes + passed.without_pdf + passed.scans > 0 {
            tracing::warn!(
                publisher = self.source,
                annexes = passed.annexes,
                without_pdf = passed.without_pdf,
                scans = passed.scans,
                "CSSF pages visited and not written"
            );
        }
        Ok(())
    }

    /// Writes a circular from its page and PDFs; an annex, a circular without a PDF or a scan is only visited.
    async fn cssf_read(
        &self,
        client: &CssfClient,
        repo: &DecisionRepository<'_>,
        url: &str,
        passed: &mut Passed,
        tally: &mut Tally,
    ) -> Result<()> {
        let html = client.page(url).await?;
        let Some(c) = lj_parse::cssf_circular(&html).map_err(|e| anyhow!("{url}: {e}"))? else {
            passed.annexes += 1;
            return Ok(());
        };
        let pdf = |language: &str| -> Option<&CssfFile> {
            c.files
                .iter()
                .find(|f| f.language == language && f.url.to_lowercase().ends_with(".pdf"))
        };
        let Some(primary) = pdf("fr").or_else(|| pdf("en")) else {
            passed.without_pdf += 1;
            return Ok(());
        };
        let Some(body) = native_text(&client.file(&primary.url).await?)? else {
            passed.scans += 1;
            return Ok(());
        };
        let english = match (primary.language, pdf("en")) {
            ("fr", Some(en)) => native_text(&client.file(&en.url).await?)?,
            _ => None,
        };
        let doc = doc(&c, url, &body);
        if self.dry_run {
            tracing::info!(
                publisher = self.source,
                key = doc.text_uid,
                language = primary.language,
                english = english.is_some(),
                in_force = c.in_force(),
                chars = body.chars().count(),
                "circular read"
            );
            return Ok(());
        }
        load_doc(
            repo,
            &doc,
            self.read_on,
            self.source,
            &mut tally.publie_targets,
        )
        .await?;
        repo.set_texte_language(&doc.text_uid, primary.language)
            .await
            .map_err(|e| anyhow!("set_texte_language {}: {e}", doc.text_uid))?;
        if primary.language == "fr" {
            hang_english(repo, &doc.text_uid, english.as_deref()).await?;
        }
        let status = if c.in_force() { "VIGUEUR" } else { "ABROGE" };
        repo.set_legal_texts_status("CIRCULAIRE", std::slice::from_ref(&doc.text_uid), status)
            .await
            .map_err(|e| anyhow!("set_legal_texts_status {}: {e}", doc.text_uid))?;
        tally.written += 1;
        Ok(())
    }
}
