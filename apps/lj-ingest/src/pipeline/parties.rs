//! A decision's actors: the full resolution passes. The write itself happens
//! with the extraction (`update_extracted_fields`, ingest).

use crate::config::Settings;
use anyhow::{anyhow, Result};
use lj_store::repository::DecisionRepository;

/// Resolution of pending actors. Default (weekly): the normalised-firm pass alone,
/// the only one without an at-write twin, then the directory recount. `--full`:
/// every full pass, once after a SIRENE/RNA reload.
pub async fn relink_parties(full: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    relink_with(&DecisionRepository::new(&conn), full).await
}

pub(crate) async fn relink_with(repo: &DecisionRepository<'_>, full: bool) -> Result<()> {
    let linked = if full {
        repo.resolve_pending_parties().await?
    } else {
        repo.resolve_pending_cabinets().await?
    };
    let (total, resolved, siren, rna, cnb, oacc) = repo.actor_stats().await?;
    tracing::info!(
        linked,
        total,
        resolved,
        siren,
        rna,
        cnb,
        oacc,
        "parties: resolution"
    );
    println!(
        "actors: {total}, {resolved} linked \
         ({siren} siren:, {rna} rna:, {cnb} cnb:, {oacc} oacc:), {linked} by this pass."
    );
    let annuaire = repo.refresh_annuaire().await?;
    tracing::info!(annuaire, "annuaire: counters refreshed");
    println!("annuaire: {annuaire} entities with litigation.");
    Ok(())
}

/// Re-judges the legal-person links by the guards of new links, `chunk` decision ids
/// per transaction from `from`, and stops before a chunk once `minutes` have run; the
/// log names the id to resume from. The directory recount follows the last chunk.
pub async fn rejudge_parties(from: i64, chunk: i64, minutes: u64) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let last = repo.decision_actors_max_id().await?;
    let started = std::time::Instant::now();
    let budget = std::time::Duration::from_secs(minutes * 60);
    let (mut lo, mut changed) = (from, 0u64);
    while lo <= last {
        if started.elapsed() >= budget {
            tracing::warn!(
                resume_from = lo,
                last,
                changed,
                "parties rejudge: out of time"
            );
            println!("parties rejudge: {changed} links changed, resume with --from {lo}.");
            return Ok(());
        }
        let t = std::time::Instant::now();
        let n = repo.rejudge_party_links(lo, lo + chunk).await?;
        changed += n;
        tracing::info!(
            from = lo,
            to = lo + chunk,
            last,
            changed = n,
            secs = t.elapsed().as_secs(),
            "parties rejudge: chunk"
        );
        lo += chunk;
    }
    tracing::warn!(changed, "parties rejudge: done");
    let annuaire = repo.refresh_annuaire().await?;
    println!("parties rejudge: {changed} links changed, {annuaire} entities with litigation.");
    Ok(())
}
