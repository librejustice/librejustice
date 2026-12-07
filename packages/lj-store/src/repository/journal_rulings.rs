//! The journal acts the ruling sort reads, and the norms it brings back from a move's trace.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{DecisionRepository, PublicationAct};
use crate::error::Result;

/// A journal act as the ruling sort reads it.
pub struct JournalActRead {
    pub act: PublicationAct,
    pub language: String,
    pub journal_code: String,
    pub issue_uid: Option<String>,
    pub authority: Option<String>,
    /// ISO date.
    pub date_texte: Option<String>,
    pub page: Option<i32>,
    pub nor: Option<String>,
    pub eli: Option<String>,
    pub url: Option<String>,
}

/// A decision a journal's act prints.
pub struct PrintedDecision {
    pub jurisdiction_type: String,
    pub jurisdiction_code: Option<String>,
    pub public_id: String,
    pub court: String,
    pub date: Option<String>,
}

/// The most rulings one publication gathers: the CNESER's print 63 at most.
const GATHERED_MAX: usize = 100;

/// An act the sort may read: `text_uid`, `language`, `journal_code`, nature and title.
pub struct JournalActKey {
    pub text_uid: String,
    pub language: String,
    pub journal_code: String,
    pub nature: String,
    pub title: String,
}

/// The tables a restore writes after `legal_text`, each with the columns naming a text, whose
/// texts must all be held for a row to come back.
const RESTORED: [(&str, &[&str]); 12] = [
    ("legal_text_slug_redirect", &["text_uid"]),
    ("text_legal_citation", &["owner_text_uid", "ref_text_uid"]),
    ("text_case_citation", &["owner_text_uid"]),
    ("text_filiation", &["child_text_uid", "parent_text_uid"]),
    ("legal_article_usage", &["text_uid"]),
    ("assertion", &["text_uid"]),
    ("assertion_compile_state", &["text_uid"]),
    ("text_place_coverage", &["text_uid"]),
    ("legal_link", &["owner_text_uid"]),
    ("legal_toc_edge", &["text_uid"]),
    ("article_scope", &["text_uid"]),
    ("legal_article", &["text_uid"]),
];

