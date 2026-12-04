//! The Code du travail numérique's own pages into `legal_text` `FICHE_PRATIQUE`, with their edges.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use lj_norm::article_key::identity_key;
use lj_norm::text_identity::{legifrance_id, IdKind};
use lj_parse::{ctn_code_article, ctn_sitemap, parse_ctn_page, CtnPage, SheetReference, CTN_SITE};
use lj_sources::ctn::CtnClient;
use lj_store::repository::{
    BodyWrite, DecisionRepository, LegalLinkOwner, LegalLinkRow, LegalTextRow,
};

use crate::config::Settings;

use super::service_public::reference_edges;
use super::visits;

const NATURE: &str = "FICHE_PRATIQUE";
const UID_PREFIX: &str = "ctn_";
const CODE_DU_TRAVAIL: &str = "LEGITEXT000006072050";

/// Reading time of a daily run; `full` reads every page.
const DAILY_BUDGET: Duration = Duration::from_secs(600);

const CHECKPOINT: usize = 100;
const FAILED_IN_A_ROW: usize = 10;

fn text_uid(url: &str) -> Option<String> {
    let path = url.strip_prefix(CTN_SITE)?.trim_start_matches('/');
    Some(format!("{UID_PREFIX}{}", path.replace('/', "_")))
}

#[derive(Default)]
struct Tally {
    written: usize,
    copies: usize,
    gone: usize,
    refused: usize,
    failed: usize,
    links: u64,
}

/// Reads the pages whose sitemap date moved since their last visit, ten minutes of them unless
/// `full`, and turns `ABROGE` the ones the sitemap no longer lists.
pub async fn sync_ctn(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = CtnClient::new(&settings.egress_proxy)?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if !repo.court_site_lock("ctn").await? {
        tracing::info!("ctn: another run holds the lock");
        return Ok(());
    }
    let listed = ctn_sitemap(&client.sitemap().await?);
    if listed.is_empty() {
        bail!("ctn: the sitemap lists none of the pages read");
    }
    let path = settings.state_dir.join("ingest/ctn/visited.json");
    let mut visited = visits::read(&path)?;
    let due: Vec<&(String, String)> = listed
        .iter()
        .filter(|(url, lastmod)| visited.get(url) != Some(lastmod))
        .collect();
    tracing::info!(listed = listed.len(), due = due.len(), "ctn: sitemap read");

    let started = Instant::now();
    let mut tally = Tally::default();
    let mut pages: Vec<CtnPage> = Vec::new();
    let mut in_a_row = 0;
    let mut read = 0;
    for (url, lastmod) in &due {
        if !full && started.elapsed() >= DAILY_BUDGET {
            break;
        }
        read += 1;
        let html = match client.page(url).await {
            Ok(html) => {
                in_a_row = 0;
                html
            }
            Err(e) => {
                in_a_row += 1;
                tally.failed += 1;
                tracing::warn!(url, error = %e, "ctn: page not read, asked again next run");
                if in_a_row >= FAILED_IN_A_ROW {
                    bail!("ctn: {in_a_row} pages in a row not read, last: {e}");
                }
                continue;
            }
        };
        match html.map(|html| parse_ctn_page(url, &html)) {
            None => tally.gone += 1,
            Some(Ok(None)) => tally.copies += 1,
            Some(Ok(Some(page))) => pages.push(page),
            Some(Err(e)) => {
                tally.refused += 1;
                tracing::warn!(url, error = %e, "ctn: page refused");
            }
        }
        visited.insert(url.clone(), lastmod.clone());
        if read % CHECKPOINT == 0 {
            write_pages(&repo, std::mem::take(&mut pages), &mut tally).await?;
            visits::write(&path, &visited)?;
        }
    }
    write_pages(&repo, pages, &mut tally).await?;
    visits::write(&path, &visited)?;

    let kept: Vec<String> = listed.iter().filter_map(|(url, _)| text_uid(url)).collect();
    let retired = repo
        .retire_legal_texts_except(NATURE, UID_PREFIX, &kept)
        .await
        .map_err(|e| anyhow!("retire_legal_texts_except: {e}"))?;
    let slugged = super::slugs::assign_text_slugs(&repo).await?;
    tracing::warn!(
        listed = listed.len(),
        due = due.len(),
        read,
        written = tally.written,
        service_public_copies = tally.copies,
        gone = tally.gone,
        refused = tally.refused,
        failed = tally.failed,
        links = tally.links,
        retired,
        slugged,
        "ctn sync done"
    );
    Ok(())
}

