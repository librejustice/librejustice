//! The company agreements of the DILA's ACCO base, each a `legal_text` with its row here.

use std::collections::HashMap;

use chrono::NaiveDate;

use super::DecisionRepository;
use crate::error::Result;

#[derive(Debug, Clone)]
pub struct CompanyAgreementRow {
    pub text_uid: String,
    pub deposit_number: String,
    pub siret: String,
    pub company: String,
    pub ape: Option<String>,
    pub sector: Option<String>,
    pub idcc: Option<String>,
    pub whole: bool,
    pub themes: Vec<String>,
    pub unions: Vec<String>,
    pub deposited: NaiveDate,
    pub signed: NaiveDate,
    pub effective: Option<NaiveDate>,
    pub ends: Option<NaiveDate>,
    pub updated: NaiveDate,
}

impl DecisionRepository<'_> {
    /// The update date each held agreement among `uids` was written with.
    #[tracing::instrument(name = "db.company_agreement_updates", skip_all, fields(db.system = "postgresql"))]
    pub async fn company_agreement_updates(
        &self,
        uids: &[String],
    ) -> Result<HashMap<String, NaiveDate>> {
        let rows = self
            .conn
            .query(
                "SELECT text_uid, updated FROM company_agreement WHERE text_uid = ANY($1)",
                &[&uids],
            )
            .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// Writes each agreement's row, and ends its body piece at its term.
    #[tracing::instrument(name = "db.upsert_company_agreements", skip_all, fields(db.system = "postgresql"))]
    pub async fn upsert_company_agreements(&self, rows: &[CompanyAgreementRow]) -> Result<u64> {
        let mut written = 0;
        for r in rows {
            written += self
                .conn
                .execute(
                    "INSERT INTO company_agreement
                       (text_uid, deposit_number, siret, company, ape, sector, idcc, whole,
                        themes, unions, deposited, signed, effective, ends, updated)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
                     ON CONFLICT (text_uid) DO UPDATE SET
                       deposit_number = EXCLUDED.deposit_number, siret = EXCLUDED.siret,
                       company = EXCLUDED.company, ape = EXCLUDED.ape, sector = EXCLUDED.sector,
                       idcc = EXCLUDED.idcc, whole = EXCLUDED.whole, themes = EXCLUDED.themes,
                       unions = EXCLUDED.unions, deposited = EXCLUDED.deposited,
                       signed = EXCLUDED.signed, effective = EXCLUDED.effective,
                       ends = EXCLUDED.ends, updated = EXCLUDED.updated",
                    &[
                        &r.text_uid,
                        &r.deposit_number,
                        &r.siret,
                        &r.company,
                        &r.ape,
                        &r.sector,
                        &r.idcc,
                        &r.whole,
                        &r.themes,
                        &r.unions,
                        &r.deposited,
                        &r.signed,
                        &r.effective,
                        &r.ends,
                        &r.updated,
                    ],
                )
                .await?;
            self.conn
                .execute(
                    "UPDATE legal_article SET date_fin = $2
                     WHERE text_uid = $1 AND num_key = 'body'
                       AND date_fin IS DISTINCT FROM $2",
                    &[&r.text_uid, &r.ends],
                )
                .await?;
        }
        Ok(written)
    }
}
