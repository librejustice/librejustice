//! Morocco's Bulletin officiel scans, issue by issue: the PDF and Mistral's answer kept in the bucket.

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use lj_bucket::key;
use lj_sources::sgg::{BoEdition, SggClient};
use lj_store::repository::DecisionRepository;

use crate::config::Settings;
use crate::ocr::Ocr;

/// The issues dated within `years`, oldest first, `per_minute` pages a minute, until `pages` are
/// read or every Vibe key is refused, an issue whose account was refused midway left for a later
/// run. An issue already read whose PDF the bucket lacks has it fetched and kept, Mistral left
/// uncalled.
pub async fn sync_bo_ma(
    edition: BoEdition,
    years: RangeInclusive<i32>,
    pages: usize,
    per_minute: u64,
    ocr_tenant: &str,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let Some(ocr) = Ocr::tenants(&repo, ocr_tenant).await? else {
        bail!("no Vibe key in the pool for the tenants {ocr_tenant:?}");
    };
    let bucket = settings.bucket()?;
    let client = SggClient::new(&settings.egress_proxy)?;
    let mut issues: Vec<_> = client
        .issues(edition)
        .await?
        .into_iter()
        .filter(|i| i.day[..4].parse().is_ok_and(|y: i32| years.contains(&y)))
        .collect();
    issues.sort_by(|a, b| (&a.day, &a.number).cmp(&(&b.day, &b.number)));
    let started = Instant::now();
    let (mut kept, mut filed, mut issues_read, mut read, mut refused, mut left) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for issue in &issues {
        if read >= pages || ocr.spent() {
            break;
        }
        let file = format!("sgg/{}/{}", edition.code(), issue.number);
        let answer = key::ocr(&file);
        let answered = bucket.contains(&answer).await?;
        if answered && bucket.contains(&file).await? {
            kept += 1;
            continue;
        }
        let Some(pdf) = client.pdf(issue).await? else {
            tracing::warn!(
                issue = issue.number,
                url = issue.url,
                "bo: the SGG serves no PDF for a listed issue"
            );
            continue;
        };
        bucket.put(&file, pdf.clone()).await?;
        if answered {
            filed += 1;
            continue;
        }
        let label = format!("bo-{}-{}", edition.code(), issue.number);
        let reading = match ocr.document_kept(&bucket, &answer, &pdf, &label).await {
            Ok(reading) => reading,
            Err(e) if ocr.spent() => {
                tracing::warn!(issue = issue.number, error = %e, "bo: every Vibe key refused, stopping");
                break;
            }
            Err(e) if ocr.refused() => {
                tracing::warn!(issue = issue.number, error = %e, "bo: a Vibe key refused, the issue left for a later run");
                ocr.park_spent(&repo).await?;
                left += 1;
                continue;
            }
            Err(e) => return Err(e),
        };
        ocr.park_spent(&repo).await?;
        issues_read += 1;
        read += reading.pages.len();
        refused += reading.refused.len();
        tracing::info!(
            edition = edition.code(),
            issue = issue.number,
            day = issue.day,
            pages = reading.pages.len(),
            refused = reading.refused.len(),
            "bo: issue read"
        );
        let due = Duration::from_secs(read as u64 * 60 / per_minute);
        tokio::time::sleep(due.saturating_sub(started.elapsed())).await;
    }
    ocr.park_spent(&repo).await?;
    tracing::info!(
        edition = edition.code(),
        listed = issues.len(),
        kept,
        filed,
        issues_read,
        pages = read,
        refused,
        left,
        key_refused = ocr.refused(),
        keys_spent = ocr.spent(),
        "bo: run done"
    );
    Ok(())
}
