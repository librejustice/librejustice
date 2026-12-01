//! A writer takes back the keys it refuses only from the decisions no stronger writer named.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::DecisionRepository;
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
            conn.batch_execute(
                "INSERT INTO jurisdiction (code, jurisdiction_type, label, source_code) \
                 VALUES ('ce_keys', 'CE', 'Conseil d''État', 'ce_keys')",
            )
            .await
            .unwrap();
        })
        .await;
    let pool = build_pool(&url(), 1).unwrap();
    let conn = pool.get().await.unwrap();
    (pool, conn)
}

async fn named(conn: &Connection, public_id: &str, name: &str, source: &str, keys: &[&str]) -> i64 {
    conn.query_one(
        "INSERT INTO decisions (jurisdiction_type, jurisdiction_code, public_id, date_lecture, \
         docket_numbers, case_name, case_name_source, case_name_keys) \
         VALUES ('CE', 'ce_keys', $1, '1933-05-19', '{}', $2, $3, $4) RETURNING id",
        &[&public_id, &name, &source, &keys],
    )
    .await
    .unwrap()
    .get(0)
}

async fn keys(conn: &Connection, id: i64) -> Option<Vec<String>> {
    conn.query_one("SELECT case_name_keys FROM decisions WHERE id = $1", &[&id])
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn doctrine_takes_back_a_common_word_from_its_own_names_only() {
    let (_pool, conn) = base().await;
    let wiki = named(
        &conn,
        "keys-wiki",
        "Benjamin",
        "wikimedia",
        &["benjamin", "benjamin et syndicat"],
    )
    .await;
    let doctrine = named(
        &conn,
        "keys-doctrine",
        "Philippe",
        "doctrine",
        &["philippe", "philippe dupont"],
    )
    .await;
    let pairs = vec![
        (wiki, "benjamin".to_string()),
        (doctrine, "philippe".to_string()),
    ];

    DecisionRepository::new(&conn)
        .drop_case_name_keys("doctrine", &pairs)
        .await
        .unwrap();

    assert_eq!(
        keys(&conn, wiki).await,
        Some(vec![
            "benjamin".to_string(),
            "benjamin et syndicat".to_string()
        ])
    );
    assert_eq!(
        keys(&conn, doctrine).await,
        Some(vec!["philippe dupont".to_string()])
    );
}
