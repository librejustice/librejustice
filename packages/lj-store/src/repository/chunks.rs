//! Écriture des chunks (`decision_chunks`) : DELETE + multi-row INSERT avec
//! dénormalisation pre-filter.

use std::collections::HashMap;

use super::support::as_param_refs;
use super::types::{ChunkWrite, PassageInputs, SummaryStamp};
use super::DecisionRepository;
use crate::error::Result;
use lj_core::decision::Decision;
use pgvector::Vector;
use tokio_postgres::types::ToSql;

/// The probes a search without a seat scans `chunks_vec` with, by `vchordrq.probes`.
pub const COMMON_VECTOR_PROBES: u32 = 20;

/// One scope seat's nearest passages, ordered by the caller's `distance`
/// column: the seat goes in as a literal, so the planner proves the partial
/// predicate of its index.
pub fn vector_arm(seat: &str, columns: &str, clauses: &str, limit: &str) -> String {
    let seat = format!("'{}'", seat.replace('\'', "''"));
    format!(
        "(SELECT {columns} FROM decision_chunks c \
          WHERE c.scope_seat = {seat} AND c.embedding IS NOT NULL{clauses} \
          ORDER BY distance LIMIT {limit})"
    )
}

impl DecisionRepository<'_> {
    /// DELETE existant + multi-row INSERT. Renvoie le nb de chunks insérés.
    /// Initialise les colonnes dénormalisées de pre-filter par recopie de la ligne
    /// `decisions`, and stamps the decision with the summary they are embedded
    /// behind.
    #[tracing::instrument(name = "db.replace_chunks", skip(self, decision, chunks), fields(db.system = "postgresql", chunks = chunks.len()))]
    pub async fn replace_chunks(
        &self,
        decision_id: i64,
        decision: &Decision,
        chunks: &[ChunkWrite],
        summary: SummaryStamp,
    ) -> Result<usize> {
        self.conn
            .execute(
                "DELETE FROM decision_chunks WHERE decision_id = $1",
                &[&decision_id],
            )
            .await?;
        self.conn
            .execute(
                "UPDATE decisions SET embed_summary_engine = $2, embed_summary_prompt_version = $3
                 WHERE id = $1",
                &[&decision_id, &summary.0, &summary.1],
            )
            .await?;
        if chunks.is_empty() {
            return Ok(0);
        }

        let jur_type = &decision.jurisdiction_type;

        // Copied from the `decisions` row, whose legal arrays the upsert's
        // `sync_citation_facet_arrays` writes before `replace_chunks`.
        const DENORM: &str = "\
            (SELECT publication_codes FROM decisions WHERE id=(SELECT did FROM did_cte)),\
            (SELECT date_lecture FROM decisions WHERE id=(SELECT did FROM did_cte)),\
            (SELECT legal_instruments FROM decisions WHERE id=(SELECT did FROM did_cte)),\
            (SELECT legal_article_composite FROM decisions WHERE id=(SELECT did FROM did_cte)),\
            (SELECT kind FROM decisions WHERE id=(SELECT did FROM did_cte)),\
            (SELECT scope_seat(seat_paths) FROM decisions WHERE id=(SELECT did FROM did_cte)),\
            (SELECT seat_paths FROM decisions WHERE id=(SELECT did FROM did_cte))";

        let cols = "decision_id, chunk_index, jurisdiction_type, char_start, char_end, \
                    embedding, publication_codes, date_lecture, \
                    legal_instruments, legal_article_composite, kind, scope_seat, seat_paths, zones";

        // Positional params: $1 = decision_id (CTE), then 7 per chunk.
        let mut params: Vec<Box<dyn ToSql + Sync>> = Vec::with_capacity(1 + chunks.len() * 7);
        params.push(Box::new(decision_id));

        let mut value_rows: Vec<String> = Vec::with_capacity(chunks.len());
        let mut idx = 2; // $1 réservé au CTE.
        for c in chunks {
            // (decision_id, chunk_index, jurisdiction_type, char_start, char_end,
            //  quantize_to_rabitq8($n::vector)::rabitq8(1024), <denorm>, zones)
            let row = format!(
                "(${},${},${},${},${},quantize_to_rabitq8(${}::vector)::rabitq8(1024),{},${})",
                idx,
                idx + 1,
                idx + 2,
                idx + 3,
                idx + 4,
                idx + 5,
                DENORM,
                idx + 6,
            );
            value_rows.push(row);
            idx += 7;

            params.push(Box::new(decision_id));
            params.push(Box::new(c.chunk_index));
            params.push(Box::new(jur_type.clone()));
            params.push(Box::new(c.char_start));
            params.push(Box::new(c.char_end));
            params.push(Box::new(Vector::from(c.embedding.clone())));
            params.push(Box::new(c.zones.clone()));
        }

        let sql = format!(
            "WITH did_cte AS (SELECT $1::bigint AS did) \
             INSERT INTO decision_chunks ({}) VALUES {}",
            cols,
            value_rows.join(","),
        );
        let refs = as_param_refs(&params);
        self.conn.execute(sql.as_str(), &refs).await?;
        Ok(chunks.len())
    }

    /// The next `batch` passages after `after_id`, those whose `scope_seat` or
    /// `seat_paths` is not their decision's rewritten: the last id read and the
    /// rows written, `None` past the last passage.
    #[tracing::instrument(name = "db.fill_chunk_seats", skip(self), fields(db.system = "postgresql"))]
    pub async fn fill_chunk_seats(&self, after_id: i64, batch: i64) -> Result<Option<(i64, u64)>> {
        let last: Option<i64> = self
            .conn
            .query_one(
                "SELECT max(id) FROM (SELECT id FROM decision_chunks WHERE id > $1 ORDER BY id LIMIT $2) b",
                &[&after_id, &batch],
            )
            .await?
            .get(0);
        let Some(last) = last else {
            return Ok(None);
        };
        let written = self
            .conn
            .execute(
                "UPDATE decision_chunks c \
                 SET scope_seat = scope_seat(d.seat_paths), seat_paths = d.seat_paths FROM decisions d \
                 WHERE c.id > $1 AND c.id <= $2 AND d.id = c.decision_id \
                   AND (c.scope_seat IS DISTINCT FROM scope_seat(d.seat_paths) \
                     OR c.seat_paths IS DISTINCT FROM d.seat_paths)",
                &[&after_id, &last],
            )
            .await?;
        Ok(Some((last, written)))
    }

    /// Marks the space of the passages' dead versions reusable.
    #[tracing::instrument(name = "db.vacuum_chunks", skip(self), fields(db.system = "postgresql"))]
    pub async fn vacuum_chunks(&self) -> Result<()> {
        self.conn
            .batch_execute("VACUUM (SKIP_LOCKED) decision_chunks")
            .await?;
        Ok(())
    }

    /// The stored `source_fields` and text of each active provenance of
    /// `source_uids` whose text the decision holds, when that decision has
    /// passages: what they were cut from.
    #[tracing::instrument(name = "db.passage_inputs", skip(self, source_uids), fields(db.system = "postgresql"))]
    pub async fn passage_inputs(
        &self,
        source_uids: &[String],
    ) -> Result<HashMap<String, PassageInputs>> {
        if source_uids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = self
            .conn
            .query(
                "
                SELECT s.source_uid, s.source_fields, t.full_text
                FROM decision_sources s
                JOIN decision_text t ON t.decision_id = s.decision_id AND t.source_uid = s.source_uid
                WHERE s.source_uid = ANY($1) AND s.deleted_at IS NULL
                  AND EXISTS (SELECT 1 FROM decision_chunks c WHERE c.decision_id = s.decision_id)
                ",
                &[&source_uids],
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.get(0), (row.get(1), row.get(2))))
            .collect())
    }

    /// Whether `source_uid` wrote one of the texts the passages of `decision_id` read.
    #[tracing::instrument(name = "db.writes_passage_text", skip(self), fields(db.system = "postgresql"))]
    pub async fn writes_passage_text(&self, decision_id: i64, source_uid: &str) -> Result<bool> {
        let row = self
            .conn
            .query_one(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM decision_text t
                     WHERE t.decision_id = $1 AND t.source_uid = $2 AND ({passages} OR {read}))",
                    passages = super::pick::passages("t"),
                    read = super::pick::read("t")
                ),
                &[&decision_id, &source_uid],
            )
            .await?;
        Ok(row.get(0))
    }

    /// Drops the passages of `ids` and their stamps, for `embed-missing` to cut
    /// them again. Returns the passages dropped.
    #[tracing::instrument(name = "db.drop_passages", skip(self, ids), fields(db.system = "postgresql"))]
    pub async fn drop_passages(&self, ids: &[i64]) -> Result<u64> {
        let dropped = self
            .conn
            .execute(
                "DELETE FROM decision_chunks WHERE decision_id = ANY($1)",
                &[&ids],
            )
            .await?;
        self.conn
            .execute(
                "UPDATE decisions SET embed_version = NULL, embed_summary_engine = NULL,
                        embed_summary_prompt_version = NULL
                 WHERE id = ANY($1)",
                &[&ids],
            )
            .await?;
        Ok(dropped)
    }

    /// Sets the `embed_version` of `ids`.
    #[tracing::instrument(name = "db.set_embed_version", skip(self, ids), fields(db.system = "postgresql"))]
    pub async fn set_embed_version(&self, ids: &[i64], embed_version: i16) -> Result<u64> {
        Ok(self
            .conn
            .execute(
                "UPDATE decisions SET embed_version = $2 WHERE id = ANY($1)",
                &[&ids, &embed_version],
            )
            .await?)
    }
}
