//! The Union's international agreements from CELLAR, each read once in French.

use std::collections::HashMap;

use anyhow::{anyhow, Result};
use lj_sources::eu_agreements::EuAgreementsClient;
use lj_store::repository::DecisionRepository;

use super::super::legal_corpus::{load_articles, load_doc, CorpusArticle, CorpusDoc};
use super::sgg_bj::article;
use super::{refused, Run, Tally, Target};

pub(super) const SOURCE: &str = "eur-lex-intl";

const FRENCH: &[&str] = &["le", "la", "les", "des", "du", "et", "est"];
const ENGLISH: &[&str] = &["the", "of", "and", "shall", "is"];

/// The document itself: the old HTML's `TXT_TE`, the XHTML from its title on.
fn body(html: &str) -> &str {
    if let Some((_, rest)) = html.split_once("<TXT_TE>") {
        return rest.split_once("</TXT_TE>").map_or(rest, |(body, _)| body);
    }
    match html
        .find("class=\"oj-doc-ti\"")
        .and_then(|at| html[..at].rfind('<'))
    {
        Some(start) => &html[start..],
        None => html,
    }
}

/// CELLAR serves some agreements' English text as their French one.
fn french(text: &str) -> bool {
    let (mut fr, mut en) = (0usize, 0usize);
    for word in text
        .split(|c: char| !c.is_alphabetic())
        .map(str::to_lowercase)
    {
        fr += usize::from(FRENCH.contains(&word.as_str()));
        en += usize::from(ENGLISH.contains(&word.as_str()));
    }
    fr > en
}

fn articles(html: &str) -> Vec<CorpusArticle> {
    let numbered: Vec<CorpusArticle> = lj_parse::journal_articles(html)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    if !numbered.is_empty() {
        return numbered;
    }
    let text = lj_parse::journal_body(html);
    match text.is_empty() {
        true => Vec::new(),
        false => vec![article(
            String::new(),
            Some("body".to_string()),
            &text,
            None,
        )],
    }
}

enum Read {
    Doc(Box<CorpusDoc>, u64),
    NoText,
    English(u64),
}

impl Run<'_> {
    pub(super) async fn eu_agreements_lane(
        &self,
        client: &EuAgreementsClient,
        signed: &HashMap<String, String>,
        targets: &[Target],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self
            .eu_agreements(client, signed, targets, limit, &mut tally)
            .await
        {
            tracing::error!(publisher = SOURCE, error = %e, "agreements run stopped");
            tally.failed.push(SOURCE.to_string());
        }
        tally
    }

    async fn eu_agreement(
        &self,
        client: &EuAgreementsClient,
        signed: &HashMap<String, String>,
        t: &Target,
    ) -> Result<Read> {
        let Some(html) = client.french(&t.key).await? else {
            return Ok(Read::NoText);
        };
        let checksum = xxhash_rust::xxh3::xxh3_64(html.as_bytes());
        let body = body(&html);
        if !french(&lj_parse::journal_body(body)) {
            return Ok(Read::English(checksum));
        }
        let articles = articles(body);
        if articles.is_empty() {
            return Ok(Read::NoText);
        }
        Ok(Read::Doc(
            Box::new(CorpusDoc {
                text_uid: t.text_uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: self.jurisdiction.to_string(),
                title: t.title.clone(),
                title_key: t.title_key.clone(),
                nature: t.nature.clone(),
                translation: "officiel".to_string(),
                source_url: Some(t.url.clone()),
                source_asof: None,
                source_upstream_url: None,
                date_texte: signed.get(&t.key).cloned(),
                effect_date: None,
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles,
                links: Vec::new(),
            }),
            checksum,
        ))
    }

    async fn eu_agreements(
        &self,
        client: &EuAgreementsClient,
        signed: &HashMap<String, String>,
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
        let (mut left, mut no_text, mut english, mut rows) = (0usize, 0usize, 0usize, 0usize);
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
            let (doc, checksum) = match self.eu_agreement(client, signed, t).await {
                Ok(Read::Doc(doc, checksum)) => (doc, checksum),
                Ok(Read::NoText) => {
                    no_text += 1;
                    visited.push((t.key.clone(), 0));
                    continue;
                }
                Ok(Read::English(checksum)) => {
                    english += 1;
                    visited.push((t.key.clone(), checksum));
                    continue;
                }
                Err(e) => {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "agreement failed");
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
                "agreement read"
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
            if visited.len() >= 100 {
                repo.put_norm_visits(SOURCE, &visited)
                    .await
                    .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
                visited.clear();
            }
        }
        if !self.dry_run {
            repo.put_norm_visits(SOURCE, &visited)
                .await
                .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
            let added = self.add_aliases(targets).await?;
            tracing::info!(publisher = SOURCE, added, "agreement aliases written");
        }
        self.budget_spent(SOURCE, left);
        tracing::info!(
            publisher = SOURCE,
            read = tally.listed,
            no_text,
            english,
            articles = rows,
            left,
            dry_run = self.dry_run,
            "agreements read"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_agreement_is_read_from_its_text_and_an_english_one_is_not_french() {
        let html = "<html><div id=\"banner\">Avis juridique important</div><TXT_TE><p>ACCORD entre la Communauté et la République de Guinée</p>\
            <p>Article premier</p><p>Le présent accord est conclu pour une durée de trois ans.</p>\
            <p>Article 2</p><p>Les parties se consultent chaque année.</p></TXT_TE></html>";
        let read: Vec<(String, String)> = articles(body(html))
            .into_iter()
            .map(|a| (a.num, a.texte.unwrap()))
            .collect();
        assert_eq!(
            read,
            [
                (
                    "premier".to_string(),
                    "Le présent accord est conclu pour une durée de trois ans.".to_string()
                ),
                (
                    "2".to_string(),
                    "Les parties se consultent chaque année.".to_string()
                ),
            ]
        );
        assert!(french(&lj_parse::journal_body(body(html))));
        let english = "<TXT_TE><p>ADDITIONAL PROTOCOL to the Interim Agreement</p><p>Article 1</p><p>The products of Polish origin shall benefit from the suspension of the duties.</p></TXT_TE>";
        assert!(!french(&lj_parse::journal_body(body(english))));
    }

    #[test]
    fn a_recent_exchange_of_letters_is_one_body_from_its_title() {
        let html = "<html><table><tr><td><p class=\"oj-hd-ti\">Journal officiel de l'Union européenne</p></td></tr></table>\
            <p class=\"oj-doc-ti\">ÉCHANGE DE LETTRES entre l'Union européenne et la République de Chine</p>\
            <p class=\"oj-normal\">Monsieur, j'ai l'honneur de me référer aux négociations.</p></html>";
        let read: Vec<(String, Option<String>, String)> = articles(body(html))
            .into_iter()
            .map(|a| (a.num, a.num_key, a.texte.unwrap()))
            .collect();
        assert_eq!(
            read,
            [(
                String::new(),
                Some("body".to_string()),
                "ÉCHANGE DE LETTRES entre l'Union européenne et la République de Chine\nMonsieur, j'ai l'honneur de me référer aux négociations.".to_string()
            )]
        );
    }
}
