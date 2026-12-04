//! A modifying law's article LEGI dates 2999-01-01 reads as its JORF version: in the tree at a
//! date from the JORF start, with the JORF body; an article without a JORF version stays out.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{DecisionRepository, LegalTextRow};
use tokio::sync::OnceCell;

static MIGRATED: OnceCell<()> = OnceCell::const_new();
const TEXT: &str = "JORFTEXTUNDATED1";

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
    (pool, conn)
}

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_modifying_article_reads_as_its_jorf_version() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    repo.upsert_legal_text(&LegalTextRow {
        text_uid: TEXT.to_string(),
        jurisdiction: "FR".to_string(),
        title: "Loi modifiant un code".to_string(),
        title_key: "loi modifiant un code".to_string(),
        nature: "LOI".to_string(),
        last_modified: None,
        date_texte: Some(d("2026-11-26")),
        date_publi: Some(d("2026-11-27")),
        eli: None,
        nor: None,
        instrument_key: None,
        status: None,
    })
    .await
    .unwrap();
    conn.batch_execute(&format!(
        "INSERT INTO legal_article (source, source_uid, text_uid, num, num_key, status, \
                                    date_debut, date_fin, texte, content_checksum) VALUES \
         ('jorf', 'JORFARTIU1', '{TEXT}', '1', '1', '', '2026-11-27', '2998-12-31', \
          'Le code est ainsi modifié : un alinéa est ajouté.', 1), \
         ('legifrance', 'LEGIARTIU1', '{TEXT}', '1', '1', '', '2999-01-01', NULL, \
          'A modifié les dispositions suivantes : - Code, art. 1', 2), \
         ('jorf', 'JORFARTIU2', '{TEXT}', '2', '2', '', '2026-11-27', '2026-11-27', \
          'La charge est compensée.', 3), \
         ('legifrance', 'LEGIARTIU2', '{TEXT}', '2', '2', 'VIGUEUR', '2026-11-28', NULL, \
          'La charge est compensée.', 3), \
         ('legifrance', 'LEGIARTIU3', '{TEXT}', '3', '3', '', '2999-01-01', NULL, \
          'A modifié les dispositions suivantes : - Code, art. 2', 4); \
         INSERT INTO legal_toc_edge (owner_uid, text_uid, seq, child_kind, child_uid, \
                                     child_num_key, label, etat, date_debut, date_fin) VALUES \
         ('{TEXT}', '{TEXT}', 0, 'article', 'LEGIARTIU1', '1', '1', '', '2999-01-01', NULL), \
         ('{TEXT}', '{TEXT}', 1, 'article', 'LEGIARTIU2', '2', '2', 'VIGUEUR', '2026-11-28', NULL), \
         ('{TEXT}', '{TEXT}', 2, 'article', 'LEGIARTIU3', '3', '3', '', '2999-01-01', NULL);"
    ))
    .await
    .unwrap();

    let keys = |at: &'static str| {
        let repo = &repo;
        async move {
            repo.toc_tree(TEXT, d(at))
                .await
                .unwrap()
                .into_iter()
                .filter_map(|r| r.child_num_key)
                .collect::<Vec<_>>()
        }
    };
    assert!(
        keys("2026-11-26").await.is_empty(),
        "nothing before publication"
    );
    assert_eq!(keys("2026-11-27").await, ["1"], "the JORF start");
    assert_eq!(
        keys("2026-12-01").await,
        ["1", "2"],
        "article 3 has no JORF version and stays out"
    );

    let bodies = repo
        .article_bodies(TEXT, &["LEGIARTIU1", "LEGIARTIU2"])
        .await
        .unwrap();
    let one = &bodies["LEGIARTIU1"];
    assert_eq!(
        one.texte.as_deref(),
        Some("Le code est ainsi modifié : un alinéa est ajouté.")
    );
    assert_eq!(one.date_debut, d("2026-11-27"));
    let two = &bodies["LEGIARTIU2"];
    assert_eq!(two.texte.as_deref(), Some("La charge est compensée."));
    assert_eq!(
        two.date_debut,
        d("2026-11-28"),
        "a dated version keeps its own"
    );
}
