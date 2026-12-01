//! A journal-only country's texts and their articles, read for the deriver,
//! and the states it derives, written apart from `legal_article`.

use super::DecisionRepository;
use crate::error::Result;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountryText {
    pub text_uid: String,
    pub title: String,
    pub published: Option<NaiveDate>,
    pub signed: Option<NaiveDate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CountryArticle {
    pub text_uid: String,
    pub num: String,
    pub num_key: String,
    pub texte: String,
}

impl DecisionRepository<'_> {
    pub async fn country_texts(&self, jurisdiction: &str) -> Result<Vec<CountryText>> {
        let rows = self
            .conn
            .query(
                "SELECT text_uid, title, date_publi, date_texte FROM legal_text
                 WHERE jurisdiction = $1 ORDER BY text_uid",
                &[&jurisdiction],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| CountryText {
                text_uid: r.get(0),
                title: r.get::<_, Option<String>>(1).unwrap_or_default(),
                published: r.get(2),
                signed: r.get(3),
            })
            .collect())
    }

    /// The first version of each article of `uids`, in each text's order.
    pub async fn country_articles(&self, uids: &[&str]) -> Result<Vec<CountryArticle>> {
        let rows = self
            .conn
            .query(
                "SELECT text_uid, num, num_key, texte FROM (
                   SELECT DISTINCT ON (a.text_uid, a.num_key) a.text_uid, a.num, a.num_key, a.texte, a.position
                   FROM legal_article a
                   WHERE a.text_uid = ANY($1) AND a.kind = 'article'
                   ORDER BY a.text_uid, a.num_key, a.date_debut) s
                 ORDER BY text_uid, position",
                &[&uids],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| CountryArticle {
                text_uid: r.get(0),
                num: r.get::<_, Option<String>>(1).unwrap_or_default(),
                num_key: r.get(2),
                texte: r.get::<_, Option<String>>(3).unwrap_or_default(),
            })
            .collect())
    }
}

/// A state of an article derived from an act, or the stop that ends its
/// derivation.
#[derive(Debug, Clone)]
pub struct DerivedStateWrite {
    pub text_uid: String,
    pub num_key: String,
    pub seq: i16,
    pub starts_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
    /// `received`, `computed` or `unknown`.
    pub start_origin: &'static str,
    /// `wording`, `repealed` or `stopped`.
    pub state: &'static str,
    pub wording: Option<String>,
    pub stop_reason: Option<String>,
    pub act_uid: String,
    pub act_article: String,
}

impl DecisionRepository<'_> {
    /// A jurisdiction's derived states, replaced whole in one transaction.
    pub async fn replace_derived_states(
        &self,
        jurisdiction: &str,
        deriver: &str,
        rows: &[DerivedStateWrite],
    ) -> Result<u64> {
        self.conn.batch_execute("BEGIN").await?;
        match self.write_derived_states(jurisdiction, deriver, rows).await {
            Ok(n) => {
                self.conn.batch_execute("COMMIT").await?;
                Ok(n)
            }
            Err(e) => {
                let _ = self.conn.batch_execute("ROLLBACK").await;
                Err(e)
            }
        }
    }

    async fn write_derived_states(
        &self,
        jurisdiction: &str,
        deriver: &str,
        rows: &[DerivedStateWrite],
    ) -> Result<u64> {
        self.conn
            .execute(
                "DELETE FROM legal_article_derived WHERE jurisdiction = $1",
                &[&jurisdiction],
            )
            .await?;
        let mut n = 0;
        for chunk in rows.chunks(5000) {
            let col =
                |f: fn(&DerivedStateWrite) -> &str| -> Vec<&str> { chunk.iter().map(f).collect() };
            let opt = |f: fn(&DerivedStateWrite) -> Option<&str>| -> Vec<Option<&str>> {
                chunk.iter().map(f).collect()
            };
            let seqs: Vec<i16> = chunk.iter().map(|r| r.seq).collect();
            let starts: Vec<Option<NaiveDate>> = chunk.iter().map(|r| r.starts_on).collect();
            let ends: Vec<Option<NaiveDate>> = chunk.iter().map(|r| r.ends_on).collect();
            n += self
                .conn
                .execute(
                    "INSERT INTO legal_article_derived
                         (jurisdiction, deriver, text_uid, num_key, seq, starts_on, ends_on,
                          start_origin, state, wording, stop_reason, act_uid, act_article)
                     SELECT $1, $2, u, k, s, b, e, o, st, w, r, a, aa
                     FROM unnest($3::text[], $4::text[], $5::int2[], $6::date[], $7::date[],
                                 $8::text[], $9::text[], $10::text[], $11::text[], $12::text[],
                                 $13::text[])
                          AS t(u, k, s, b, e, o, st, w, r, a, aa)",
                    &[
                        &jurisdiction,
                        &deriver,
                        &col(|r| &r.text_uid),
                        &col(|r| &r.num_key),
                        &seqs,
                        &starts,
                        &ends,
                        &col(|r| r.start_origin),
                        &col(|r| r.state),
                        &opt(|r| r.wording.as_deref()),
                        &opt(|r| r.stop_reason.as_deref()),
                        &col(|r| &r.act_uid),
                        &col(|r| &r.act_article),
                    ],
                )
                .await?;
        }
        Ok(n)
    }
}
