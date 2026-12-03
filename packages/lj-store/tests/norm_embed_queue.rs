//! Which article versions `embed-norms` embeds: a searched norm with a text, once per checksum,
//! and again when its text is rewritten under the same checksum, those without passages first;
//! a parliamentary question in its own queue and table, never the norms'.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{
    ArticleTextDrift, ArticleTextWrite, BodyWrite, DecisionRepository, Fraicheur, LegalArticleRow,
    LegalTextRow, NormPassageWrite, NormVectors,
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
    (pool, conn)
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2020, 1, 2).unwrap()
}

fn article(num: &str, texte: &str, checksum: u64) -> LegalArticleRow {
    LegalArticleRow {
        text_uid: "JORFTEXTQUEUE1".to_string(),
        num: num.to_string(),
        num_key: num.to_string(),
        position: None,
        title_path: None,
        status: "VIGUEUR".to_string(),
        date_debut: Some(day()),
        date_fin: None,
        texte: Some(texte.to_string()),
        texte_original: None,
        lang_original: None,
        translation: "officiel".to_string(),
        nota: None,
        content_checksum: checksum,
        source: "jorf".to_string(),
        source_uid: format!("queue-{num}"),
        source_url: None,
        source_asof: None,
        source_upstream_url: None,
    }
}

