//! The withdrawn BOFiP documents: each one's last version before, read from bofip.impots.gouv.fr.

use std::path::Path;

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use lj_sources::bofip::{BofipDoc, BofipItem, BofipSiteClient, Paragraph, SiteVersion};
use lj_store::repository::{DecisionRepository, Fraicheur, LegalArticleRow};

use crate::config::Settings;

use super::bofip::date;
use super::visits;

/// The paragraphs a withdrawal closed, a source the daily sync of the export does not purge.
const SOURCE: &str = "bofip-retired";

enum Retired {
    Loaded(usize),
    WithoutParagraphs,
    Unlisted,
    Gone,
}

#[derive(Default)]
struct Tally {
    loaded: usize,
    paragraphs: usize,
    without_paragraphs: usize,
    unlisted: usize,
    gone: usize,
}

/// Reads at most `limit` withdrawn documents of the export not visited since their withdrawal.
pub async fn sync_bofip_retired(limit: Option<usize>) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = BofipSiteClient::new(&settings.egress_proxy)?;
    let export = lj_sources::bofip::vigueur_export(&settings.cache_dir().join("bofip"));
    let withdrawn = tokio::task::spawn_blocking(move || withdrawn_docs(&export))
        .await
        .map_err(|e| anyhow!("bofip export task: {e}"))??;
    let path = settings.state_dir.join("ingest/bofip-retired/visited.json");
    let mut visited = visits::read(&path)?;
    let due: Vec<&BofipDoc> = withdrawn
        .iter()
        .filter(|d| visited.get(&d.identifiant) != Some(&d.debut_de_validite))
        .collect();
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let today = chrono::Utc::now().date_naive();
    let read = limit.unwrap_or(due.len()).min(due.len());
    let mut tally = Tally::default();
    for doc in &due[..read] {
        match retire(&client, &repo, doc, today).await? {
            Retired::Loaded(n) => {
                tally.loaded += 1;
                tally.paragraphs += n;
            }
            Retired::WithoutParagraphs => tally.without_paragraphs += 1,
            Retired::Unlisted => tally.unlisted += 1,
            Retired::Gone => tally.gone += 1,
        }
        visited.insert(doc.identifiant.clone(), doc.debut_de_validite.clone());
        visits::write(&path, &visited)?;
    }
    let (ranked_texts, _) = repo
        .refresh_reading_ranks()
        .await
        .map_err(|e| anyhow!("refresh_reading_ranks: {e}"))?;
    tracing::warn!(
        withdrawn = withdrawn.len(),
        due = due.len(),
        read,
        loaded = tally.loaded,
        paragraphs = tally.paragraphs,
        without_paragraphs = tally.without_paragraphs,
        unlisted = tally.unlisted,
        gone = tally.gone,
        ranked_texts,
        "bofip-retired sync done"
    );
    Ok(())
}

/// The export's withdrawn documents; an unreadable record is the daily sync's to report.
fn withdrawn_docs(path: &Path) -> Result<Vec<BofipDoc>> {
    use std::io::BufRead;
    let current = lj_sources::bofip::current_lines(path)
        .map_err(|e| anyhow!("reading {}: {e}", path.display()))?;
    let file = std::fs::File::open(path).map_err(|e| anyhow!("opening {}: {e}", path.display()))?;
    let mut docs = Vec::new();
    for (line, kept) in std::io::BufReader::new(file).lines().zip(current) {
        let line = line?;
        if !kept || line.trim().is_empty() {
            continue;
        }
        if let Ok(BofipItem::Doc(doc)) = lj_sources::bofip::parse_bofip_record(&line) {
            if lj_sources::bofip::withdrawn(&doc.body) {
                docs.push(doc);
            }
        }
    }
    Ok(docs)
}

/// The newest version before the withdrawal that withdraws nothing, closed before its successor.
async fn retire(
    client: &BofipSiteClient,
    repo: &DecisionRepository<'_>,
    doc: &BofipDoc,
    today: NaiveDate,
) -> Result<Retired> {
    let withdrawal = date(&doc.debut_de_validite)?;
    let permalien = doc
        .permalien
        .as_deref()
        .ok_or_else(|| anyhow!("bofip {}: permalien absent", doc.identifiant))?;
    let Some(page) = client.page(permalien).await? else {
        return Ok(Retired::Gone);
    };
    let versions = lj_sources::bofip::site_versions(&page)?;
    let mut end = withdrawal;
    for version in versions.iter().rev().filter(|v| v.from < withdrawal) {
        let Some(page) = client.page(&version.url).await? else {
            return Ok(Retired::Gone);
        };
        let Some((text, paragraphs)) = lj_sources::bofip::site_document(&page) else {
            return Ok(Retired::Gone);
        };
        if lj_sources::bofip::withdrawn(&text) {
            end = version.from;
            continue;
        }
        if paragraphs.is_empty() {
            return Ok(Retired::WithoutParagraphs);
        }
        let n = paragraphs.len();
        write_version(repo, doc, version, end, paragraphs, today).await?;
        return Ok(Retired::Loaded(n));
    }
    Ok(Retired::Unlisted)
}

async fn write_version(
    repo: &DecisionRepository<'_>,
    doc: &BofipDoc,
    version: &SiteVersion,
    end: NaiveDate,
    paragraphs: Vec<Paragraph>,
    today: NaiveDate,
) -> Result<()> {
    let date_fin = end
        .pred_opt()
        .ok_or_else(|| anyhow!("bofip {}: no day before {end}", doc.identifiant))?;
    let stamp = version.from.format("%Y%m%d");
    for (i, p) in paragraphs.into_iter().enumerate() {
        let row = LegalArticleRow {
            text_uid: doc.identifiant.clone(),
            num_key: lj_norm::article_key::identity_key(&p.num),
            source_uid: format!("{}-{stamp}#{}", doc.identifiant, p.num),
            num: p.num,
            position: Some(i as i32),
            title_path: Some(doc.titre.clone()),
            status: "ABROGE".to_string(),
            date_debut: Some(version.from),
            date_fin: Some(date_fin),
            content_checksum: xxhash_rust::xxh3::xxh3_64(p.texte.as_bytes()),
            texte: (!p.texte.is_empty()).then_some(p.texte),
            texte_original: None,
            lang_original: None,
            translation: "officiel".to_string(),
            nota: None,
            source: SOURCE.to_string(),
            source_url: Some(version.url.clone()),
            source_asof: Some(today),
            source_upstream_url: None,
        };
        repo.upsert_legal_article(&row, Fraicheur::Autoritaire)
            .await
            .map_err(|e| anyhow!("upsert_legal_article {}: {e}", row.source_uid))?;
    }
    Ok(())
}
