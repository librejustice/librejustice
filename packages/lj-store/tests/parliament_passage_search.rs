//! The passages' leg of the norms search: its BM25 ranks fused by RRF with the nearest vectors'.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{DecisionRepository, ParliamentPassageHit};
use pgvector::Vector;

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

/// A vector of 512 dimensions along `axis`, tilted by `tilt` towards the next one.
fn unit(axis: usize, tilt: f32) -> Vec<f32> {
    let mut v = vec![0.0; 512];
    v[axis] = 1.0;
    v[axis + 1] = tilt;
    v
}

async fn passage(
    conn: &Connection,
    rank: i32,
    heading: &str,
    text: &str,
    vector: Option<Vec<f32>>,
) {
    let id: i64 = conn
        .query_one(
            "INSERT INTO parliament_passage (document_uid, rank, zone, heading, text, content_checksum)
             VALUES ('RAPPANR5L17B0001', $1, 'body', $2, $3, 0) RETURNING id",
            &[&rank, &heading, &text],
        )
        .await
        .unwrap()
        .get(0);
    if let Some(v) = vector {
        conn.execute(
            "INSERT INTO parliament_passage_vector (passage_id, piece, embedding)
             VALUES ($1, 0, quantize_to_rabitq4($2::vector)::rabitq4(512))",
            &[&id, &Vector::from(v)],
        )
        .await
        .unwrap();
    }
}

fn ranks(hits: Vec<ParliamentPassageHit>) -> Vec<i32> {
    hits.iter().map(|h| h.rank).collect()
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_passage_near_the_query_joins_those_its_words_find_below_those_both_legs_find() {
    let pool = build_pool(&url(), 1).unwrap();
    let conn = pool.get().await.unwrap();
    conn.batch_execute("SET statement_timeout = 0")
        .await
        .unwrap();
    apply_migrations(&conn, MigrationIntent::Apply)
        .await
        .unwrap();
    conn.execute(
        "INSERT INTO parliament_document (uid, chamber, kind, slug, source, source_uid, content_checksum)
         VALUES ('RAPPANR5L17B0001', 'an', 'RAPP', 'rapport-an-17-1', 'an', 'RAPPANR5L17B0001', 1)",
        &[],
    )
    .await
    .unwrap();
    passage(
        &conn,
        1,
        "Indemnisation",
        "L'assurance chômage indemnise le salarié privé d'emploi.",
        Some(unit(0, 0.2)),
    )
    .await;
    passage(
        &conn,
        2,
        "Financement",
        "Le financement de l'assurance chômage repose sur les contributions.",
        Some(unit(2, 0.0)),
    )
    .await;
    passage(
        &conn,
        3,
        "Allocation",
        "Le demandeur d'emploi perçoit une allocation de retour à l'emploi.",
        Some(unit(0, 0.0)),
    )
    .await;
    passage(&conn, 4, "Assurance chômage", "", None).await;
    let repo = DecisionRepository::new(&conn);

    let mut words = ranks(
        repo.search_parliament_passages("assurance chômage", None, 10)
            .await
            .unwrap(),
    );
    words.sort();
    assert_eq!(words, [1, 2]);

    let fused = ranks(
        repo.search_parliament_passages("assurance chômage", Some(&unit(0, 0.0)), 10)
            .await
            .unwrap(),
    );
    assert_eq!(fused.len(), 3, "{fused:?}");
    assert_eq!(fused[2], 3, "{fused:?}");
}
