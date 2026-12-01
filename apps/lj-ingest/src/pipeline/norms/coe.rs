//! The Council of Europe's treaties from its Treaty Office, each read once from its French PDF.

use anyhow::{anyhow, Result};
use lj_sources::coe::CoeClient;
use lj_store::repository::DecisionRepository;

use super::super::legal_corpus::{load_articles, load_doc, CorpusArticle, CorpusDoc};
use super::sgg_bj::article;
use super::{refused, CoeListed, Run, Tally, Target};

pub(super) const SOURCE: &str = "coe";

/// The series' heading on a page: `STE 108`, then the treaty's short title and day.
fn running_head(line: &str) -> bool {
    let line = line.trim_start_matches('\u{c}').trim();
    ["STE ", "STCE ", "ETS ", "CETS "].iter().any(|series| {
        line.strip_prefix(series)
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// The PDF's text without each page's series heading, its rule and the page's number.
fn text(raw: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for (i, page) in raw.split('\u{c}').enumerate() {
        let mut lines: Vec<&str> = page.lines().collect();
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        if lines
            .last()
            .is_some_and(|l| l.trim() == (i + 1).to_string())
        {
            lines.pop();
        }
        let mut start = 0;
        if lines.first().is_some_and(|l| running_head(l)) {
            start = 1;
            if lines
                .get(1)
                .is_some_and(|l| !l.trim().is_empty() && l.trim().chars().all(|c| c == '_'))
            {
                start = 2;
            }
        }
        kept.extend(&lines[start..]);
    }
    kept.join("\n")
}

fn articles(text: &str) -> Vec<CorpusArticle> {
    let numbered: Vec<CorpusArticle> = lj_parse::journal_text_articles(text)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    if !numbered.is_empty() {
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
    NoText,
}

impl Run<'_> {
    pub(super) async fn coe_lane(
        &self,
        client: &CoeClient,
        listed: &CoeListed,
        targets: &[Target],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self
            .coe_treaties(client, listed, targets, limit, &mut tally)
            .await
        {
            tracing::error!(publisher = SOURCE, error = %e, "treaties run stopped");
            tally.failed.push(SOURCE.to_string());
        }
        tally
    }

    async fn coe_treaty(&self, client: &CoeClient, listed: &CoeListed, t: &Target) -> Result<Read> {
        let Some((pdf_url, opened)) = listed.get(&t.key) else {
            return Ok(Read::NoText);
        };
        let Some(pdf) = client.pdf(pdf_url).await? else {
            return Ok(Read::NoText);
        };
        let checksum = xxhash_rust::xxh3::xxh3_64(&pdf);
        let raw = lj_sources::pdf::pdftotext_extract(&pdf)?;
        let articles = articles(&text(&raw));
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
                source_upstream_url: Some(pdf_url.clone()),
                date_texte: opened.clone(),
                effect_date: None,
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles,
                links: Vec::new(),
            }),
            checksum,
        ))
    }

    async fn coe_treaties(
        &self,
        client: &CoeClient,
        listed: &CoeListed,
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
        let (mut left, mut no_text, mut rows) = (0usize, 0usize, 0usize);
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
            let (doc, checksum) = match self.coe_treaty(client, listed, t).await {
                Ok(Read::Doc(doc, checksum)) => (doc, checksum),
                Ok(Read::NoText) => {
                    no_text += 1;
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
        tracing::info!(
            publisher = SOURCE,
            read = tally.listed,
            no_text,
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
    fn a_page_s_series_heading_rule_and_number_are_not_the_treaty_s_text() {
        let head = "STE 108 \u{2013} Traitement automatisé des données à caractère personnel, 28.I.1981\n__________________________________________________________________________________\n";
        let raw = format!(
            "Série des traités européens - n° 108\n\nConvention pour la protection des personnes\nStrasbourg, 28.I.1981\n\nPréambule\nLes Etats membres du Conseil de l'Europe,\n\nArticle 1 \u{2013} Objet et but\nLe but de la présente Convention est de garantir\n\n\u{c}{head}à toute personne physique le respect de ses droits.\nArticle 2 \u{2013} Définitions\n1\nAux fins de la présente Convention:\n\n2\n\n\u{c}{head}les données sont traitées loyalement.\n"
        );
        let read: Vec<(String, String)> = articles(&text(&raw))
            .into_iter()
            .map(|a| (a.num, a.texte.unwrap()))
            .collect();
        assert_eq!(
            read,
            [
                (
                    "1".to_string(),
                    "Objet et but\nLe but de la présente Convention est de garantir\nà toute personne physique le respect de ses droits.".to_string()
                ),
                (
                    "2".to_string(),
                    "Définitions\n1\nAux fins de la présente Convention:\nles données sont traitées loyalement.".to_string()
                ),
            ]
        );
    }
}
