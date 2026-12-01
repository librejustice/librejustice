//! The treaties deposited with the UN Secretary-General, each read once from its French text in the Treaty Series.

use std::collections::HashMap;

use anyhow::{anyhow, Result};
use lj_parse::{untc_clean_share, untc_french_authentic, untc_text};
use lj_sources::untc::UntcClient;
use lj_store::repository::DecisionRepository;

use super::super::legal_corpus::{load_articles, load_doc, CorpusArticle, CorpusDoc};
use super::sgg_bj::article;
use super::{refused, Run, Tally, Target, UntcListed};

pub(super) const SOURCE: &str = "untc";

/// The share of words a text layer reads clean at least: the layer of a volume read badly misreads one in ten.
const CLEAN: f64 = 0.95;

/// The pages an instrument without articles fills at most, an amendment or a declaration: a longer one read without articles is misread.
const SHORT: u32 = 8;

fn articles(text: &str, pages: u32) -> Vec<CorpusArticle> {
    let numbered: Vec<CorpusArticle> = lj_parse::journal_text_articles(text)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    if !numbered.is_empty() || pages > SHORT {
        return numbered;
    }
    let body = lj_parse::journal_text_body(text);
    match body.is_empty() {
        true => Vec::new(),
        false => vec![article(
            String::new(),
            Some("body".to_string()),
            &body,
            None,
        )],
    }
}

enum Read {
    Doc(Box<CorpusDoc>, u64),
    /// Why the treaty has no text to read, and the pages a scan would have to read.
    NoText(&'static str, u32),
}

impl Run<'_> {
    pub(super) async fn untc_lane(
        &self,
        client: &UntcClient,
        listed: &UntcListed,
        targets: &[Target],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self
            .untc_treaties(client, listed, targets, limit, &mut tally)
            .await
        {
            tracing::error!(publisher = SOURCE, error = %e, "treaties run stopped");
            tally.failed.push(SOURCE.to_string());
        }
        tally
    }

    async fn untc_treaty(
        &self,
        client: &UntcClient,
        listed: &UntcListed,
        t: &Target,
    ) -> Result<Read> {
        let Some(treaty) = listed.get(&t.key) else {
            return Ok(Read::NoText("unlisted", 0));
        };
        let Some(registration) = client.registration(treaty).await? else {
            return Ok(Read::NoText("unregistered", 0));
        };
        let url = registration.french_pdf();
        let Some(pdf) = client.pdf(&url).await? else {
            return Ok(Read::NoText("no French PDF of its own", 0));
        };
        let checksum = xxhash_rust::xxh3::xxh3_64(&pdf);
        let pages = lj_sources::pdf::page_count(&pdf)?;
        let xml = tokio::task::spawn_blocking(move || {
            lj_sources::pdf::pdftohtml_xml_hidden_extract(&pdf)
        })
        .await
        .map_err(|e| anyhow!("pdftohtml: {e}"))??;
        let body = untc_text(&xml);
        if body.is_empty() {
            return Ok(Read::NoText("no text layer", pages));
        }
        let share = untc_clean_share(&body);
        if share < CLEAN {
            tracing::info!(publisher = SOURCE, key = t.key, share, "text layer misread");
            return Ok(Read::NoText("text layer misread", pages));
        }
        let articles = articles(&body, pages);
        if articles.is_empty() {
            return Ok(Read::NoText("no article", pages));
        }
        Ok(Read::Doc(
            Box::new(CorpusDoc {
                text_uid: t.text_uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: self.jurisdiction.to_string(),
                title: t.title.clone(),
                title_key: t.title_key.clone(),
                nature: t.nature.clone(),
                translation: match untc_french_authentic(&xml) {
                    true => "officiel",
                    false => "non_officiel",
                }
                .to_string(),
                source_url: Some(t.url.clone()),
                source_asof: None,
                source_upstream_url: Some(url),
                date_texte: treaty
                    .day
                    .as_deref()
                    .and_then(lj_core::dates::parse_date_fr)
                    .map(|d| d.to_string()),
                effect_date: None,
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles,
                links: Vec::new(),
            }),
            checksum,
        ))
    }

    async fn untc_treaties(
        &self,
        client: &UntcClient,
        listed: &UntcListed,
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
        let (mut left, mut rows) = (0usize, 0usize);
        let mut no_text: HashMap<&str, (usize, u32)> = HashMap::new();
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
            let (doc, checksum) = match self.untc_treaty(client, listed, t).await {
                Ok(Read::Doc(doc, checksum)) => (doc, checksum),
                Ok(Read::NoText(why, pages)) => {
                    tracing::info!(
                        publisher = SOURCE,
                        key = t.key,
                        why,
                        pages,
                        "treaty without a text"
                    );
                    let seen = no_text.entry(why).or_default();
                    seen.0 += 1;
                    seen.1 += pages;
                    visited.push((t.key.clone(), 0));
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
        if !self.dry_run {
            repo.put_norm_visits(SOURCE, &visited)
                .await
                .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
            let added = self.add_aliases(targets).await?;
            tracing::info!(publisher = SOURCE, added, "treaty aliases written");
        }
        self.budget_spent(SOURCE, left);
        for (why, (treaties, pages)) in &no_text {
            tracing::info!(
                publisher = SOURCE,
                why,
                treaties,
                pages,
                "treaties without a text"
            );
        }
        tracing::info!(
            publisher = SOURCE,
            read = tally.listed,
            articles = rows,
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
    fn a_misread_layer_reads_less_clean_than_the_gate() {
        let read = "Article premier. Objet L'objet de la présente Convention est de promouvoir la coopération afin de prévenir et de combattre plus efficacement la criminalité transnationale organisée.";
        let misread = "Article premier. Objet L'objet de ]a pr~sente Convention est de promouvoir la cooperation afin de pr~venir et de combattre plus efficacement la criminalit& transnationale organis~e.";
        assert!(untc_clean_share(read) >= CLEAN);
        assert!(untc_clean_share(misread) < CLEAN);
    }
}
