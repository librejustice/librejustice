//! The newest rulings of Canadian courts from their Decisia sites: each page kept under
//! `<state_dir>/ingest/cache/decisia/{source}/`, then loaded by the standard upsert path.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::NaiveDate;

use lj_core::chamber::Seat;
use lj_core::official_url::{DecisiaSite, DECISIA_SITES};
use lj_parse::{
    a2aj_source_uid, decisia_decision, decisia_source_uid, A2ajLanguage, DecisiaDecision,
    DecisiaRefused,
};
use lj_pg::db::Connection;
use lj_sources::decisia::{parse_item, Answer, DecisiaClient, Listing};
use lj_store::repository::{DecisionRepository, ExtractedFields, JurisdictionRow};

use crate::config::Settings;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

/// No request leaves past this, fifty-two at the sites' pace.
const BUDGET: Duration = Duration::from_secs(1_560);

#[derive(Debug, Clone, Copy)]
enum Stop {
    Refused,
    Budget,
    Limit,
}

/// The listing a site is walked in first: its French one, where an item is linked to its French
/// page when it has one.
fn first(site: &DecisiaSite) -> A2ajLanguage {
    if site.french {
        A2ajLanguage::French
    } else {
        A2ajLanguage::English
    }
}

/// Every provenance an item may have: the site's and A2AJ's, in either language.
fn item_uids(site: &DecisiaSite, id: u64) -> Vec<String> {
    [A2ajLanguage::French, A2ajLanguage::English]
        .into_iter()
        .flat_map(|l| {
            [
                decisia_source_uid(site, id, l),
                a2aj_source_uid(site.dataset, &id.to_string(), l),
            ]
        })
        .collect()
}

struct Run<'a> {
    client: DecisiaClient,
    conn: &'a Connection,
    cache: PathBuf,
    dry_run: bool,
    limit: Option<usize>,
    started: Instant,
    stop: Option<Stop>,
    fetched: usize,
    /// Pages fetched for an item the base holds in its other language.
    translations: usize,
    missing: usize,
    other_language: usize,
    refused: usize,
    batch: Vec<Candidate>,
    counts: IngestCounts,
}

