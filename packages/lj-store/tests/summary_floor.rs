//! A text the summaries queue turns away leaves every summary queue, and its decision is embedded as if it carried one.

use chrono::NaiveDate;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{DecisionRepository, EmbedScope};
use serde_json::json;

const V: i16 = 2;

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

/// A decision embedded at `V` behind no summary, its one text in English and without one.
async fn decision(conn: &Connection, name: &str) -> i64 {
    let id: i64 = conn
        .query_one(
            "INSERT INTO decisions (jurisdiction_type, jurisdiction_code, public_id, date_lecture, embed_version) \
             VALUES ('CA', 'ca_floor', $1, $2, $3) RETURNING id",
            &[&name, &NaiveDate::from_ymd_opt(2024, 3, 1).unwrap(), &V],
        )
        .await
        .unwrap()
        .get(0);
    let source_uid = format!("judilibre/{name}");
    conn.execute(
        "INSERT INTO decision_sources (decision_id, source, source_uid, content_checksum, payload_format, source_fields, lang) \
         VALUES ($1, 'judilibre', $2, 'x', 'json', $3, 'eng')",
        &[&id, &source_uid, &json!({})],
    )
    .await
    .unwrap();
    conn.execute(
        "SELECT decision_text_put($1, $2, 'en', 'Dismisses the appeal', NULL)",
        &[&id, &source_uid],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO decision_chunks (decision_id, chunk_index, jurisdiction_type, char_start, char_end, embedding, zones) \
         VALUES ($1, 0, 'CA', 0, 18, quantize_to_rabitq8(array_fill(0.1::real, ARRAY[1024])::vector)::rabitq8(1024), '{text}')",
        &[&id],
    )
    .await
    .unwrap();
    id
}

async fn queued(repo: &DecisionRepository<'_>, id: i64) -> Vec<String> {
    repo.iter_decisions_missing_summary(12, 100, None, 0, false, false, &[])
        .await
        .unwrap()
        .into_iter()
        .flatten()
        .filter(|row| row.decision_id == id)
        .map(|row| row.lang)
        .collect()
}

async fn readers(repo: &DecisionRepository<'_>, id: i64) -> Vec<String> {
    repo.iter_reader_summaries("fr", 12, 100, None, false, &[], &[])
        .await
        .unwrap()
        .into_iter()
        .flatten()
        .filter(|row| row.decision_id == id)
        .map(|row| row.lang)
        .collect()
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_text_turned_away_leaves_the_queues_and_its_decision_is_embedded() {
    let pool = build_pool(&url(), 1).unwrap();
    let conn = pool.get().await.unwrap();
    conn.batch_execute("SET statement_timeout = 0")
        .await
        .unwrap();
    apply_migrations(&conn, MigrationIntent::Apply)
        .await
        .unwrap();
    conn.batch_execute(
        "INSERT INTO jurisdiction (code, jurisdiction_type, label, source_code) \
         VALUES ('ca_floor', 'CA', 'Cour d''appel', 'ca_floor')",
    )
    .await
    .unwrap();
    let repo = DecisionRepository::new(&conn);
    let short = decision(&conn, "short").await;
    let summarised = EmbedScope {
        summarised: true,
        by_jurisdiction: false,
        multilingual: false,
        any_generation: false,
    };

    assert_eq!(queued(&repo, short).await, ["en"]);
    assert_eq!(readers(&repo, short).await, ["en"]);
    assert!(repo
        .embed_scope(&[short], summarised)
        .await
        .unwrap()
        .is_empty());

    repo.set_no_summary(short, "en").await.unwrap();

    assert!(queued(&repo, short).await.is_empty());
    assert!(readers(&repo, short).await.is_empty());
    assert_eq!(
        repo.embed_scope(&[short], summarised).await.unwrap(),
        [short]
    );
    assert!(!repo
        .embed_queue(V, true, (0, 1), summarised, None)
        .await
        .unwrap()
        .contains(&short));
}
