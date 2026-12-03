//! `parliament_passage_vector`, the vectors of the parliamentary passages with a text.

use pgvector::Vector;

use super::DecisionRepository;
use crate::error::Result;

/// What a passage's pieces are cut from: its document as named, its heading and its text.
pub struct ParliamentVectorInput {
    pub passage_id: i64,
    pub chamber: String,
    pub kind: String,
    pub number: Option<String>,
    pub session: Option<String>,
    pub legislature: Option<i16>,
    pub title: Option<String>,
    pub dossier_title: Option<String>,
    pub heading: Option<String>,
    pub text: String,
}

/// One passage of the embedding queue and the bytes of its text.
pub struct ParliamentQueued {
    pub passage_id: i64,
    pub bytes: usize,
}

/// The vectors of one passage's pieces, in order.
pub struct ParliamentVectorWrite {
    pub passage_id: i64,
    pub embeddings: Vec<Vec<f32>>,
}

impl DecisionRepository<'_> {
    /// The passages with a text and no vector, the newest documents' first.
    #[tracing::instrument(name = "db.parliament_embed_queue", skip(self), fields(db.system = "postgresql"))]
    pub async fn parliament_embed_queue(&self) -> Result<Vec<ParliamentQueued>> {
        let rows = self
            .conn
            .query(
                "SELECT p.id, octet_length(p.text) FROM parliament_passage p
                 WHERE p.text <> ''
                   AND NOT EXISTS (SELECT 1 FROM parliament_passage_vector v WHERE v.passage_id = p.id)
                 ORDER BY p.dated DESC NULLS LAST, p.id",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentQueued {
                passage_id: r.get(0),
                bytes: r.get::<_, i32>(1) as usize,
            })
            .collect())
    }

    /// The inputs of `ids` still in the table.
    #[tracing::instrument(name = "db.parliament_embed_inputs", skip_all, fields(db.system = "postgresql", ids = ids.len()))]
    pub async fn parliament_embed_inputs(&self, ids: &[i64]) -> Result<Vec<ParliamentVectorInput>> {
        let rows = self
            .conn
            .query(
                "SELECT p.id, d.chamber, d.kind, d.number, d.session, d.legislature, d.title,
                        x.title, p.heading, p.text
                 FROM parliament_passage p
                 JOIN parliament_document d ON d.uid = p.document_uid
                 LEFT JOIN parliament_dossier x ON x.uid = d.dossier_uid
                 WHERE p.id = ANY($1) AND p.text <> ''",
                &[&ids],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ParliamentVectorInput {
                passage_id: r.get(0),
                chamber: r.get(1),
                kind: r.get(2),
                number: r.get(3),
                session: r.get(4),
                legislature: r.get(5),
                title: r.get(6),
                dossier_title: r.get(7),
                heading: r.get(8),
                text: r.get(9),
            })
            .collect())
    }

    /// Replaces the vectors of each passage still in the table, as `rabitq4(512)`; the pieces written.
    #[tracing::instrument(name = "db.replace_parliament_vectors", skip_all, fields(db.system = "postgresql", passages = writes.len()))]
    pub async fn replace_parliament_vectors(
        &self,
        writes: &[ParliamentVectorWrite],
    ) -> Result<u64> {
        let ids: Vec<i64> = writes.iter().map(|w| w.passage_id).collect();
        let mut passage_ids = Vec::new();
        let mut pieces = Vec::new();
        let mut vectors = Vec::new();
        for w in writes {
            for (i, v) in w.embeddings.iter().enumerate() {
                passage_ids.push(w.passage_id);
                pieces.push(i as i16);
                vectors.push(Vector::from(v.clone()));
            }
        }
        self.conn
            .execute(
                "DELETE FROM parliament_passage_vector WHERE passage_id = ANY($1)",
                &[&ids],
            )
            .await?;
        Ok(self
            .conn
            .execute(
                "INSERT INTO parliament_passage_vector (passage_id, piece, embedding)
                 SELECT v.passage_id, v.piece, quantize_to_rabitq4(v.embedding)::rabitq4(512)
                 FROM unnest($1::bigint[], $2::smallint[], $3::vector[])
                      AS v(passage_id, piece, embedding)
                 WHERE EXISTS (SELECT 1 FROM parliament_passage p WHERE p.id = v.passage_id)",
                &[&passage_ids, &pieces, &vectors],
            )
            .await?)
    }
}