impl Run<'_> {
    /// Whether a request may leave, the reason it may not recorded.
    fn may_send(&mut self) -> bool {
        if self.started.elapsed() >= BUDGET {
            self.stop = Some(Stop::Budget);
        }
        self.stop.is_none()
    }

    async fn listing(
        &mut self,
        site: &DecisiaSite,
        language: A2ajLanguage,
        year: Option<i32>,
        page: usize,
    ) -> Result<Option<Listing>> {
        if !self.may_send() {
            return Ok(None);
        }
        match self
            .client
            .listing(site.collection, language, year, page)
            .await?
        {
            Answer::Page(listing) => Ok(Some(listing)),
            Answer::Missing => bail!(
                "decisia: {} answers 404 for page {page} of {year:?}",
                site.source
            ),
            Answer::Refused => {
                self.stop = Some(Stop::Refused);
                Ok(None)
            }
        }
    }

    fn path(&self, site: &DecisiaSite, id: u64, language: A2ajLanguage) -> PathBuf {
        self.cache
            .join(site.source)
            .join(format!("{id}.{}.html", language.suffix()))
    }

    /// Reads each item of a listing page in the language its link names, unless the base holds it
    /// in that language, a kept page from its file. Whether every item was in the base in either
    /// language or kept before this run.
    async fn page(&mut self, site: &DecisiaSite, listing: &Listing) -> Result<bool> {
        let uids: Vec<Vec<String>> = listing
            .items
            .iter()
            .map(|&(id, _)| item_uids(site, id))
            .collect();
        let known = DecisionRepository::new(self.conn)
            .known_source_uids(&uids.concat())
            .await?;
        let mut held = true;
        for (&(id, language), uids) in listing.items.iter().zip(&uids) {
            let in_base = uids.iter().any(|u| known.contains(u));
            held &= in_base
                || [A2ajLanguage::French, A2ajLanguage::English]
                    .iter()
                    .any(|&l| self.path(site, id, l).exists());
            if known.contains(&decisia_source_uid(site, id, language))
                || known.contains(&a2aj_source_uid(site.dataset, &id.to_string(), language))
            {
                continue;
            }
            self.item(site, id, language, in_base).await?;
            if self.stop.is_some() {
                break;
            }
        }
        Ok(held)
    }

    /// Reads item `id`'s page in `language`; `translation` when the base holds its other language.
    async fn item(
        &mut self,
        site: &DecisiaSite,
        id: u64,
        language: A2ajLanguage,
        translation: bool,
    ) -> Result<()> {
        let path = self.path(site, id, language);
        let html = if path.exists() {
            std::fs::read_to_string(&path)?
        } else {
            if self.limit.is_some_and(|l| self.fetched >= l) {
                self.stop = Some(Stop::Limit);
            }
            if !self.may_send() {
                return Ok(());
            }
            match self
                .client
                .item(site.collection, id, language.suffix())
                .await?
            {
                Answer::Page(html) => {
                    let part = path.with_extension("part");
                    std::fs::write(&part, &html)?;
                    std::fs::rename(&part, &path)?;
                    self.fetched += 1;
                    if translation {
                        self.translations += 1;
                    }
                    html
                }
                Answer::Missing => {
                    self.missing += 1;
                    return Ok(());
                }
                Answer::Refused => {
                    self.stop = Some(Stop::Refused);
                    return Ok(());
                }
            }
        };
        let page = parse_item(id, &html);
        match decisia_decision(site, language, &page) {
            Ok(parsed) if self.dry_run => tracing::info!(
                source = site.source,
                id,
                lang = language.suffix(),
                title = %page.title,
                date = ?parsed.decision.date_lecture,
                dockets = ?parsed.decision.numero_dossiers,
                neutral = ?parsed.source_fields["neutral_citation"].as_str(),
                chars = parsed.decision.texte_integral_clean.chars().count(),
                "decisia page parsed"
            ),
            Ok(parsed) => {
                self.batch.push(candidate(parsed, &page.title, &html));
                if self.batch.len() >= BATCH_SIZE {
                    self.flush().await?;
                }
            }
            Err(DecisiaRefused::OtherLanguage) => self.other_language += 1,
            Err(reason) => {
                tracing::warn!(
                    source = site.source,
                    id,
                    lang = language.suffix(),
                    ?reason,
                    "decisia page refused"
                );
                self.refused += 1;
            }
        }
        Ok(())
    }

    /// Reads a site's years in its `language` listing newest first, page after page, until a page
    /// whose items are all held.
    async fn site(&mut self, site: &DecisiaSite, language: A2ajLanguage) -> Result<()> {
        let Some(newest) = self.listing(site, language, None, 1).await? else {
            return Ok(());
        };
        let years: Vec<i32> = newest
            .years
            .iter()
            .copied()
            .filter(|&y| y <= newest.year)
            .collect();
        let mut first = Some(newest);
        for year in years {
            let mut page = 1;
            loop {
                let listing = match first.take().filter(|l| l.year == year) {
                    Some(listing) => listing,
                    None => match self.listing(site, language, Some(year), page).await? {
                        Some(listing) => listing,
                        None => return Ok(()),
                    },
                };
                let held = !listing.items.is_empty() && self.page(site, &listing).await?;
                if self.stop.is_some() || held {
                    return Ok(());
                }
                if page >= listing.pages() {
                    break;
                }
                page += 1;
            }
        }
        Ok(())
    }

    async fn flush(&mut self) -> Result<()> {
        let batch = std::mem::take(&mut self.batch);
        if !batch.is_empty() {
            drain_batch(self.conn, batch, IngestMode::MissingHash, &mut self.counts).await?;
        }
        Ok(())
    }
}

