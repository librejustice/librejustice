//! A record a reload retired, put back on its decision by the record that took its place.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::DecisionRepository;
use serde_json::json;

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

async fn decision(conn: &Connection, public_id: &str, uid: &str, retired: bool) -> i64 {
    let id: i64 = conn
        .query_one(
            "INSERT INTO decisions (jurisdiction_type, jurisdiction_code, public_id, date_lecture) \
             VALUES ('CE', 'ce_restore', $1, $2) RETURNING id",
            &[&public_id, &NaiveDate::from_ymd_opt(1845, 2, 28).unwrap()],
        )
        .await
        .unwrap()
        .get(0);
    conn.execute(
        "INSERT INTO decision_sources (decision_id, source, source_uid, content_checksum, payload_format, source_fields) \
         VALUES ($1, 'gallica', $2, 'x', 'html', $3)",
        &[&id, &uid, &json!({"case_name": "Spenlé"})],
    )
    .await
    .unwrap();
    conn.execute(
        "SELECT decision_text_put($1, $2, 'fr', 'Le Conseil d''État', NULL)",
        &[&id, &uid],
    )
    .await
    .unwrap();
    if retired {
        DecisionRepository::new(conn).delete(uid).await.unwrap();
    }
    id
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_retired_record_takes_back_its_decision_and_its_successors_decision_leaves() {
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
         VALUES ('ce_restore', 'CE', 'Conseil d''État', 'ce_restore')",
    )
    .await
    .unwrap();
    let keeper = decision(&conn, "restore-keeper", "gallica/a/f101/641", true).await;
    let copy = decision(&conn, "restore-copy", "gallica/a/f101/16641", false).await;
    let citing = decision(&conn, "restore-citing", "gallica/a/f102/16700", false).await;
    let shared = decision(&conn, "restore-shared", "gallica/a/f103/16800", false).await;
    conn.execute(
        "INSERT INTO decision_sources (decision_id, source, source_uid, content_checksum, payload_format) \
         VALUES ($1, 'rgd', 'rgd/1', 'x', 'html')",
        &[&shared],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO decision_links (decision_id, link_type, target_court, target_decision_id, extract_version) \
         VALUES ($1, 'POURVOI_CONTRE', 'x', $2, 1)",
        &[&citing, &copy],
    )
    .await
    .unwrap();

    let repo = DecisionRepository::new(&conn);
    let retired = repo
        .retired_provenances("gallica", "gallica/a/")
        .await
        .unwrap();
    assert_eq!(
        retired
            .iter()
            .map(|(u, id, _)| (u.as_str(), *id))
            .collect::<Vec<_>>(),
        vec![("gallica/a/f101/641", keeper)]
    );
    assert!(repo
        .restore_onto("gallica/a/f101/641", keeper, "gallica/a/f103/16800")
        .await
        .is_err());

    repo.restore_onto("gallica/a/f101/641", keeper, "gallica/a/f101/16641")
        .await
        .unwrap();

    let (on, active, checksum): (i64, bool, String) = conn
        .query_one(
            "SELECT decision_id, deleted_at IS NULL, content_checksum FROM decision_sources \
             WHERE source_uid = 'gallica/a/f101/16641'",
            &[],
        )
        .await
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .unwrap();
    assert_eq!((on, active, checksum.as_str()), (keeper, true, ""));
    let (live, public_id): (bool, String) = conn
        .query_one(
            "SELECT deleted_at IS NULL, public_id FROM decisions WHERE id = $1",
            &[&keeper],
        )
        .await
        .map(|r| (r.get(0), r.get(1)))
        .unwrap();
    assert_eq!((live, public_id.as_str()), (true, "restore-keeper"));
    let left: i64 = conn
        .query_one(
            "SELECT (SELECT count(*) FROM decisions WHERE id = $1) \
                  + (SELECT count(*) FROM decision_sources WHERE source_uid = 'gallica/a/f101/641')",
            &[&copy],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
    let target: i64 = conn
        .query_one(
            "SELECT target_decision_id FROM decision_links WHERE decision_id = $1",
            &[&citing],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(target, keeper);
}