fn passages(article_id: i64, checksum: i64, n: usize) -> NormPassageWrite {
    NormPassageWrite {
        article_id,
        content_checksum: checksum,
        embeddings: vec![vec![0.1; 512]; n],
    }
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_norm_version_is_embedded_once_per_text() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    repo.upsert_legal_text(&LegalTextRow {
        text_uid: "JORFTEXTQUEUE1".to_string(),
        jurisdiction: "FR".to_string(),
        title: "Décret relatif à la file".to_string(),
        title_key: "decret relatif a la file".to_string(),
        nature: "DECRET".to_string(),
        last_modified: None,
        date_texte: Some(day()),
        date_publi: None,
        eli: None,
        nor: None,
        instrument_key: None,
        status: None,
    })
    .await
    .unwrap();
    conn.batch_execute("UPDATE legal_text SET slug = 'file' WHERE text_uid = 'JORFTEXTQUEUE1'")
        .await
        .unwrap();
    for row in [
        article("1", "Le délai est d'un mois.", 1),
        article("2", "Le délai court de la notification.", 1),
        article("3", "A modifié les dispositions suivantes : article 1.", 1),
        article("4", "", 1),
    ] {
        repo.upsert_legal_article(&row, Fraicheur::Autoritaire)
            .await
            .unwrap();
    }
    let id = |num: &'static str| {
        let conn = &conn;
        async move {
            conn.query_one(
                "SELECT id FROM legal_article WHERE text_uid = 'JORFTEXTQUEUE1' AND num_key = $1",
                &[&num],
            )
            .await
            .unwrap()
            .get::<_, i64>(0)
        }
    };
    let (one, two) = (id("1").await, id("2").await);
    let ours = [one, two, id("3").await, id("4").await];
    let queue = || {
        let repo = &repo;
        async move {
            let queue = repo
                .norm_embed_queue(false, NormVectors::Articles)
                .await
                .unwrap();
            queue
                .into_iter()
                .map(|q| q.article_id)
                .filter(|id| ours.contains(id))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        queue().await,
        [one.max(two), one.min(two)],
        "the searched norms with a text, newest first"
    );

    let written = repo
        .replace_norm_passages(
            &[passages(one, 1, 2), passages(two, 1, 1)],
            NormVectors::Articles,
        )
        .await
        .unwrap();
    assert_eq!(written, 3);
    assert!(queue().await.is_empty());

    repo.upsert_legal_article(
        &article("1", "Le délai est de deux mois.", 2),
        Fraicheur::Autoritaire,
    )
    .await
    .unwrap();
    assert_eq!(queue().await, [one], "a new checksum");

    repo.rewrite_article_texts(&[ArticleTextWrite {
        drift: ArticleTextDrift {
            text_uid: "JORFTEXTQUEUE1".to_string(),
            num_key: "2".to_string(),
            date_debut: day(),
            content_checksum: 1,
            texte: Some("Le délai court de la notification de la décision.".to_string()),
            nota: None,
        },
        cases: Vec::new(),
        cites: Vec::new(),
    }])
    .await
    .unwrap();
    assert_eq!(
        queue().await,
        [one.max(two), one.min(two)],
        "a text rewritten under its checksum"
    );

    let (older, newer) = (one.min(two), one.max(two));
    repo.replace_norm_passages(&[passages(newer, 99, 1)], NormVectors::Articles)
        .await
        .unwrap();
    conn.execute(
        "DELETE FROM legal_article_passage WHERE article_id = $1",
        &[&older],
    )
    .await
    .unwrap();
    assert_eq!(
        queue().await,
        [older, newer],
        "a version without passages before one cut from another checksum"
    );
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_parliamentary_question_is_embedded_in_its_own_table() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    for (uid, nature, slug) in [
        ("QANR5L17QE9999", "QUESTION_ECRITE", "question-ecrite-9999"),
        ("JORFTEXTQUEUE2", "DECRET", "file-2"),
    ] {
        repo.upsert_legal_text(&LegalTextRow {
            text_uid: uid.to_string(),
            jurisdiction: "FR".to_string(),
            title: format!("{nature} {uid}"),
            title_key: uid.to_lowercase(),
            nature: nature.to_string(),
            last_modified: None,
            date_texte: Some(day()),
            date_publi: Some(day()),
            eli: None,
            nor: None,
            instrument_key: None,
            status: Some("VIGUEUR".to_string()),
        })
        .await
        .unwrap();
        repo.write_text_bodies(
            "queue",
            &[(uid.to_string(), format!("Le texte de {uid}."))],
            BodyWrite::Replace,
        )
        .await
        .unwrap();
        conn.execute(
            "UPDATE legal_text SET slug = $2 WHERE text_uid = $1",
            &[&uid, &slug],
        )
        .await
        .unwrap();
    }
    let queued = |vectors| {
        let (repo, conn) = (&repo, &conn);
        async move {
            let ids: Vec<i64> = repo
                .norm_embed_queue(false, vectors)
                .await
                .unwrap()
                .into_iter()
                .map(|q| q.article_id)
                .collect();
            conn.query(
                "SELECT text_uid, id FROM legal_article WHERE id = ANY($1) AND num_key = 'body'",
                &[&ids],
            )
            .await
            .unwrap()
            .iter()
            .map(|r| (r.get::<_, String>(0), r.get::<_, i64>(1)))
            .filter(|(uid, _)| uid == "JORFTEXTQUEUE2" || uid == "QANR5L17QE9999")
            .collect::<Vec<_>>()
        }
    };
    let norms = queued(NormVectors::Articles).await;
    assert_eq!(
        norms
            .iter()
            .map(|(uid, _)| uid.as_str())
            .collect::<Vec<_>>(),
        ["JORFTEXTQUEUE2"]
    );
    let questions = queued(NormVectors::Questions).await;
    assert_eq!(
        questions
            .iter()
            .map(|(uid, _)| uid.as_str())
            .collect::<Vec<_>>(),
        ["QANR5L17QE9999"]
    );

    let question = questions[0].1;
    let checksum: i64 = conn
        .query_one(
            "SELECT content_checksum FROM legal_article WHERE id = $1",
            &[&question],
        )
        .await
        .unwrap()
        .get(0);
    let written = repo
        .replace_norm_passages(&[passages(question, checksum, 2)], NormVectors::Questions)
        .await
        .unwrap();
    assert_eq!(written, 2);
    let held = |table: &'static str| {
        let conn = &conn;
        async move {
            conn.query_one(
                &format!("SELECT count(*) FROM {table} WHERE article_id = $1"),
                &[&question],
            )
            .await
            .unwrap()
            .get::<_, i64>(0)
        }
    };
    assert_eq!(held("legal_question_passage").await, 2);
    assert_eq!(held("legal_article_passage").await, 0);
    assert!(queued(NormVectors::Questions).await.is_empty());
}
