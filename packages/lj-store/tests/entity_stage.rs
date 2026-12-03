//! A staged registry written by chunks of uids. Against an empty Postgres with ParadeDB
//! and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{
    DecisionRepository, EntityHistoryWriteItem, EntityWriteItem, StageApplied,
};
use tokio::sync::OnceCell;

static MIGRATED: OnceCell<()> = OnceCell::const_new();

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

async fn base() -> (deadpool_postgres::Pool, Connection) {
    MIGRATED
        .get_or_init(|| async {
            let pool = build_pool(&url(), 1).unwrap();
            let conn = pool.get().await.unwrap();
            conn.batch_execute("SET statement_timeout = 0")
                .await
                .unwrap();
            apply_migrations(&conn, MigrationIntent::Apply)
                .await
                .unwrap();
        })
        .await;
    let pool = build_pool(&url(), 1).unwrap();
    let conn = pool.get().await.unwrap();
    conn.batch_execute("BEGIN").await.unwrap();
    (pool, conn)
}

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn company(uid: &str, name: &str, created: Option<NaiveDate>) -> EntityWriteItem {
    EntityWriteItem {
        uid: uid.to_string(),
        nature: "morale_privee",
        denomination: name.to_string(),
        sigle: None,
        forme: Some("5710".to_string()),
        active: true,
        surname_key: None,
        category: "entreprises",
        ape: None,
        barreau: None,
        alt_denominations: Vec::new(),
        activity: None,
        created,
    }
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_staged_registry_writes_what_changed_and_deletes_what_is_gone() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    conn.batch_execute(
        "INSERT INTO entity (uid, nature, denomination, denominations, forme, active, \
                             category, decision_count, created) VALUES \
         ('stage:700000001', 'morale_privee', 'GONE FIRST', '[{\"d\": \"GONE FIRST\"}]', \
          '5710', true, 'entreprises', 0, NULL), \
         ('stage:700000002', 'morale_privee', 'SAME', '[{\"d\": \"SAME\"}]', \
          '5710', true, 'entreprises', 3, '2001-02-03'), \
         ('stage:700000003', 'morale_privee', 'BEFORE', '[{\"d\": \"BEFORE\"}]', \
          '5710', true, 'entreprises', 5, NULL), \
         ('stage:799999999', 'morale_privee', 'GONE LAST', '[{\"d\": \"GONE LAST\"}]', \
          '5710', true, 'entreprises', 0, NULL), \
         ('rna:W700000001', 'morale_privee', 'ASSO', '[{\"d\": \"ASSO\"}]', \
          'association', true, 'associations', 2, NULL)",
    )
    .await
    .unwrap();
    let decision: i64 = conn
        .query_one(
            "INSERT INTO decisions (jurisdiction_type, public_id) \
             VALUES ('TA', 'test-stage-gone') RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    conn.execute(
        "INSERT INTO decision_actors (decision_id, extract_version, actors) \
         VALUES ($1, 1, '[{\"q\": \"p\", \"k\": \"gone first\", \"v\": \"GONE FIRST\", \
                           \"e\": \"stage:700000001\"}]')",
        &[&decision],
    )
    .await
    .unwrap();

    repo.entity_stage_init().await.unwrap();
    repo.entity_stage_copy(&[
        company("stage:700000002", "SAME", Some(day("2001-02-03"))),
        company("stage:700000003", "AFTER", Some(day("1990-01-01"))),
        company("stage:700000004", "NEW", Some(day("2024-05-06"))),
    ])
    .await
    .unwrap();
    repo.entity_history_stage_copy(&[EntityHistoryWriteItem {
        entity_uid: "stage:700000003".to_string(),
        denomination: "BEFORE".to_string(),
        date_debut: Some(day("1990-01-01")),
        date_fin: Some(day("2020-06-30")),
    }])
    .await
    .unwrap();

    let chunks = repo.entity_stage_chunks("stage", 2).await.unwrap();
    assert_eq!(
        chunks,
        vec![
            ("stage:".to_string(), "stage:700000004".to_string()),
            ("stage:700000004".to_string(), "stage;".to_string()),
        ]
    );
    let mut total = StageApplied::default();
    for (lo, hi) in &chunks {
        let a = repo.entity_stage_apply(lo, hi).await.unwrap();
        total.inserted += a.inserted;
        total.updated += a.updated;
        total.deleted += a.deleted;
        total.unlinked += a.unlinked;
    }
    assert_eq!(
        total,
        StageApplied {
            inserted: 1,
            updated: 1,
            deleted: 2,
            unlinked: 1,
        }
    );
    let terms: Vec<String> = conn
        .query_one(
            "SELECT public.lj_actor_terms(actors) FROM decision_actors WHERE decision_id = $1",
            &[&decision],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        terms,
        ["k|gone first"],
        "the actor of a deleted entity is pending again"
    );

    let rows = conn
        .query(
            "SELECT uid, denomination, denominations, decision_count, created FROM entity \
             WHERE uid LIKE 'stage:7%' OR uid = 'rna:W700000001' ORDER BY uid",
            &[],
        )
        .await
        .unwrap();
    let got: Vec<(String, String, serde_json::Value, i64, Option<NaiveDate>)> = rows
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4)))
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "rna:W700000001".to_string(),
                "ASSO".to_string(),
                serde_json::json!([{"d": "ASSO"}]),
                2,
                None
            ),
            (
                "stage:700000002".to_string(),
                "SAME".to_string(),
                serde_json::json!([{"d": "SAME"}]),
                3,
                Some(day("2001-02-03"))
            ),
            (
                "stage:700000003".to_string(),
                "AFTER".to_string(),
                serde_json::json!([
                    {"d": "AFTER"},
                    {"d": "BEFORE", "du": "1990-01-01", "au": "2020-06-30"}
                ]),
                5,
                Some(day("1990-01-01"))
            ),
            (
                "stage:700000004".to_string(),
                "NEW".to_string(),
                serde_json::json!([{"d": "NEW"}]),
                0,
                Some(day("2024-05-06"))
            ),
        ]
    );

    for (lo, hi) in &chunks {
        assert_eq!(
            repo.entity_stage_apply(lo, hi).await.unwrap(),
            StageApplied::default(),
            "a second pass over the same stock writes nothing"
        );
    }
}