async fn write_pages(
    repo: &DecisionRepository<'_>,
    pages: Vec<CtnPage>,
    tally: &mut Tally,
) -> Result<()> {
    if pages.is_empty() {
        return Ok(());
    }
    let ids = |kind: IdKind| -> Vec<String> {
        pages
            .iter()
            .flat_map(|p| &p.references)
            .filter_map(|r| match legifrance_id(&r.url) {
                Some((k, id)) if k == kind => Some(id.to_string()),
                _ => None,
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect()
    };
    let articles = repo
        .articles_by_source_uids(&ids(IdKind::Article))
        .await
        .map_err(|e| anyhow!("articles_by_source_uids: {e}"))?;
    let sections = repo
        .section_articles(&ids(IdKind::Section), chrono::Utc::now().date_naive())
        .await
        .map_err(|e| anyhow!("section_articles: {e}"))?;

    let mut edges = Vec::with_capacity(pages.len());
    for page in &pages {
        let row = text_row(page)?;
        repo.upsert_legal_text(&row)
            .await
            .map_err(|e| anyhow!("upsert_legal_text {}: {e}", row.text_uid))?;
        repo.write_text_bodies(
            "ctn",
            &[(row.text_uid.clone(), page.body.clone())],
            BodyWrite::Replace,
        )
        .await
        .map_err(|e| anyhow!("write_text_bodies {}: {e}", row.text_uid))?;
        let links: Vec<LegalLinkRow> = page
            .references
            .iter()
            .flat_map(|r| match ctn_code_article(&r.url) {
                Some(num) => vec![code_article(r, num)],
                None => reference_edges(r, &articles, &sections),
            })
            .collect();
        edges.push((
            LegalLinkOwner {
                text_uid: row.text_uid,
                num_key: String::new(),
                date_debut: None,
            },
            links,
        ));
    }
    tally.links += repo
        .replace_legal_links(&edges)
        .await
        .map_err(|e| anyhow!("replace_legal_links: {e}"))?;
    tally.written += pages.len();
    Ok(())
}

fn text_row(page: &CtnPage) -> Result<LegalTextRow> {
    let url = page.url();
    let updated = chrono::NaiveDate::from_ymd_opt(
        page.updated.year().into(),
        page.updated.month() as u32,
        page.updated.day() as u32,
    )
    .ok_or_else(|| anyhow!("{url}: date {}", page.updated))?;
    Ok(LegalTextRow {
        text_uid: text_uid(&url).ok_or_else(|| anyhow!("{url}: not a page of {CTN_SITE}"))?,
        jurisdiction: "FR".to_string(),
        title: page.title.clone(),
        title_key: lj_extract::extract::normalize_instrument(&page.title),
        nature: NATURE.to_string(),
        last_modified: Some(updated),
        date_texte: None,
        date_publi: Some(updated),
        eli: None,
        nor: None,
        instrument_key: None,
        status: Some("VIGUEUR".to_string()),
    })
}

/// An article of the Code du travail the site links by its own page rather than Légifrance's.
fn code_article(reference: &SheetReference, num: String) -> LegalLinkRow {
    LegalLinkRow {
        typelien: "CITATION".to_string(),
        verb: "cite".to_string(),
        direction: "outgoing".to_string(),
        target_kind: "article".to_string(),
        target_uid: None,
        target_text_uid: Some(CODE_DU_TRAVAIL.to_string()),
        target_num_key: Some(identity_key(&num)),
        target_num: Some(num),
        target_nature: None,
        target_label: reference.title.clone(),
        target_date: None,
        target_nor: None,
    }
}