impl DecisionRepository<'_> {
    /// The acts of `journals` the sort may read, a JORF act only of one of `jorf_natures`, by
    /// `text_uid`.
    #[tracing::instrument(name = "db.journal_ruling_queue", skip_all, fields(db.system = "postgresql"))]
    pub async fn journal_ruling_queue(
        &self,
        journals: &[&str],
        jorf_natures: &[&str],
    ) -> Result<Vec<JournalActKey>> {
        Ok(self
            .conn
            .query(
                "SELECT text_uid, language, journal_code, coalesce(nature, ''),
                        coalesce(nullif(title_full, ''), title, '')
                 FROM text_publication
                 WHERE journal_code = ANY($1)
                   AND (journal_code <> 'JORF' OR coalesce(upper(nature), '') = ANY($2))
                 ORDER BY text_uid, language",
                &[&journals, &jorf_natures],
            )
            .await?
            .iter()
            .map(|r| JournalActKey {
                text_uid: r.get(0),
                language: r.get(1),
                journal_code: r.get(2),
                nature: r.get(3),
                title: r.get(4),
            })
            .collect())
    }

    /// The acts of these `(text_uid, language)` keys of `text_uids` in their journal's
    /// languages, the JORF's natures alone among the JORF's.
    #[tracing::instrument(name = "db.journal_ruling_keys", skip_all, fields(db.system = "postgresql", n = text_uids.len()))]
    pub async fn journal_ruling_keys(
        &self,
        text_uids: &[String],
        jorf_natures: &[&str],
    ) -> Result<Vec<JournalActKey>> {
        Ok(self
            .conn
            .query(
                "SELECT text_uid, language, journal_code, coalesce(nature, ''),
                        coalesce(nullif(title_full, ''), title, '')
                 FROM text_publication
                 WHERE text_uid = ANY($1)
                   AND (journal_code <> 'JORF' OR coalesce(upper(nature), '') = ANY($2))
                 ORDER BY text_uid, language",
                &[&text_uids, &jorf_natures],
            )
            .await?
            .iter()
            .map(|r| JournalActKey {
                text_uid: r.get(0),
                language: r.get(1),
                journal_code: r.get(2),
                nature: r.get(3),
                title: r.get(4),
            })
            .collect())
    }

    /// The acts of these keys as printed.
    #[tracing::instrument(name = "db.journal_ruling_acts", skip_all, fields(db.system = "postgresql", n = keys.len()))]
    pub async fn journal_ruling_acts(
        &self,
        keys: &[&JournalActKey],
    ) -> Result<Vec<JournalActRead>> {
        let uids: Vec<&str> = keys.iter().map(|k| k.text_uid.as_str()).collect();
        let languages: Vec<&str> = keys.iter().map(|k| k.language.as_str()).collect();
        Ok(self
            .conn
            .query(
                "SELECT p.text_uid, p.language, p.journal_code, p.issue_uid, p.autorite,
                        p.date_texte::text, p.page_deb, p.nor, p.eli, p.url,
                        coalesce(nullif(p.title_full, ''), p.title, ''), p.blocks, p.structure,
                        p.sections, p.articles, p.body
                 FROM unnest($1::text[], $2::text[]) k(uid, language)
                 JOIN text_publication p ON p.text_uid = k.uid AND p.language = k.language
                 ORDER BY p.text_uid, p.language",
                &[&uids, &languages],
            )
            .await?
            .iter()
            .map(|r| JournalActRead {
                act: PublicationAct {
                    text_uid: r.get(0),
                    title: r.get(10),
                    blocks: r.get(11),
                    structure: r.get::<_, Option<Value>>(12).unwrap_or(Value::Null),
                    sections: r.get(13),
                    articles: r.get(14),
                    body: r.get(15),
                },
                language: r.get(1),
                journal_code: r.get(2),
                issue_uid: r.get(3),
                authority: r.get(4),
                date_texte: r.get(5),
                page: r.get(6),
                nor: r.get(7),
                eli: r.get(8),
                url: r.get(9),
            })
            .collect())
    }

    /// The table of contents of each of these issues, by `(issue_uid, language)`.
    #[tracing::instrument(name = "db.issue_tocs", skip_all, fields(db.system = "postgresql", n = issues.len()))]
    pub async fn issue_tocs(
        &self,
        issues: &[(String, String)],
    ) -> Result<HashMap<(String, String), Value>> {
        let (uids, languages): (Vec<&str>, Vec<&str>) =
            issues.iter().map(|(u, l)| (u.as_str(), l.as_str())).unzip();
        Ok(self
            .conn
            .query(
                "SELECT i.issue_uid, i.language, i.toc
                 FROM unnest($1::text[], $2::text[]) k(uid, language)
                 JOIN journal_issue i ON i.issue_uid = k.uid AND i.language = k.language",
                &[&uids, &languages],
            )
            .await?
            .iter()
            .map(|r| ((r.get(0), r.get(1)), r.get(2)))
            .collect())
    }

    /// The texts a provenance of `source` names, the part of its uid after `<source>/` up to the
    /// next slash.
    #[tracing::instrument(name = "db.journal_ruling_texts", skip(self), fields(db.system = "postgresql"))]
    pub async fn journal_ruling_texts(&self, source: &str) -> Result<HashSet<String>> {
        Ok(self
            .conn
            .query(
                "SELECT DISTINCT split_part(source_uid, '/', 2) FROM decision_sources
                 WHERE source = $1 AND deleted_at IS NULL",
                &[&source],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect())
    }

    /// The decisions an act prints, in printed order: `(jurisdiction_type, jurisdiction_code,
    /// public_id, court label, date)`.
    #[tracing::instrument(name = "db.printed_decisions", skip(self), fields(db.system = "postgresql"))]
    pub async fn printed_decisions(&self, text_uid: &str) -> Result<Vec<PrintedDecision>> {
        Ok(self
            .conn
            .query(
                &format!(
                    "SELECT d.jurisdiction_type, d.jurisdiction_code, d.public_id,
                            coalesce(j.label, d.jurisdiction_type), d.date_lecture::text
                     FROM decision_sources s
                     JOIN decisions d ON d.id = s.decision_id
                     LEFT JOIN jurisdiction j ON j.code = d.jurisdiction_code
                     WHERE s.source_uid = ANY(ARRAY['jorf/' || $1, 'bulletin/' || $1]
                             || ARRAY(SELECT 'bulletin/' || $1 || '/' || n
                                      FROM generate_series(1, {GATHERED_MAX}) n))
                       AND s.deleted_at IS NULL AND d.deleted_at IS NULL
                       AND d.public_id IS NOT NULL AND {served}
                     ORDER BY length(s.source_uid), s.source_uid",
                    served = crate::held::served("d.seat_paths"),
                ),
                &[&text_uid],
            )
            .await?
            .iter()
            .map(|r| PrintedDecision {
                jurisdiction_type: r.get(0),
                jurisdiction_code: r.get(1),
                public_id: r.get(2),
                court: r.get(3),
                date: r.get(4),
            })
            .collect())
    }

    /// Those of `text_uids` the norms hold.
    #[tracing::instrument(name = "db.held_norms", skip_all, fields(db.system = "postgresql", n = text_uids.len()))]
    pub async fn held_norms(&self, text_uids: &[String]) -> Result<HashSet<String>> {
        Ok(self
            .conn
            .query(
                "SELECT text_uid FROM legal_text WHERE text_uid = ANY($1)",
                &[&text_uids],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect())
    }

    /// In one transaction, the rows a move's trace kept for each of `lines`: the `legal_text`
    /// row, then each table's rows whose texts are all held, a row already there kept; the
    /// texts' slugs then leave `notice_slug`. Returns the texts written.
    #[tracing::instrument(name = "db.restore_traced", skip_all, fields(db.system = "postgresql", n = lines.len()))]
    pub async fn restore_traced(&self, lines: &[Value]) -> Result<u64> {
        let rows = |table: &str| -> Vec<Value> {
            lines
                .iter()
                .flat_map(|l| match &l[table] {
                    Value::Array(rows) => rows.clone(),
                    row @ Value::Object(_) => vec![row.clone()],
                    _ => Vec::new(),
                })
                .collect()
        };
        let uids: Vec<String> = lines
            .iter()
            .filter_map(|l| l["legal_text"]["text_uid"].as_str().map(str::to_string))
            .collect();
        self.conn.batch_execute("BEGIN").await?;
        let restored: Result<u64> = async {
            let texts = self
                .insert_traced("legal_text", &rows("legal_text"), &[])
                .await?;
            for (table, held) in RESTORED {
                self.insert_traced(table, &rows(table), held).await?;
            }
            self.conn
                .execute(
                    "DELETE FROM notice_slug
                     WHERE split_part(notice_uid, ':', 2) = ANY($1)
                       AND slug IN (SELECT slug FROM legal_text WHERE text_uid = ANY($1)
                                    UNION
                                    SELECT ancien_slug FROM legal_text_slug_redirect
                                    WHERE text_uid = ANY($1))",
                    &[&uids],
                )
                .await?;
            Ok(texts)
        }
        .await;
        match restored {
            Ok(texts) => {
                self.conn.batch_execute("COMMIT").await?;
                Ok(texts)
            }
            Err(e) => {
                let _ = self.conn.batch_execute("ROLLBACK").await;
                Err(e)
            }
        }
    }

    /// Inserts `rows` into `table`, the columns its rows carry that the table takes, those of
    /// a row whose `held` columns name a text the norms lack left out.
    async fn insert_traced(&self, table: &str, rows: &[Value], held: &[&str]) -> Result<u64> {
        let Some(first) = rows.first().and_then(Value::as_object) else {
            return Ok(0);
        };
        let columns: Vec<String> = self
            .conn
            .query(
                "SELECT column_name::text FROM information_schema.columns
                 WHERE table_schema = 'public' AND table_name = $1
                   AND is_generated = 'NEVER' AND identity_generation IS DISTINCT FROM 'ALWAYS'
                 ORDER BY ordinal_position",
                &[&table],
            )
            .await?
            .iter()
            .map(|r| r.get::<_, String>(0))
            .filter(|c| first.contains_key(c))
            .collect();
        let list = columns.join(", ");
        let picked = columns
            .iter()
            .map(|c| format!("r.{c}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut guards: Vec<String> = held
            .iter()
            .map(|c| format!("EXISTS (SELECT 1 FROM legal_text o WHERE o.text_uid = r.{c})"))
            .collect();
        if table == "text_case_citation" {
            guards.push(
                "(r.target_decision_id IS NULL
                  OR EXISTS (SELECT 1 FROM decisions d WHERE d.id = r.target_decision_id))"
                    .to_string(),
            );
        }
        let filter = if guards.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", guards.join(" AND "))
        };
        let sql = format!(
            "INSERT INTO {table} ({list})
             SELECT {picked} FROM jsonb_populate_recordset(NULL::{table}, $1::jsonb) r
             {filter}
             ON CONFLICT DO NOTHING" // sql-splice-ok: tables from the RESTORED const, columns from the catalog
        );
        Ok(self
            .conn
            .execute(&sql, &[&Value::Array(rows.to_vec())])
            .await?)
    }
}
