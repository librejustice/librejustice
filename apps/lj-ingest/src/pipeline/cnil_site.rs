//! cnil.fr: every page that carries a text is a publication of the site, its guidance also a norm.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use chrono::NaiveDate;
use lj_parse::cnil_site::{
    cnil_links, cnil_news_listing, cnil_page, cnil_sitemap, CnilPage, CnilPageKind, CnilRead,
};
use lj_sources::cnil::{CnilClient, Fetched, SITE};
use lj_store::repository::{BodyWrite, DecisionRepository, Edition, LegalTextRow, PublicationRow};
use serde::{Deserialize, Serialize};

use crate::config::Settings;

const JOURNAL: &str = "CNIL";
const NATURE: &str = "CNIL_GUIDE";
const NEWS: &str = "ACTUALITE";
const MODEL: &str = "MODELE";
const DEFINITION: &str = "DEFINITION";
const SITE_EDITION: Edition = Edition {
    language: "fr",
    status: "authentic",
};
const LICENCE: &str = "https://creativecommons.org/licenses/by-nd/4.0/deed.fr";
const NEWS_LISTING: &str = "/fr/actualite";
/// The CNIL Direct answers of both audiences, the letter models and the glossary, which no page's
/// text links.
const SEEDS: [&str; 4] = [
    "/fr/cnil-direct/thematique/49",
    "/fr/cnil-direct/thematique/65",
    "/fr/modeles/courrier",
    "/fr/glossaire",
];
/// A page took about 4 s through the gateway on 30/11/2026, the pace included.
const DAILY_BUDGET: Duration = Duration::from_secs(600);
/// A page outside the sitemap, whose change nothing announces, is read again after this many days.
const STALE_DAYS: i64 = 30;
const SAVE_EVERY: usize = 50;

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    visits: BTreeMap<String, Visit>,
    /// The uids the news listing holds.
    news: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Visit {
    first_read: NaiveDate,
    read: NaiveDate,
    lastmod: Option<String>,
    uid: Option<String>,
    checksum: Option<u64>,
    gone: bool,
}

#[derive(Debug, Default)]
struct Counts {
    read: usize,
    navigation: usize,
    unchanged: usize,
    norms: usize,
    news: usize,
    models: usize,
    definitions: usize,
    empty: usize,
    publications: u64,
    gone: usize,
    errors: usize,
}

