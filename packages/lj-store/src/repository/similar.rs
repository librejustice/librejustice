//! A decision's similar decisions, in two panels: the notable decisions on the
//! same question of law (`principe`) and the decisions on similar facts
//! (`espece`). The legs read the citation graph and the chunk embeddings.

use std::collections::HashSet;

use tokio_postgres::types::ToSql;

use super::DecisionRepository;
use crate::error::Result;

/// Widening factor of the inner ANN window.
const SIMILAR_INNER_LIMIT_FACTOR: i64 = 24;

/// Overfetch of the espece panel: absorbs the exclusions before the cut to `limit`.
const ESPECE_OVERFETCH_FACTOR: i64 = 3;

/// vchordrq probes of the principe KNN leg, over the notable passages' own index.
const PRINCIPE_KNN_PROBES: u32 = 20;

/// Under this many decisions in its scope, the espece leg reads every passage of the
/// scope: the ANN, filtered after the scan, took 1.2 s for Djibouti's 37 decisions.
const ESPECE_EXACT_MAX_DECISIONS: i64 = 4_000;

/// Publication codes of a notable decision: MAJEURE and IMPORTANTE.
const NOTABLE_CODES: [&str; 8] = ["r", "A", "b", "l", "c", "B", "C+", "R"];

/// The notable codes as the SQL literal of the notable partial indexes' predicate.
/// Inlined, never bound: from a parameter the planner cannot prove the predicate.
fn notable_array() -> String {
    format!("'{{{}}}'::text[]", NOTABLE_CODES.join(","))
}

/// The notable codes are the French courts' publication levels: a scope without
/// France holds no notable decision.
const NOTABLE_SEAT: &str = "FR";

/// IDF leg: most article terms kept from the source decision.
const IDF_MAX_RARE_TERMS: i64 = 8;

/// IDF leg: past this df, an article is cited too widely to sign the question of law.
const IDF_RARE_DF_CAP: i64 = 100_000;

/// Past this size, a CC rejection citing art. 1014 also answers real grounds.
const GATE_1014_MAX_CHARS: i32 = 3_500;

/// `lj_cit_terms` term of art. 1014 of the code of civil procedure.
const CPC_1014_TERM: &str = "LEGITEXT000006070716|1014";

/// What the art. 1014 gate weighs of a CC rejection: its text's length and its citations.
pub struct CcRejection {
    pub text_chars: i32,
    pub cites_1014: bool,
}

/// The source decision's metadata the panels' abstention reads, and its seats.
pub struct SimilarSourceMeta {
    pub solution_uid: Option<String>,
    /// `None` unless the source is a CC rejection: no other source has its text read.
    pub cc_rejection: Option<CcRejection>,
    pub seat_paths: Vec<String>,
}

/// Whether the principe panel can draw from `seats`, the source's scope.
pub fn similar_principe_in_scope(seats: &[String]) -> bool {
    seats.iter().any(|s| s == NOTABLE_SEAT)
}

/// The principe panel stays empty: the source settles no question of law, a
/// withdrawal, a no-need-to-rule, or a short CC rejection under art. 1014 CPC.
pub fn similar_principe_gated(meta: &SimilarSourceMeta) -> bool {
    match meta.solution_uid.as_deref() {
        Some("solution:DESISTEMENT") | Some("solution:NON_LIEU_A_STATUER") => true,
        Some("solution:REJET") => meta
            .cc_rejection
            .as_ref()
            .is_some_and(|r| r.cites_1014 && r.text_chars < GATE_1014_MAX_CHARS),
        _ => false,
    }
}

/// The espece panel stays empty for a withdrawal: its neighbours are serial
/// formal acknowledgements of no use. A no-need-to-rule keeps its panel.
pub fn similar_espece_gated(meta: &SimilarSourceMeta) -> bool {
    meta.solution_uid.as_deref() == Some("solution:DESISTEMENT")
}

/// The raw legs of both panels, before assembly.
pub struct SimilarLegs {
    /// Resolved targets of the outgoing citations, notable.
    pub direct: Vec<i64>,
    /// Notable decisions citing the same rare articles, IDF rank.
    pub idf: Vec<i64>,
    /// The case's `decision_links` chronology, left out of the espece panel.
    pub chronology: Vec<i64>,
    /// KNN prefiltered on notable decisions.
    pub principe_knn: Vec<i64>,
    /// Generic KNN, overfetched (espece panel, before its exclusions).
    pub espece_knn: Vec<i64>,
}