fn candidate(parsed: DecisiaDecision, title: &str, html: &str) -> Candidate {
    let court = parsed.court;
    let seat = Seat {
        jurisdiction_type: court.jurisdiction_type.to_string(),
        jurisdiction_code: Some(court.code.to_string()),
        ..Default::default()
    };
    let extracted = ExtractedFields {
        date_lecture: parsed
            .decision
            .date_lecture
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()),
        docket_numbers: parsed.decision.numero_dossiers.clone().unwrap_or_default(),
        seat_paths: seat.paths(),
        seat: Some(seat),
        jurisdiction: Some(JurisdictionRow {
            code: court.code.to_string(),
            source_code: court.code.to_string(),
            jurisdiction_type: court.jurisdiction_type.to_string(),
            city: None,
            label: court.label.to_string(),
            place: Some(court.place.to_string()),
        }),
        case_name: Some(title.to_string()).filter(|t| !t.is_empty()),
        ..Default::default()
    };
    Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: content_checksum(html.as_bytes()),
        prebuilt_source_fields: Some(parsed.source_fields),
        prebuilt_extracted: Some(extracted),
        decision: parsed.decision,
        raw_payload: Vec::new(),
        payload_format: "html".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    }
}

/// Reads each court's newest rulings until a listing page holds none the base lacks, from the site
/// or from A2AJ, sending no request past [`BUDGET`]; `courts` names A2AJ datasets, all when empty.
pub async fn sync_decisia(courts: Vec<String>, limit: Option<usize>, dry_run: bool) -> Result<()> {
    let sites: Vec<&DecisiaSite> = if courts.is_empty() {
        DECISIA_SITES.iter().collect()
    } else {
        courts
            .iter()
            .map(|c| {
                DECISIA_SITES
                    .iter()
                    .find(|s| s.dataset == c)
                    .ok_or_else(|| anyhow!("decisia: no site for the court {c}"))
            })
            .collect::<Result<_>>()?
    };
    let settings = Settings::from_env()?;
    let cache = settings.state_dir.join("ingest/cache/decisia");
    for site in &sites {
        std::fs::create_dir_all(cache.join(site.source))?;
    }

    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    if !DecisionRepository::new(&conn).decisia_lock().await? {
        tracing::info!("decisia sync: another run holds the lock");
        return Ok(());
    }
    let mut run = Run {
        client: DecisiaClient::new(&settings.egress_proxy)?,
        conn: &conn,
        cache,
        dry_run,
        limit,
        started: Instant::now(),
        stop: None,
        fetched: 0,
        translations: 0,
        missing: 0,
        other_language: 0,
        refused: 0,
        batch: Vec::new(),
        counts: IngestCounts::default(),
    };

    // Every court's new rulings first, then with the time left the English pages of those read in
    // French.
    let walks = sites.iter().map(|&s| (s, first(s))).chain(
        sites
            .iter()
            .filter(|s| s.french)
            .map(|&s| (s, A2ajLanguage::English)),
    );
    let mut walked = Ok(());
    for (site, language) in walks {
        walked = run.site(site, language).await;
        if walked.is_err() || run.stop.is_some() {
            break;
        }
    }
    run.flush().await?;
    walked?;
    tracing::info!(
        requests = run.client.sent(),
        secs = run.started.elapsed().as_secs(),
        fetched = run.fetched,
        translations = run.translations,
        missing = run.missing,
        other_language = run.other_language,
        refused = run.refused,
        created = run.counts.created,
        updated = run.counts.updated,
        skipped = run.counts.skipped,
        errors = run.counts.errors,
        stop = ?run.stop,
        "decisia sync done"
    );
    if let Some(Stop::Refused) = run.stop {
        bail!(
            "decisia: a site refused the run after {} requests, the next run resumes",
            run.client.sent()
        );
    }
    Ok(())
}