/// New and changed sitemap pages, the unread pages they link, then the stalest pages outside it.
pub async fn sync_cnil_site(full: bool, dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = CnilClient::new(&settings.egress_proxy)?;
    let state_path = settings.cache_dir().join("cnil-site").join("state.json");
    let mut state = load(&state_path)?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = match dry_run {
        true => None,
        false => {
            let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
            lj_store::migrator::apply_migrations(
                &conn,
                lj_store::migrator::MigrationIntent::Verify,
            )
            .await
            .map_err(|e| anyhow!("migrations: {e}"))?;
            Some(conn)
        }
    };
    let repo = conn.as_ref().map(DecisionRepository::new);
    let today = chrono::Utc::now().date_naive();
    let started = Instant::now();
    let budget = (!full).then_some(DAILY_BUDGET);

    let sitemap: BTreeMap<String, Option<String>> = cnil_sitemap(&client.sitemap().await?)
        .into_iter()
        .filter_map(|e| Some((e.url.strip_prefix(SITE)?.to_string(), e.lastmod)))
        .filter(|(path, _)| path.starts_with("/fr/"))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let listed = read_news_listing(&client, &mut state, &mut seen, full).await?;
    if !dry_run {
        save(&state_path, &state)?;
    }

    let mut queue: VecDeque<String> = SEEDS.iter().map(|s| s.to_string()).collect();
    queue.extend(
        listed
            .into_iter()
            .filter(|path| full || !state.visits.contains_key(path)),
    );
    queue.extend(
        sitemap
            .iter()
            .filter(|(path, lastmod)| {
                full || state
                    .visits
                    .get(*path)
                    .is_none_or(|v| v.lastmod != **lastmod)
            })
            .map(|(path, _)| path.clone()),
    );
    let mut stale: Vec<(NaiveDate, String)> = state
        .visits
        .iter()
        .filter(|(path, v)| !v.gone && !sitemap.contains_key(*path))
        .filter(|(_, v)| full || (today - v.read).num_days() >= STALE_DAYS)
        .map(|(path, v)| (v.read, path.clone()))
        .collect();
    stale.sort();
    let mut stale = Some(stale);

    let mut counts = Counts::default();
    let mut retired: Vec<String> = Vec::new();
    while let Some(path) = queue.pop_front().or_else(|| {
        queue.extend(stale.take()?.into_iter().map(|(_, p)| p));
        queue.pop_front()
    }) {
        if !seen.insert(path.clone()) {
            continue;
        }
        if budget.is_some_and(|b| started.elapsed() >= b) {
            tracing::info!(
                left = queue.len() + 1,
                "cnil: budget spent, the rest waits for the next run"
            );
            break;
        }
        let lastmod = sitemap.get(&path).cloned().flatten();
        let previous = state.visits.get(&path).cloned();
        let mut visit = Visit {
            first_read: previous.as_ref().map_or(today, |v| v.first_read),
            read: today,
            lastmod: lastmod.clone(),
            uid: previous.as_ref().and_then(|v| v.uid.clone()),
            checksum: previous.as_ref().and_then(|v| v.checksum),
            gone: false,
        };
        counts.read += 1;
        let (url, html) = match client.page(&path).await? {
            Fetched::Gone => {
                counts.gone += 1;
                visit.gone = true;
                if let Some(uid) = &visit.uid {
                    tracing::warn!(path, uid, "cnil: a page gone from the site");
                    retired.push(uid.clone());
                }
                state.visits.insert(path, visit);
                continue;
            }
            Fetched::Failed(status) => {
                counts.errors += 1;
                tracing::error!(
                    path,
                    status,
                    "cnil: page unread, read again on the next run"
                );
                continue;
            }
            Fetched::Page { url, html } => (url, html),
        };
        for link in cnil_links(&html) {
            if !seen.contains(&link) && (full || !state.visits.contains_key(&link)) {
                queue.push_back(link);
            }
        }
        match cnil_page(&html) {
            Err(e) => {
                counts.errors += 1;
                tracing::error!(path, error = %e, "cnil: page unread");
            }
            Ok(CnilRead::Navigation) => counts.navigation += 1,
            Ok(CnilRead::Page(page)) => {
                let checksum = xxhash_rust::xxh3::xxh3_64(
                    format!("{}\n{:?}\n{}", page.title, page.date, page.body).as_bytes(),
                );
                if visit.checksum == Some(checksum) {
                    counts.unchanged += 1;
                } else {
                    let news = state.news.contains(&page.uid);
                    let date = page
                        .date
                        .as_deref()
                        .map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d"))
                        .transpose()?
                        .or_else(|| lastmod.as_deref().and_then(lastmod_day))
                        .unwrap_or(visit.first_read);
                    let nature = match (page.kind, news) {
                        (CnilPageKind::Model, _) => MODEL,
                        (CnilPageKind::Definition, _) => DEFINITION,
                        (_, true) => NEWS,
                        _ => NATURE,
                    };
                    let norm = nature == NATURE && !page.body.is_empty();
                    if let Some(repo) = &repo {
                        counts.publications +=
                            write(repo, &page, &url, nature, norm, date, today).await?;
                    }
                    match nature {
                        MODEL => counts.models += 1,
                        DEFINITION => counts.definitions += 1,
                        NEWS => counts.news += 1,
                        _ if norm => counts.norms += 1,
                        _ => counts.empty += 1,
                    }
                }
                visit.uid = Some(page.uid);
                visit.checksum = Some(checksum);
            }
        }
        state.visits.insert(path, visit);
        if !dry_run && counts.read % SAVE_EVERY == 0 {
            save(&state_path, &state)?;
        }
    }

    let mut slugged = 0;
    if let Some(repo) = &repo {
        repo.set_legal_texts_status(NATURE, &retired, "ABROGE")
            .await
            .map_err(|e| anyhow!("set_legal_texts_status: {e}"))?;
        slugged = super::slugs::assign_text_slugs(repo).await?;
        save(&state_path, &state)?;
    }
    tracing::info!(
        sitemap = sitemap.len(),
        news = state.news.len(),
        read = counts.read,
        navigation = counts.navigation,
        unchanged = counts.unchanged,
        norms = counts.norms,
        news_written = counts.news,
        models = counts.models,
        definitions = counts.definitions,
        empty = counts.empty,
        publications = counts.publications,
        gone = counts.gone,
        errors = counts.errors,
        slugged,
        dry_run,
        "cnil"
    );
    Ok(())
}

