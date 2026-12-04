//! `legal_article_passage`, the passages of the article versions the norms search reads.

use pgvector::Vector;

use super::DecisionRepository;
use crate::error::Result;

/// What the passages of one article version are cut from.
pub struct NormPassageInput {
    pub article_id: i64,
    pub content_checksum: i64,
    pub title: String,
    pub title_path: String,
    pub num: String,
    pub texte: String,
}

/// One version of the embedding queue and the bytes of its text.
pub struct NormQueued {
    pub article_id: i64,
    pub bytes: usize,
}

/// The vectors of one article version's passages in order, with the checksum
/// of the version they were cut from.
pub struct NormPassageWrite {
    pub article_id: i64,
    pub content_checksum: i64,
    pub embeddings: Vec<Vec<f32>>,
}

/// A version whose text weighs this much or more is embedded only by a run that takes the
/// whole queue.
const MAX_TEXT_BYTES: i32 = 4 * 1024 * 1024;

/// Whose passages: the norms' in `legal_article_passage`, or the parliamentary questions' in
/// `legal_question_passage`, which the norms search's vector leg does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormVectors {
    Articles,
    Questions,
}

impl NormVectors {
    fn table(self) -> &'static str {
        match self {
            NormVectors::Articles => "legal_article_passage",
            NormVectors::Questions => "legal_question_passage",
        }
    }

    /// The versions' natures, `$2` binding the questions'.
    fn natures(self) -> &'static str {
        match self {
            NormVectors::Articles => "(a.nature IS NULL OR a.nature <> ALL($2))",
            NormVectors::Questions => "a.nature = ANY($2)",
        }
    }
}

impl DecisionRepository<'_> {
    /// The versions of `vectors` searched whose passages are missing, then those whose passages
    /// were cut from another checksum, each newest first; `whole` takes the texts of
    /// [`MAX_TEXT_BYTES`] or more as well.
    #[tracing::instrument(name = "db.norm_embed_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn norm_embed_queue(
        &self,
        whole: bool,
        vectors: NormVectors,
    ) -> Result<Vec<NormQueued>> {
        let max_bytes = match whole {
            true => i32::MAX,
            false => MAX_TEXT_BYTES,
        };
        let (table, natures) = (vectors.table(), vectors.natures());
        let rows = self
            .conn
            .query(
                &format!(
                    "SELECT a.id, octet_length(a.texte) FROM legal_article a
                     LEFT JOIN {table} p ON p.article_id = a.id AND p.passage_index = 0
                     WHERE a.kind = 'article' AND a.searchable AND a.texte <> ''
                       AND octet_length(a.texte) < $1
                       AND {natures}
                       AND (p.article_id IS NULL OR p.content_checksum <> a.content_checksum)
                     ORDER BY p.article_id IS NOT NULL, a.id DESC"
                ),
                &[&max_bytes, &lj_norm::category::PARLIAMENT_NATURES],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| NormQueued {
                article_id: r.get(0),
                bytes: r.get::<_, i32>(1) as usize,
            })
            .collect())
    }

    /// The inputs of `ids` still in the table.
    #[tracing::instrument(name = "db.norm_embed_inputs", skip_all, fields(db.system = "postgresql", ids = ids.len()))]
    pub async fn norm_embed_inputs(&self, ids: &[i64]) -> Result<Vec<NormPassageInput>> {
        let rows = self
            .conn
            .query(
                "SELECT a.id, a.content_checksum, coalesce(a.code_title, ''),
                        coalesce(a.title_path, ''), a.num, a.texte
                 FROM legal_article a
                 WHERE a.id = ANY($1) AND a.texte <> ''",
                &[&ids],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| NormPassageInput {
                article_id: r.get(0),
                content_checksum: r.get(1),
                title: r.get(2),
                title_path: r.get(3),
                num: r.get(4),
                texte: r.get(5),
            })
            .collect())
    }

    /// Replaces the passages of each version written in the table of `vectors`, its vectors
    /// quantised to `rabitq4(512)`. Returns the passages written.
    #[tracing::instrument(name = "db.replace_norm_passages", skip_all, fields(db.system = "postgresql", articles = writes.len()))]
    pub async fn replace_norm_passages(
        &self,
        writes: &[NormPassageWrite],
        vectors: NormVectors,
    ) -> Result<u64> {
        let table = vectors.table();
        let ids: Vec<i64> = writes.iter().map(|w| w.article_id).collect();
        let mut article_ids = Vec::new();
        let mut indexes = Vec::new();
        let mut checksums = Vec::new();
        let mut embeddings = Vec::new();
        for w in writes {
            for (i, v) in w.embeddings.iter().enumerate() {
                article_ids.push(w.article_id);
                indexes.push(i as i16);
                checksums.push(w.content_checksum);
                embeddings.push(Vector::from(v.clone()));
            }
        }
        self.conn
            .execute(
                &format!("DELETE FROM {table} WHERE article_id = ANY($1)"),
                &[&ids],
            )
            .await?;
        Ok(self
            .conn
            .execute(
                &format!(
                    "INSERT INTO {table}
                   (article_id, passage_index, content_checksum, embedding)
                 SELECT p.article_id, p.passage_index, p.content_checksum,
                        quantize_to_rabitq4(p.embedding)::rabitq4(512)
                 FROM unnest($1::bigint[], $2::smallint[], $3::bigint[], $4::vector[])
                      AS p(article_id, passage_index, content_checksum, embedding)
                 WHERE EXISTS (SELECT 1 FROM legal_article a WHERE a.id = p.article_id)"
                ),
                &[&article_ids, &indexes, &checksums, &embeddings],
            )
            .await?)
    }
}
