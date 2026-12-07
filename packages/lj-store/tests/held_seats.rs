//! A held seat's decision is counted, addressed, listed and found nowhere, and a decision
//! with no seat is served.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::DecisionRepository;
use tokio::sync::OnceCell;

static SEEDED: OnceCell<()> = OnceCell::const_new();

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

/// A French and a US decision, each with its text, and a decision with no seat.
async fn base() -> (deadpool_postgres::Pool, Connection) {
    SEEDED
        .get_or_init(|| async {
            let pool = build_pool(&url(), 1).unwrap();
            let conn = pool.get().await.unwrap();
            conn.batch_execute("SET statement_timeout = 0")
                .await
                .unwrap();
            apply_migrations(&conn, MigrationIntent::Apply)
                .await
                .unwrap();
            conn.batch_execute(
                "INSERT INTO jurisdiction (code, jurisdiction_type, label, source_code) VALUES \
                   ('ta_held_fr', 'TA', 'Tribunal administratif', 'ta_held_fr'), \
                   ('us_held_ca1', 'CA', 'Court of Appeals for the First Circuit', 'us_held_ca1')",
            )
            .await
            .unwrap();
            let day = NaiveDate::from_ymd_opt(2024, 3, 5).unwrap();
            for (code, jt, public_id, ecli, paths) in [
                ("ta_held_fr", "TA", "held-fr", "ECLI:FR:TAHELD:2024:1", vec!["FR", "FR.TA"]),
                ("us_held_ca1", "CA", "held-us", "ECLI:US:CA1HELD:2024:1", vec!["US", "US.F", "US.F.CA1"]),
                ("ta_held_fr", "TA", "held-none", "ECLI:FR:TAHELD:2024:2", vec![]),
            ] {
                let paths: Option<Vec<String>> = (!paths.is_empty())
                    .then(|| paths.into_iter().map(String::from).collect());
                let id: i64 = conn
                    .query_one(
                        "INSERT INTO decisions (jurisdiction_type, jurisdiction_code, public_id, ecli, \
                                                date_lecture, docket_numbers, seat_paths) \
                         VALUES ($1, $2, $3, $4, $5, ARRAY['1'], $6) RETURNING id",
                        &[&jt, &code, &public_id, &ecli, &day, &paths],
                    )
                    .await
                    .unwrap()
                    .get(0);
                conn.execute(
                    "INSERT INTO decision_text (decision_id, lang, text_status, full_text, \
                                                jurisdiction_type, seat_paths) \
                     VALUES ($1, 'fr', 'authentic', 'heldword appeal', $2, $3)",
                    &[&id, &jt, &paths],
                )
                .await
                .unwrap();
            }
        })
        .await;
    let pool = build_pool(&url(), 1).unwrap();
    let conn = pool.get().await.unwrap();
    (pool, conn)
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_held_decision_is_counted_nowhere() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    repo.rebuild_corpus_counts().await.unwrap();
    repo.rebuild_jurisdiction_year_counts().await.unwrap();
    let seats: Vec<String> = conn
        .query(
            "SELECT value FROM corpus_counts WHERE dimension = 'seat'",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert!(seats.contains(&"FR.TA".to_string()), "{seats:?}");
    assert!(
        !seats.iter().any(|s| s == "US" || s.starts_with("US.")),
        "{seats:?}"
    );
    let courts: Vec<String> = conn
        .query(
            "SELECT jurisdiction_code FROM jurisdiction_year_counts",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert!(courts.contains(&"ta_held_fr".to_string()), "{courts:?}");
    assert!(!courts.contains(&"us_held_ca1".to_string()), "{courts:?}");
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_held_decision_has_no_address() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    assert!(repo
        .decision_jurisdiction("held-fr")
        .await
        .unwrap()
        .is_some());
    assert!(repo
        .decision_jurisdiction("held-us")
        .await
        .unwrap()
        .is_none());
    assert!(repo
        .decision_jurisdiction("held-none")
        .await
        .unwrap()
        .is_some());
    assert!(repo
        .decisions_by_ecli("ECLI:US:CA1HELD:2024:1")
        .await
        .unwrap()
        .is_empty());
    let listed: Vec<String> = repo
        .iter_decisions_for_sitemap(1000)
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.0)
        .collect();
    assert!(listed.contains(&"held-fr".to_string()));
    assert!(listed.contains(&"held-none".to_string()));
    assert!(!listed.contains(&"held-us".to_string()));
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_held_decision_is_not_found() {
    let (_pool, conn) = base().await;
    let held = lj_store::held::bm25().unwrap();
    let mut found: Vec<i64> = conn
        .query(
            &format!(
                "SELECT t.decision_id FROM decision_text t \
                 WHERE t.id @@@ paradedb.boolean( \
                   must => ARRAY[paradedb.match('full_text', 'heldword')], \
                   must_not => ARRAY[{held}])"
            ),
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    let served: Vec<i64> = conn
        .query(
            "SELECT id FROM decisions WHERE public_id IN ('held-fr', 'held-none') ORDER BY id",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    found.sort();
    assert_eq!(found, served);
}