/// The news listing down to the first page holding an item a run before read, every page with `full`.
async fn read_news_listing(
    client: &CnilClient,
    state: &mut State,
    seen: &mut HashSet<String>,
    full: bool,
) -> Result<Vec<String>> {
    let known_before = state.news.clone();
    let mut listed = Vec::new();
    for page in 0.. {
        let path = match page {
            0 => NEWS_LISTING.to_string(),
            n => format!("{NEWS_LISTING}?page={n}"),
        };
        let html = match client.page(&path).await? {
            Fetched::Page { html, .. } => html,
            Fetched::Gone => break,
            Fetched::Failed(status) => bail!("cnil: {path} answered {status}"),
        };
        seen.insert(path);
        let items = cnil_news_listing(&html);
        if items.is_empty() {
            break;
        }
        let known = items.iter().any(|(uid, _)| known_before.contains(uid));
        for (uid, path) in items {
            state.news.insert(uid);
            listed.push(path);
        }
        if known && !full {
            break;
        }
    }
    Ok(listed)
}

/// Writes the page's publication, and its text of the norms when `norm`.
async fn write(
    repo: &DecisionRepository<'_>,
    page: &CnilPage,
    url: &str,
    nature: &str,
    norm: bool,
    date: NaiveDate,
    today: NaiveDate,
) -> Result<u64> {
    let body = format!(
        "{}\n\nSource : CNIL, {url}, page lue le {}, licence CC BY-ND 4.0 ({LICENCE}).",
        page.body,
        today.format("%d/%m/%Y")
    );
    let written = repo
        .upsert_publications(
            SITE_EDITION,
            &[PublicationRow {
                text_uid: page.uid.clone(),
                journal_code: JOURNAL.to_string(),
                nature: Some(nature.to_string()),
                nor: None,
                title: page.title.clone(),
                date_texte: None,
                date_publi: page.date.as_ref().map(|_| date),
                url: url.to_string(),
                body: (!page.body.is_empty()).then(|| body.clone()),
            }],
        )
        .await
        .map_err(|e| anyhow!("upsert_publications {}: {e}", page.uid))?;
    if !norm {
        return Ok(written);
    }
    repo.upsert_legal_text(&LegalTextRow {
        text_uid: page.uid.clone(),
        jurisdiction: "FR".to_string(),
        title: page.title.clone(),
        title_key: lj_extract::extract::normalize_instrument(&page.title),
        nature: NATURE.to_string(),
        last_modified: Some(date),
        date_texte: None,
        date_publi: Some(date),
        eli: None,
        nor: None,
        instrument_key: None,
        status: Some("VIGUEUR".to_string()),
    })
    .await
    .map_err(|e| anyhow!("upsert_legal_text {}: {e}", page.uid))?;
    repo.write_text_bodies("cnil_site", &[(page.uid.clone(), body)], BodyWrite::Replace)
        .await
        .map_err(|e| anyhow!("write_text_bodies {}: {e}", page.uid))?;
    Ok(written)
}

/// `2026-07-30T11:32Z` → its day.
fn lastmod_day(lastmod: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(lastmod.get(..10)?, "%Y-%m-%d").ok()
}

fn load(path: &Path) -> Result<State> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(anyhow!("{}: {e}", path.display())),
    }
}

fn save(path: &Path, state: &State) -> Result<()> {
    std::fs::create_dir_all(path.parent().expect("the state file sits in a directory"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(state)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
