//! Canada's treaties, each read once from its French text on Global Affairs Canada's site.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use lj_sources::gac::{GacClient, GacTreaty, FIRST_ID};
use lj_store::repository::{DecisionRepository, TreatyRecord};

use super::super::legal_corpus::{load_articles, load_doc, CorpusArticle, CorpusDoc};
use super::sgg_bj::article;
use super::{refused, treaties, GacListed, Lane, Publisher, Run, Tally, Target};

pub(super) const SOURCE: &str = "gac";

/// The ids in a row bearing no treaty past which the listing stops: the site numbers its treaties in sequence.
const TRAILING: usize = 50;

/// The day a treaty was concluded: its last signature, or the day a multilateral treaty's title gives.
pub(super) fn signed(t: &GacTreaty) -> Option<NaiveDate> {
    t.days
        .iter()
        .filter_map(|d| lj_core::dates::parse_date_fr(d))
        .filter_map(|d| NaiveDate::parse_from_str(&d.to_string(), "%Y-%m-%d").ok())
        .max()
}

/// `GAC 101500` for the site's id `101500`.
pub(super) fn key(id: u32) -> String {
    format!("GAC {id}")
}

/// The treaties of the ids no visit holds, and the ids below the last of them that bear none.
async fn listed(
    client: &GacClient,
    visited: &HashSet<String>,
    asked: Option<Vec<u32>>,
    until: Option<Instant>,
) -> Result<(Vec<GacTreaty>, Vec<u32>)> {
    let (mut treaties, mut absent, mut gap) = (Vec::new(), Vec::new(), Vec::new());
    let mut ids: Box<dyn Iterator<Item = u32>> = match asked {
        Some(mut asked) => {
            asked.sort_unstable();
            Box::new(asked.into_iter())
        }
        None => Box::new(FIRST_ID..),
    };
    while gap.len() < TRAILING {
        let Some(id) = ids.next() else { break };
        if until.is_some_and(|u| Instant::now() >= u) {
            tracing::info!(
                publisher = SOURCE,
                at = id,
                "listing stopped at its share of the budget"
            );
            absent.append(&mut gap);
            break;
        }
        if visited.contains(&key(id)) {
            absent.append(&mut gap);
            continue;
        }
        match client.treaty(id).await? {
            Some(t) => {
                absent.append(&mut gap);
                treaties.push(t);
            }
            None => gap.push(id),
        }
    }
    tracing::info!(
        publisher = SOURCE,
        treaties = treaties.len(),
        absent = absent.len(),
        "Canada's treaties listed"
    );
    Ok((treaties, absent))
}

/// The lane of the treaties of the ids no visit holds, or of the ids `only` names.
pub(super) async fn lane(
    proxy: &str,
    only: Option<&str>,
    records: &[TreatyRecord],
    visited: &HashSet<String>,
    until: Option<Instant>,
) -> Result<Lane> {
    let client = GacClient::new(proxy)?;
    let asked = only
        .map(|o| {
            o.split(',')
                .map(|k| {
                    k.trim()
                        .strip_prefix("GAC ")
                        .and_then(|id| id.parse::<u32>().ok())
                        .ok_or_else(|| anyhow!("ca-intl reads the keys GAC <id>, not {k}"))
                })
                .collect::<Result<Vec<u32>>>()
        })
        .transpose()?;
    let none = HashSet::new();
    let visited = if asked.is_some() { &none } else { visited };
    let (listed, absent) = listed(&client, visited, asked, until).await?;
    let targets = treaties::gac_targets(&listed, records, &|_| true);
    let listed: HashMap<String, GacTreaty> = listed.into_iter().map(|t| (key(t.id), t)).collect();
    for t in targets
        .iter()
        .filter(|t| !t.text_uid.starts_with(treaties::GAC_PREFIX))
    {
        tracing::info!(
            key = t.key,
            text_uid = t.text_uid,
            title = listed.get(&t.key).map_or("", |g| g.title.as_str()),
            held_title = t.title,
            "treaty matched"
        );
    }
    tracing::info!(
        treaties = targets.len(),
        held = targets
            .iter()
            .filter(|t| !t.text_uid.starts_with(treaties::GAC_PREFIX))
            .count(),
        "Canada's treaties read"
    );
    Ok(Lane {
        publisher: Publisher::Gac(client, (listed, absent)),
        targets,
    })
}

fn articles(html: &str) -> Vec<CorpusArticle> {
    let numbered: Vec<CorpusArticle> = lj_parse::journal_articles(html)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    if !numbered.is_empty() {
        return numbered;
    }
    let body = lj_parse::journal_body(html);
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

impl Run<'_> {
    pub(super) async fn gac_lane(
        &self,
        client: &GacClient,
        listed: &GacListed,
        targets: &[Target],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self
            .gac_treaties(client, listed, targets, limit, &mut tally)
            .await
        {
            tracing::error!(publisher = SOURCE, error = %e, "treaties run stopped");
            tally.failed.push(SOURCE.to_string());
        }
        tally
    }

    async fn gac_treaties(
        &self,
        client: &GacClient,
        (listed, absent): &GacListed,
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
        let (mut left, mut rows, mut no_text) = (0usize, 0usize, 0usize);
        let mut visited: Vec<(String, u64)> = absent.iter().map(|&id| (key(id), 0)).collect();
        for t in targets {
            if self.named_only.contains(&t.text_uid) {
                visited.push((t.key.clone(), 0));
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
            let id = treaty.id;
            let html = match client.text(id).await {
                Ok(Some(html)) => html,
                Ok(None) => {
                    tracing::info!(publisher = SOURCE, key = t.key, "treaty without a text");
                    no_text += 1;
                    visited.push((t.key.clone(), 0));
                    continue;
                }
                Err(e) => {
                    let e = anyhow::Error::from(e);
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "treaty failed");
                    tally.failed.push(t.key.clone());
                    if refused(&e) {
                        break;
                    }
                    continue;
                }
            };
            let articles = articles(&html);
            if articles.is_empty() {
                tracing::info!(publisher = SOURCE, key = t.key, "treaty with an empty text");
                no_text += 1;
                visited.push((t.key.clone(), 0));
                continue;
            }
            rows += articles.len();
            tracing::info!(
                publisher = SOURCE,
                key = t.key,
                text_uid = t.text_uid,
                articles = articles.len(),
                "treaty read"
            );
            if self.dry_run {
                continue;
            }
            let doc = CorpusDoc {
                text_uid: t.text_uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: self.jurisdiction.to_string(),
                title: t.title.clone(),
                title_key: t.title_key.clone(),
                nature: t.nature.clone(),
                translation: "officiel".to_string(),
                source_url: Some(t.url.clone()),
                source_asof: None,
                source_upstream_url: Some(GacClient::text_url(id)),
                date_texte: signed(treaty).map(|d| d.to_string()),
                effect_date: None,
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles,
                links: Vec::new(),
            };
            let written = match self.kept.contains(&t.text_uid) {
                true => load_articles(&repo, &doc, self.read_on).await,
                false => {
                    load_doc(&repo, &doc, self.read_on, SOURCE, &mut tally.publie_targets).await
                }
            };
            match written {
                Ok(()) => {
                    tally.written += 1;
                    visited.push((t.key.clone(), xxhash_rust::xxh3::xxh3_64(html.as_bytes())));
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
            articles = rows,
            no_text,
            left,
            dry_run = self.dry_run,
            "treaties read"
        );
        Ok(())
    }
}
