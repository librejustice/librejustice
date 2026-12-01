//! A curated text's scan, read by the OCR from the bucket for a sourcing script to cut.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use lj_store::repository::DecisionRepository;
use serde_json::Value;

use crate::config::Settings;
use crate::ocr::{self, Ocr};

/// An answer the bucket keeps beside the PDF is read again without calling the OCR.
pub async fn ocr_pdf(key: &str, out: &Path, tenant: &str) -> Result<()> {
    let settings = Settings::from_env()?;
    let bucket = settings.bucket()?;
    let stem = key
        .strip_suffix(".pdf")
        .ok_or_else(|| anyhow!("{key}: not a PDF's key"))?;
    let answer = lj_bucket::key::ocr(stem);
    let text = match ocr::kept::<Vec<Value>>(&bucket, &answer).await? {
        Some(pages) => ocr::text(&pages),
        None => {
            let Some(pdf) = bucket.get(key).await? else {
                bail!("{key}: not in the bucket");
            };
            let pool = lj_pg::db::build_pool(&settings.db_url, 1)
                .map_err(|e| anyhow!("build_pool: {e}"))?;
            let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
            let repo = DecisionRepository::new(&conn);
            let Some(reader) = Ocr::tenants(&repo, tenant).await? else {
                bail!("no Vibe key in the pool for the tenants {tenant:?}");
            };
            let reading = reader.document_kept(&bucket, &answer, &pdf, stem).await;
            reader.park_spent(&repo).await?;
            let reading = reading?;
            if !reading.refused.is_empty() {
                bail!(
                    "{key}: pages {:?} invented on twice, run again",
                    reading.refused
                );
            }
            reading.text()
        }
    };
    std::fs::write(out, &text)?;
    tracing::info!(key, chars = text.len(), out = %out.display(), "ocr-pdf: written");
    Ok(())
}