/// The citation graph's legs of the principe panel.
pub struct SimilarGraph {
    pub direct: Vec<i64>,
    pub idf: Vec<i64>,
}

/// Assembles the principe panel: direct citations first, then the hits IDF and
/// KNN agree on, then IDF and KNN interleaved.
pub fn assemble_principe(direct: &[i64], idf: &[i64], knn: &[i64], limit: usize) -> Vec<i64> {
    let knn_set: HashSet<i64> = knn.iter().copied().collect();
    let accord = idf.iter().copied().filter(|id| knn_set.contains(id));

    let mut interleaved = Vec::with_capacity(idf.len() + knn.len());
    let (mut it_idf, mut it_knn) = (idf.iter().copied(), knn.iter().copied());
    loop {
        let (a, b) = (it_idf.next(), it_knn.next());
        if a.is_none() && b.is_none() {
            break;
        }
        interleaved.extend(a);
        interleaved.extend(b);
    }

    let mut seen = HashSet::new();
    direct
        .iter()
        .copied()
        .chain(accord)
        .chain(interleaved)
        .filter(|id| seen.insert(*id))
        .take(limit)
        .collect()
}

/// The two panels of a decision, in display order, internal ids.
pub struct SimilarPanels {
    pub principe: Vec<i64>,
    pub espece: Vec<i64>,
    /// The principe panel abstained under [`similar_principe_gated`].
    pub abstained: bool,
}

impl SimilarPanels {
    /// The panels of `limit` decisions each: the espece panel leaves out the
    /// principe hits and the case chronology.
    pub fn assemble(meta: &SimilarSourceMeta, legs: SimilarLegs, limit: usize) -> Self {
        let abstained = similar_principe_gated(meta);
        let principe = if abstained {
            Vec::new()
        } else {
            assemble_principe(&legs.direct, &legs.idf, &legs.principe_knn, limit)
        };
        let excluded: HashSet<i64> = principe
            .iter()
            .chain(legs.chronology.iter())
            .copied()
            .collect();
        let espece = if similar_espece_gated(meta) {
            Vec::new()
        } else {
            legs.espece_knn
                .into_iter()
                .filter(|id| !excluded.contains(id))
                .take(limit)
                .collect()
        };
        Self {
            principe,
            espece,
            abstained,
        }
    }
}

/// The first and last chunk embeddings of `$1`, the KNN legs' query vectors.
const SOURCE_EMBEDDINGS: &str = "
    WITH source AS (
      SELECT embedding
      FROM (
        SELECT
          c.embedding,
          row_number() OVER (ORDER BY c.chunk_index) AS rn_first,
          row_number() OVER (ORDER BY c.chunk_index DESC) AS rn_last
        FROM decision_chunks c
        WHERE c.decision_id = $1
          AND c.embedding IS NOT NULL
      ) ordered
      WHERE rn_first = 1 OR rn_last = 1
    )";

