//! `legal_article_text`, an article version's text in each language other than its `texte`'s.

use std::collections::HashMap;

use super::DecisionRepository;
use crate::error::{Result, StoreError};

/// One version's text in one language, as its source states it.
pub struct ArticleLanguageWrite {
    pub article_id: i64,
    pub text_status: String,
    pub texte: String,
    pub title_path: Option<String>,
    pub content_checksum: i64,
}

/// One version's text in the language asked.
pub struct ArticleLanguageText {
    pub text_status: String,
    pub texte: String,
    pub title_path: Option<String>,
}

impl DecisionRepository<'_> {
    /// Sets the texts of `text_uid` in `language` to `rows` in one statement, a version
    /// absent from `rows` losing its text in that language. Returns the rows written.
    #[tracing::instrument(name = "db.replace_language_texts", skip(self, rows), fields(db.system = "postgresql", rows = rows.len()))]
    pub async fn replace_language_texts(
        &self,
        text_uid: &str,
        language: &str,
        rows: &[ArticleLanguageWrite],
    ) -> Result<u64> {
        let ids: Vec<i64> = rows.iter().map(|r| r.article_id).collect();
        let owned: i64 = self
            .conn
            .query_one(
                "SELECT count(*) FROM legal_article
                 WHERE id = ANY($1) AND text_uid = $2 AND language <> $3",
                &[&ids, &text_uid, &language],
            )
            .await?
            .get(0);
        if owned as usize != ids.len() {
            return Err(StoreError::Invalid(format!(
                "{} of {} texts in {language} are not versions of {text_uid} in another language",
                ids.len() - owned as usize,
                ids.len()
            )));
        }
        let statuses: Vec<&str> = rows.iter().map(|r| r.text_status.as_str()).collect();
        let textes: Vec<&str> = rows.iter().map(|r| r.texte.as_str()).collect();
        let paths: Vec<Option<&str>> = rows.iter().map(|r| r.title_path.as_deref()).collect();
        let checksums: Vec<i64> = rows.iter().map(|r| r.content_checksum).collect();
        Ok(self
            .conn
            .execute(
                "WITH r AS (
                     SELECT * FROM unnest($3::bigint[], $4::text[], $5::text[], $6::text[], $7::bigint[])
                         AS r(article_id, text_status, texte, title_path, content_checksum)
                 ), gone AS (
                     DELETE FROM legal_article_text t USING legal_article a
                     WHERE a.id = t.article_id AND a.text_uid = $1 AND t.language = $2
                       AND t.article_id NOT IN (SELECT article_id FROM r)
                 )
                 INSERT INTO legal_article_text
                     (article_id, language, text_status, texte, title_path, content_checksum)
                 SELECT article_id, $2, text_status, texte, title_path, content_checksum FROM r
                 ON CONFLICT (article_id, language) DO UPDATE SET
                     text_status = EXCLUDED.text_status, texte = EXCLUDED.texte,
                     title_path = EXCLUDED.title_path, content_checksum = EXCLUDED.content_checksum
                 WHERE (legal_article_text.text_status, legal_article_text.texte,
                        legal_article_text.title_path, legal_article_text.content_checksum)
                       IS DISTINCT FROM (EXCLUDED.text_status, EXCLUDED.texte,
                                         EXCLUDED.title_path, EXCLUDED.content_checksum)",
                &[&text_uid, &language, &ids, &statuses, &textes, &paths, &checksums],
            )
            .await?)
    }

    /// The texts in `language` of the versions `article_ids` that hold one.
    #[tracing::instrument(name = "db.language_texts", skip(self, article_ids), fields(db.system = "postgresql", ids = article_ids.len()))]
    pub async fn language_texts(
        &self,
        article_ids: &[i64],
        language: &str,
    ) -> Result<HashMap<i64, ArticleLanguageText>> {
        let rows = self
            .conn
            .query(
                "SELECT article_id, text_status, texte, title_path FROM legal_article_text
                 WHERE article_id = ANY($1) AND language = $2",
                &[&article_ids, &language],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                (
                    r.get(0),
                    ArticleLanguageText {
                        text_status: r.get(1),
                        texte: r.get(2),
                        title_path: r.get(3),
                    },
                )
            })
            .collect())
    }

    /// The languages the versions of `text_uid` hold their `texte` in.
    #[tracing::instrument(name = "db.texte_languages", skip(self), fields(db.system = "postgresql"))]
    pub async fn texte_languages(&self, text_uid: &str) -> Result<Vec<String>> {
        let rows = self
            .conn
            .query(
                "SELECT DISTINCT language FROM legal_article WHERE text_uid = $1",
                &[&text_uid],
            )
            .await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// Whether a version of `text_uid` holds a text in `language` beside its `texte`.
    #[tracing::instrument(name = "db.holds_language_text", skip(self), fields(db.system = "postgresql"))]
    pub async fn holds_language_text(&self, text_uid: &str, language: &str) -> Result<bool> {
        let row = self
            .conn
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM legal_article a
                                JOIN legal_article_text t ON t.article_id = a.id
                                WHERE a.text_uid = $1 AND t.language = $2)",
                &[&text_uid, &language],
            )
            .await?;
        Ok(row.get(0))
    }

    /// The language of the `texte` of `text_uid`, which every version of a text shares, `None`
    /// for a text with no version.
    #[tracing::instrument(name = "db.texte_language", skip(self), fields(db.system = "postgresql"))]
    pub async fn texte_language(&self, text_uid: &str) -> Result<Option<String>> {
        let row = self
            .conn
            .query_opt(
                "SELECT language FROM legal_article WHERE text_uid = $1 LIMIT 1",
                &[&text_uid],
            )
            .await?;
        Ok(row.map(|r| r.get(0)))
    }

    /// The jurisdictions holding a text in Arabic, one titled in that script.
    #[tracing::instrument(name = "db.arabic_text_jurisdictions", skip(self), fields(db.system = "postgresql"))]
    pub async fn arabic_text_jurisdictions(&self) -> Result<Vec<String>> {
        let rows = self
            .conn
            .query(
                r"SELECT DISTINCT t.jurisdiction FROM legal_text t
                 WHERE t.id @@@ paradedb.regex('title', '[\x{0621}-\x{064A}].*')
                   AND EXISTS (SELECT 1 FROM legal_article a
                               WHERE a.text_uid = t.text_uid AND a.language = 'ar')
                 ORDER BY 1",
                &[],
            )
            .await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// The texts whose uid starts with `prefix` holding a version whose `texte` is not named
    /// `language`.
    #[tracing::instrument(name = "db.texts_not_in_language", skip(self), fields(db.system = "postgresql"))]
    pub async fn texts_not_in_language(&self, prefix: &str, language: &str) -> Result<Vec<String>> {
        let rows = self
            .conn
            .query(
                "SELECT t.text_uid FROM legal_text t
                 WHERE starts_with(t.text_uid, $1)
                   AND EXISTS (SELECT 1 FROM legal_article a
                               WHERE a.text_uid = t.text_uid AND a.language <> $2)
                 ORDER BY t.text_uid",
                &[&prefix, &language],
            )
            .await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// Names `language` the language of every `texte` of `text_uid`. Returns the rows changed.
    #[tracing::instrument(name = "db.set_texte_language", skip(self), fields(db.system = "postgresql"))]
    pub async fn set_texte_language(&self, text_uid: &str, language: &str) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "UPDATE legal_article SET language = $2 WHERE text_uid = $1 AND language <> $2",
                &[&text_uid, &language],
            )
            .await?)
    }
}
