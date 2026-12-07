//! `publication_passage`, the passages of the JORF issues the journal search reads.

use pgvector::Vector;
use serde_json::Value;

use super::DecisionRepository;
use crate::error::Result;

/// A JORF issue in one language.
#[derive(Debug, Clone)]
pub struct IssueToEmbed {
    pub issue_uid: String,
    pub language: String,
}

/// What one act of an issue printed.
pub struct PublicationAct {
    pub text_uid: String,
    pub title: String,
    pub blocks: Value,
    pub structure: Value,
    pub sections: Value,
    pub articles: Value,
    pub body: Option<String>,
}

/// An issue as its passages are cut from it: its title, its table of contents and its acts in
/// their rank, at `version`.
pub struct IssueRead {
    pub title: String,
    pub toc: Value,
    pub version: i64,
    pub acts: Vec<PublicationAct>,
}

/// A passage: each act it covers with its span `[start, end)` in chars, and its vector.
pub struct PublicationPassage {
    pub acts: Vec<(String, usize, usize)>,
    pub embedding: Vec<f32>,
}

/// The passages of one issue in order, and the version of the issue they were cut from.
pub struct PublicationPassageWrite {
    pub issue: IssueToEmbed,
    pub version: i64,
    pub passages: Vec<PublicationPassage>,
}

impl DecisionRepository<'_> {
    /// The JORF issues whose passages are missing or were cut from another version of their
    /// acts, newest first.
    #[tracing::instrument(name = "db.publication_embed_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn publication_embed_queue(&self) -> Result<Vec<IssueToEmbed>> {
        let rows = self
            .conn
            .query(
                "SELECT issue_uid, language FROM journal_issue
                 WHERE journal_code = 'JORF'
                   AND embedded_version IS DISTINCT FROM content_version
                 ORDER BY date_publi DESC NULLS LAST, issue_uid",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| IssueToEmbed {
                issue_uid: r.get(0),
                language: r.get(1),
            })
            .collect())
    }

    /// The issue and its acts in their rank, read in one statement with its version.
    #[tracing::instrument(name = "db.publication_embed_input", skip(self), fields(db.system = "postgresql"))]
    pub async fn publication_embed_input(&self, issue: &IssueToEmbed) -> Result<IssueRead> {
        let rows = self
            .conn
            .query(
                "SELECT i.title, i.toc, i.content_version, p.text_uid,
                        coalesce(nullif(p.title_full, ''), p.title, ''), p.blocks, p.structure,
                        p.sections, p.articles, p.body
                 FROM journal_issue i
                 LEFT JOIN text_publication p
                   ON p.issue_uid = i.issue_uid AND p.language = i.language
                 WHERE i.issue_uid = $1 AND i.language = $2
                 ORDER BY p.issue_rank NULLS LAST, p.text_uid",
                &[&issue.issue_uid, &issue.language],
            )
            .await?;
        let Some(first) = rows.first() else {
            return Err(crate::error::StoreError::Invalid(format!(
                "journal_issue {} {} is gone",
                issue.issue_uid, issue.language
            )));
        };
        Ok(IssueRead {
            title: first.get(0),
            toc: first.get(1),
            version: first.get(2),
            acts: rows
                .iter()
                .filter_map(|r| {
                    Some(PublicationAct {
                        text_uid: r.get::<_, Option<String>>(3)?,
                        title: r.get(4),
                        blocks: r.get(5),
                        structure: r.get::<_, Option<Value>>(6).unwrap_or(Value::Null),
                        sections: r.get(7),
                        articles: r.get(8),
                        body: r.get(9),
                    })
                })
                .collect(),
        })
    }

    /// Replaces the passages of an issue, each vector quantised to `rabitq8(1024)`, and records
    /// the version they were cut from. Returns the passages written.
    #[tracing::instrument(name = "db.replace_publication_passages", skip_all, fields(db.system = "postgresql", issue = %write.issue.issue_uid))]
    pub async fn replace_publication_passages(
        &self,
        write: &PublicationPassageWrite,
    ) -> Result<u64> {
        let (uid, language) = (&write.issue.issue_uid, &write.issue.language);
        self.conn
            .execute(
                "DELETE FROM publication_passage WHERE issue_uid = $1 AND language = $2",
                &[uid, language],
            )
            .await?;
        let mut written = 0;
        for (index, passage) in write.passages.iter().enumerate() {
            let acts = &passage.acts;
            let uids: Vec<&str> = acts.iter().map(|(u, _, _)| u.as_str()).collect();
            let starts: Vec<i32> = acts.iter().map(|(_, s, _)| *s as i32).collect();
            let ends: Vec<i32> = acts.iter().map(|(_, _, e)| *e as i32).collect();
            written += self
                .conn
                .execute(
                    "INSERT INTO publication_passage
                       (issue_uid, language, passage_index, acts, spans, embedding)
                     SELECT $1, $2, $3, $4,
                            ARRAY(SELECT int4range(s, e)
                                  FROM unnest($5::int[], $6::int[]) WITH ORDINALITY AS x(s, e, n)
                                  ORDER BY n),
                            quantize_to_rabitq8($7::vector)::rabitq8(1024)",
                    &[
                        uid,
                        language,
                        &(index as i32),
                        &uids,
                        &starts,
                        &ends,
                        &Vector::from(passage.embedding.clone()),
                    ],
                )
                .await?;
        }
        self.conn
            .execute(
                "UPDATE journal_issue SET embedded_version = $3
                 WHERE issue_uid = $1 AND language = $2",
                &[uid, language, &write.version],
            )
            .await?;
        Ok(written)
    }
}