impl DecisionRepository<'_> {
    /// The decision at `public_id` and the metadata its panels' abstention reads.
    #[tracing::instrument(name = "db.similar_source_meta", skip(self), fields(db.system = "postgresql"))]
    pub async fn similar_source_meta(
        &self,
        public_id: &str,
    ) -> Result<Option<(i64, SimilarSourceMeta)>> {
        let row = self
            .conn
            .query_opt(
                &format!(
                    "SELECT d.id, d.solution_uid,
                            CASE WHEN {cc_rejection} THEN coalesce(length({text}), 0) END,
                            CASE WHEN {cc_rejection} THEN EXISTS (
                              SELECT 1 FROM legal_citation lc
                              WHERE lc.decision_id = d.id
                                AND public.lj_cit_terms(lc.spans) @> ARRAY[$2::text]
                            ) END,
                            d.seat_paths
                     FROM decisions d WHERE d.public_id = $1 AND d.deleted_at IS NULL",
                    cc_rejection =
                        "d.jurisdiction_type = 'CC' AND d.solution_uid = 'solution:REJET'",
                    text = super::pick::text("p.full_text", "d")
                ),
                &[&public_id, &CPC_1014_TERM],
            )
            .await?;
        Ok(row.map(|r| {
            (
                r.get(0),
                SimilarSourceMeta {
                    solution_uid: r.get(1),
                    cc_rejection: r.get::<_, Option<i32>>(2).map(|text_chars| CcRejection {
                        text_chars,
                        cites_1014: r.get(3),
                    }),
                    seat_paths: r.get::<_, Option<Vec<String>>>(4).unwrap_or_default(),
                },
            )
        }))
    }

    /// The espece leg: top-k neighbours of the edge chunks' embeddings (first and
    /// last, max-pooled per decision) among the decisions in `seats`, overfetched to
    /// absorb the exclusions. Exact under [`ESPECE_EXACT_MAX_DECISIONS`], above it
    /// the union of the vector indexes of `arms`, the seats of `seats` that have one.
    #[tracing::instrument(name = "db.similar_espece_knn", skip(self, seats, arms), fields(db.system = "postgresql"))]
    pub async fn similar_espece_knn(
        &self,
        source_id: i64,
        seats: &[String],
        arms: &[String],
        limit: usize,
    ) -> Result<Vec<i64>> {
        let scope_decisions: i64 = self
            .conn
            .query_one(
                "SELECT coalesce(sum(n), 0)::bigint FROM corpus_counts
                 WHERE dimension = 'seat' AND value = ANY($1)",
                &[&seats],
            )
            .await?
            .get(0);
        let outer_limit = (limit as i64) * ESPECE_OVERFETCH_FACTOR;
        let inner_limit = (limit as i64) * SIMILAR_INNER_LIMIT_FACTOR;
        let exact = scope_decisions < ESPECE_EXACT_MAX_DECISIONS;
        let candidates = if exact {
            // `+ 0` keeps the order off the vector index, whose scan would walk past the scope.
            format!(
                "SELECT c.decision_id, c.embedding <=> src.embedding AS distance
                 FROM decisions dn JOIN decision_chunks c ON c.decision_id = dn.id
                 WHERE c.embedding IS NOT NULL
                   AND c.decision_id <> $1
                   AND dn.seat_paths && $2::text[]
                   AND dn.deleted_at IS NULL
                 ORDER BY (c.embedding <=> src.embedding) + 0
                 LIMIT {inner_limit}"
            )
        } else {
            if arms.is_empty() {
                return Ok(Vec::new());
            }
            let union: Vec<String> = arms
                .iter()
                .map(|seat| {
                    super::chunks::vector_arm(
                        seat,
                        "c.decision_id, c.embedding <=> src.embedding AS distance",
                        " AND c.decision_id <> $1",
                        &inner_limit.to_string(),
                    )
                })
                .collect();
            format!(
                "SELECT decision_id, distance FROM ({}) u ORDER BY distance LIMIT {inner_limit}",
                union.join(" UNION ALL ")
            )
        };
        let query = format!(
            "{SOURCE_EMBEDDINGS},
            neighbors AS MATERIALIZED (
              SELECT
                cand.decision_id,
                1 - cand.distance AS score
              FROM source src
              JOIN LATERAL ({candidates}) cand ON TRUE
            )
            SELECT n.decision_id
            FROM neighbors n
            GROUP BY n.decision_id
            ORDER BY MAX(n.score) DESC, n.decision_id
            LIMIT {outer_limit}"
        );
        if exact {
            self.similar_knn(&query, &[&source_id, &seats], None).await
        } else {
            self.similar_knn(&query, &[&source_id], None).await
        }
    }

    /// The principe KNN leg: the same ANN over the notable decisions' passages,
    /// read from their own partial index.
    #[tracing::instrument(name = "db.similar_principe_knn", skip(self), fields(db.system = "postgresql"))]
    pub async fn similar_principe_knn(&self, source_id: i64, limit: usize) -> Result<Vec<i64>> {
        let limit = limit as i64;
        let query = format!(
            "{SOURCE_EMBEDDINGS},
            neighbors AS MATERIALIZED (
              SELECT
                cand.decision_id,
                1 - cand.distance AS score
              FROM source src
              JOIN LATERAL (
                SELECT
                  c.decision_id,
                  c.embedding <=> src.embedding AS distance
                FROM decision_chunks c
                WHERE c.embedding IS NOT NULL
                  AND c.decision_id <> $1
                  AND c.publication_codes && {notable}
                ORDER BY distance
                LIMIT {limit}
              ) cand ON TRUE
            )
            SELECT n.decision_id
            FROM neighbors n
            GROUP BY n.decision_id
            ORDER BY MAX(n.score) DESC, n.decision_id
            LIMIT {limit}",
            notable = notable_array(),
        );
        self.similar_knn(&query, &[&source_id], Some(PRINCIPE_KNN_PROBES))
            .await
    }

    /// An ANN query (one `decision_id` column), under `SET LOCAL vchordrq.probes` when given.
    async fn similar_knn(
        &self,
        query: &str,
        params: &[&(dyn ToSql + Sync)],
        probes: Option<u32>,
    ) -> Result<Vec<i64>> {
        let probes = probes
            .map(|p| format!("; SET LOCAL vchordrq.probes = {p}"))
            .unwrap_or_default();
        self.conn.batch_execute(&format!("BEGIN{probes}")).await?;
        let rows = self.conn.query(query, params).await;
        match &rows {
            Ok(_) => self.conn.batch_execute("COMMIT").await?,
            Err(_) => {
                let _ = self.conn.batch_execute("ROLLBACK").await;
            }
        }
        Ok(rows?.iter().map(|r| r.get(0)).collect())
    }

    /// The citation graph's legs of the principe panel.
    #[tracing::instrument(name = "db.similar_graph", skip(self), fields(db.system = "postgresql"))]
    pub async fn similar_graph(&self, source_id: i64, limit: usize) -> Result<SimilarGraph> {
        let limit = limit as i64;
        let notable: Vec<&str> = NOTABLE_CODES.to_vec();
        let majeure = vec!["r", "A"];

        let direct_rows = self
            .conn
            .query(
                "
                SELECT t.id
                FROM case_citation cc
                JOIN decisions t ON t.id = cc.target_decision_id
                WHERE cc.decision_id = $1
                  AND t.publication_codes && $2
                GROUP BY t.id
                ORDER BY bool_or(t.publication_codes && $3) DESC,
                         MAX(t.date_lecture) DESC NULLS LAST, t.id
                LIMIT $4
                ",
                &[&source_id, &notable, &majeure, &limit],
            )
            .await?;

        // Shared rare articles: the source's article terms (`text_uid|num_key`), kept
        // under the rarity cap, looked up in the notable decisions' articles through
        // their partial GIN, scored Σ ln(N/df) with N the planner's estimate.
        let idf_query = format!(
            "
            WITH terms AS (
              SELECT DISTINCT t
              FROM legal_citation lc, unnest(public.lj_cit_terms(lc.spans)) AS t
              WHERE lc.decision_id = $1 AND position('|' in t) > 0
            ),
            rare AS (
              SELECT t.t, s.decision_count
              FROM terms t
              JOIN citing_decision_counts s ON s.cited_term = t.t
              WHERE s.decision_count < {IDF_RARE_DF_CAP}
              ORDER BY s.decision_count ASC
              LIMIT {IDF_MAX_RARE_TERMS}
            )
            SELECT d2.id
            FROM rare r
            JOIN decisions d2 ON d2.legal_article_composite @> ARRAY[r.t]
            WHERE d2.publication_codes && {notable}
              AND d2.deleted_at IS NULL
              AND d2.id <> $1
            GROUP BY d2.id
            ORDER BY sum(ln(
                         (SELECT greatest(reltuples, 1)::float8 FROM pg_class
                          WHERE oid = 'decisions'::regclass)
                         / r.decision_count::float8
                     )) DESC,
                     d2.id
            LIMIT $2
            ",
            notable = notable_array(),
        );
        let idf_rows = self.conn.query(&idf_query, &[&source_id, &limit]).await?;

        Ok(SimilarGraph {
            direct: direct_rows.iter().map(|r| r.get(0)).collect(),
            idf: idf_rows.iter().map(|r| r.get(0)).collect(),
        })
    }

    /// The case's chronology over `decision_links`, which the espece panel leaves out.
    #[tracing::instrument(name = "db.similar_chronology", skip(self), fields(db.system = "postgresql"))]
    pub async fn similar_chronology(&self, source_id: i64) -> Result<Vec<i64>> {
        let rows = self
            .conn
            .query(
                "
                WITH RECURSIVE chain(id, depth) AS (
                    SELECT $1::bigint, 0
                    UNION
                    SELECT CASE WHEN dl.decision_id = c.id THEN dl.target_decision_id
                                ELSE dl.decision_id END,
                           c.depth + 1
                    FROM chain c
                    JOIN decision_links dl
                      ON dl.target_decision_id IS NOT NULL
                     AND (dl.decision_id = c.id OR dl.target_decision_id = c.id)
                    WHERE c.depth < 8
                )
                SELECT DISTINCT id FROM chain WHERE id <> $1
                ",
                &[&source_id],
            )
            .await?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assemble_principe_direct_then_accord_then_interleaved() {
        let out = assemble_principe(&[1], &[2, 3, 4], &[3, 5, 6], 6);
        assert_eq!(out, vec![1, 3, 2, 5, 4, 6]);
    }

    #[test]
    fn assemble_principe_caps_and_dedups_direct() {
        let out = assemble_principe(&[2], &[2, 3], &[4, 5], 3);
        assert_eq!(out, vec![2, 4, 3]);
    }

    #[test]
    fn notable_partial_indexes_hold_the_legs_literal() {
        let release = include_str!("../../migrations/0512_release_2026_12_01.sql");
        for index in ["idx_decisions_notable_articles", "chunks_vec_notable"] {
            let ddl = release
                .split_once(&format!(
                    "CREATE INDEX CONCURRENTLY IF NOT EXISTS {index} ON "
                ))
                .expect("index in release migration")
                .1
                .split_once(';')
                .expect("terminated index DDL")
                .0;
            assert!(ddl.ends_with(&format!("WHERE publication_codes && {}", notable_array())));
        }
    }

    #[test]
    fn assemble_principe_empty_legs() {
        assert_eq!(assemble_principe(&[], &[], &[7, 8], 4), vec![7, 8]);
        assert!(assemble_principe(&[], &[], &[], 4).is_empty());
    }

    fn gate_meta(solution: Option<&str>, cc_rejection: Option<(i32, bool)>) -> SimilarSourceMeta {
        SimilarSourceMeta {
            solution_uid: solution.map(str::to_string),
            cc_rejection: cc_rejection.map(|(text_chars, cites_1014)| CcRejection {
                text_chars,
                cites_1014,
            }),
            seat_paths: Vec::new(),
        }
    }

    #[test]
    fn gate_withdrawal_cuts_both_panels() {
        let m = gate_meta(Some("solution:DESISTEMENT"), None);
        assert!(similar_principe_gated(&m));
        assert!(similar_espece_gated(&m));
    }

    #[test]
    fn gate_no_need_to_rule_cuts_principe_only() {
        let m = gate_meta(Some("solution:NON_LIEU_A_STATUER"), None);
        assert!(similar_principe_gated(&m));
        assert!(!similar_espece_gated(&m));
    }

    #[test]
    fn gate_short_cc_1014_rejection_only() {
        let rejet = Some("solution:REJET");
        assert!(similar_principe_gated(&gate_meta(
            rejet,
            Some((2_400, true))
        )));
        assert!(!similar_principe_gated(&gate_meta(
            rejet,
            Some((8_000, true))
        )));
        assert!(!similar_principe_gated(&gate_meta(
            rejet,
            Some((2_000, false))
        )));
        assert!(!similar_principe_gated(&gate_meta(rejet, None)));
        assert!(!similar_principe_gated(&gate_meta(None, None)));
    }

    #[test]
    fn panels_leave_principe_and_chronology_out_of_espece() {
        let legs = SimilarLegs {
            direct: vec![10],
            idf: vec![11],
            chronology: vec![20],
            principe_knn: vec![12],
            espece_knn: vec![10, 20, 30, 31, 32, 33, 34],
        };
        let p = SimilarPanels::assemble(&gate_meta(None, None), legs, 4);
        assert_eq!(p.principe, vec![10, 11, 12]);
        assert_eq!(p.espece, vec![30, 31, 32, 33]);
        assert!(!p.abstained);
    }
}
