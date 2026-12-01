//! The commentary and documentary file the Conseil constitutionnel links from its decision pages.

use anyhow::{anyhow, Result};
use lj_parse::{cc_annexes_source_fields, CcAnnexKind};
use lj_sources::cc_site::CcClient;
use lj_store::repository::DecisionRepository;

use crate::config::Settings;

/// The latest commentary on 30/11/2026 was of a decision of 17/04/2026: a page without one is
/// read again every [`AGAIN_DAYS`] while its decision is this young.
const RECENT_DAYS: i32 = 730;
const AGAIN_DAYS: i32 = 7;

/// Writes the annexes of each page the queue names, `limit` at most, a page linking none included.
pub async fn sync_cc_commentaries(limit: Option<usize>) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = CcClient::through(&settings.egress_proxy)?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);

    let queue = repo
        .cc_commentary_queue(
            RECENT_DAYS,
            AGAIN_DAYS,
            limit.map_or(i64::MAX, |l| l as i64),
        )
        .await?;
    let (mut commented, mut documented, mut bare, mut missing) = (0usize, 0usize, 0usize, 0usize);
    for (id, public_id, page) in &queue {
        let annexes = match client.annexes(page).await {
            Ok(Some(annexes)) => {
                let has = |kind| annexes.iter().any(|a| a.kind == kind);
                if has(CcAnnexKind::Commentary) {
                    commented += 1;
                } else {
                    bare += 1;
                }
                documented += usize::from(has(CcAnnexKind::DocumentaryFile));
                annexes
            }
            Ok(None) => {
                missing += 1;
                Vec::new()
            }
            Err(error) => {
                tracing::warn!(page, %error, "cc commentary: the site does not answer, run stopped until the next");
                break;
            }
        };
        let fields = cc_annexes_source_fields(page, &annexes);
        let checksum = format!(
            "{:016x}",
            xxhash_rust::xxh3::xxh3_64(&serde_json::to_vec(&fields)?)
        );
        repo.upsert_decision_source(
            *id,
            &format!("cc-commentary/{public_id}"),
            &checksum,
            "json",
            &fields,
        )
        .await?;
    }
    tracing::info!(
        queued = queue.len(),
        commented,
        documented,
        bare,
        missing,
        "sync-cc-commentaries done"
    );
    Ok(())
}
