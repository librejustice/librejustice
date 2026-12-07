//! Which JORF issues `embed-publications` embeds: an issue never embedded, and again once one of
//! its acts or its table changed, a write that changes nothing left out.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::build_pool;
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{
    DecisionRepository, Edition, IssuePlacement, JournalIssueRow, PublicationPassage,
    PublicationPassageWrite,
};
use serde_json::json;

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

const FR: Edition<'static> = Edition {
    language: "fr",
    status: "authentic",
};

fn issue(toc: serde_json::Value) -> JournalIssueRow {
    JournalIssueRow {
        issue_uid: "JORFCONTQUEUE1".to_string(),
        journal_code: "JORF".to_string(),
        num: Some("1".to_string()),
        date_publi: NaiveDate::from_ymd_opt(2020, 1, 2),
        eli: None,
        title: "JORF n° 1 du 2 janvier 2020".to_string(),
        toc,
    }
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn an_issue_is_embedded_again_once_its_acts_change() {
    let pool = build_pool(&url(), 1).unwrap();
    let conn = pool.get().await.unwrap();
    conn.batch_execute("SET statement_timeout = 0")
        .await
        .unwrap();
    apply_migrations(&conn, MigrationIntent::Apply)
        .await
        .unwrap();
    let repo = DecisionRepository::new(&conn);
    let toc = json!([{"heading": "Décrets", "level": 1, "items": [{"text": "JORFTEXTQUEUE1", "title": "Décret"}]}]);
    repo.upsert_journal_issues(FR, &[issue(toc.clone())])
        .await
        .unwrap();
    conn.batch_execute(
        "INSERT INTO text_publication (text_uid, language, status, journal_code, title, articles)
         VALUES ('JORFTEXTQUEUE1', 'fr', 'authentic', 'JORF', 'Décret', '{\"A1\": {\"text\": \"Un.\"}}')",
    )
    .await
    .unwrap();
    repo.place_publications(
        FR,
        &[IssuePlacement {
            text_uid: "JORFTEXTQUEUE1".to_string(),
            issue_uid: "JORFCONTQUEUE1".to_string(),
            issue_rank: 1,
        }],
    )
    .await
    .unwrap();
    let queue = repo.publication_embed_queue().await.unwrap();
    assert_eq!(queue.len(), 1, "an issue never embedded");

    let read = repo.publication_embed_input(&queue[0]).await.unwrap();
    assert_eq!(read.acts.len(), 1);
    repo.replace_publication_passages(&PublicationPassageWrite {
        issue: queue[0].clone(),
        version: read.version,
        passages: vec![PublicationPassage {
            acts: vec![("JORFTEXTQUEUE1".to_string(), 0, 10)],
            embedding: vec![0.1; 1024],
        }],
    })
    .await
    .unwrap();
    assert!(repo.publication_embed_queue().await.unwrap().is_empty());

    repo.upsert_journal_issues(FR, &[issue(toc)]).await.unwrap();
    conn.batch_execute(
        "UPDATE text_publication SET articles = articles WHERE text_uid = 'JORFTEXTQUEUE1'",
    )
    .await
    .unwrap();
    assert!(
        repo.publication_embed_queue().await.unwrap().is_empty(),
        "a write that changes nothing"
    );

    conn.batch_execute(
        "UPDATE text_publication SET articles = '{\"A1\": {\"text\": \"Deux.\"}}' WHERE text_uid = 'JORFTEXTQUEUE1'",
    )
    .await
    .unwrap();
    assert_eq!(
        repo.publication_embed_queue().await.unwrap().len(),
        1,
        "an act that changed"
    );
}
