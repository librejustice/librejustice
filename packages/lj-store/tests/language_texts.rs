//! A text's versions and titles in another language, replaced per text and language.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_norm::text_aliases::TextAlias;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{
    ArticleLanguageWrite, DecisionRepository, Fraicheur, LegalArticleRow, LegalTextRow,
};
use tokio::sync::OnceCell;

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

static MIGRATED: OnceCell<()> = OnceCell::const_new();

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

fn text(uid: &str) -> LegalTextRow {
    LegalTextRow {
        text_uid: uid.to_string(),
        jurisdiction: "CH".to_string(),
        title: format!("Loi {uid}"),
        title_key: format!("loi {uid}"),
        nature: "LOI".to_string(),
        last_modified: None,
        date_texte: Some(day()),
        date_publi: None,
        eli: None,
        nor: None,
        instrument_key: None,
        status: None,
    }
}

fn article(uid: &str, num: &str) -> LegalArticleRow {
    LegalArticleRow {
        text_uid: uid.to_string(),
        num: num.to_string(),
        num_key: num.to_string(),
        position: None,
        title_path: None,
        status: "VIGUEUR".to_string(),
        date_debut: Some(day()),
        date_fin: None,
        texte: Some(format!("Article {num} en français.")),
        texte_original: None,
        lang_original: None,
        translation: "officiel".to_string(),
        nota: None,
        content_checksum: 1,
        source: "fedlex".to_string(),
        source_uid: format!("{uid}-{num}"),
        source_url: None,
        source_asof: None,
        source_upstream_url: None,
    }
}

fn german(article_id: i64, texte: &str) -> ArticleLanguageWrite {
    ArticleLanguageWrite {
        article_id,
        text_status: "official".to_string(),
        texte: texte.to_string(),
        title_path: Some("1. Titel".to_string()),
        content_checksum: 7,
    }
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_text_in_another_language_is_replaced_per_text_and_language() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    for uid in ["CHLANG1", "CHLANG2"] {
        repo.upsert_legal_text(&text(uid)).await.unwrap();
    }
    for (uid, num) in [("CHLANG1", "1"), ("CHLANG1", "2"), ("CHLANG2", "1")] {
        repo.upsert_legal_article(&article(uid, num), Fraicheur::Autoritaire)
            .await
            .unwrap();
    }
    let id = |uid: &'static str, num: &'static str| {
        let conn = &conn;
        async move {
            conn.query_one(
                "SELECT id FROM legal_article WHERE text_uid = $1 AND num_key = $2",
                &[&uid, &num],
            )
            .await
            .unwrap()
            .get::<_, i64>(0)
        }
    };
    let (one, two, other) = (
        id("CHLANG1", "1").await,
        id("CHLANG1", "2").await,
        id("CHLANG2", "1").await,
    );

    let both = [german(one, "Artikel 1."), german(two, "Artikel 2.")];
    assert_eq!(
        repo.replace_language_texts("CHLANG1", "de", &both)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        repo.replace_language_texts("CHLANG1", "de", &both)
            .await
            .unwrap(),
        0,
        "an unchanged text is not rewritten"
    );
    let read = repo.language_texts(&[one, two, other], "de").await.unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(read[&one].texte, "Artikel 1.");
    assert!(repo.language_texts(&[one], "it").await.unwrap().is_empty());

    repo.replace_language_texts("CHLANG1", "de", &[german(two, "Artikel 2, neu.")])
        .await
        .unwrap();
    let read = repo.language_texts(&[one, two], "de").await.unwrap();
    assert!(
        !read.contains_key(&one),
        "a version left out loses its text"
    );
    assert_eq!(read[&two].texte, "Artikel 2, neu.");

    assert!(
        repo.replace_language_texts("CHLANG1", "de", &[german(other, "Fremd.")])
            .await
            .is_err(),
        "a version of another text"
    );
    assert!(
        repo.replace_language_texts("CHLANG1", "fr", &[german(one, "Doublon.")])
            .await
            .is_err(),
        "the language of texte"
    );
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_version_is_found_through_the_text_held_beside_it_in_that_language() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    repo.upsert_legal_text(&text("CHSEARCH")).await.unwrap();
    conn.execute(
        "UPDATE legal_text SET slug = 'loi-chsearch' WHERE text_uid = 'CHSEARCH'",
        &[],
    )
    .await
    .unwrap();
    repo.upsert_legal_article(&article("CHSEARCH", "1"), Fraicheur::Autoritaire)
        .await
        .unwrap();
    let id: i64 = conn
        .query_one(
            "SELECT id FROM legal_article WHERE text_uid = 'CHSEARCH'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    repo.replace_language_texts("CHSEARCH", "de", &[german(id, "Die Ehe wird geschieden.")])
        .await
        .unwrap();
    repo.refresh_article_denorm(Some(&["CHSEARCH".to_string()]))
        .await
        .unwrap();

    let search = |query: &'static str, home: &'static [&'static str]| {
        let repo = &repo;
        async move {
            repo.search_articles(
                query,
                &[],
                home,
                &lj_store::repository::PlaceFilter::default(),
                None,
                &[],
                None,
                None,
                None,
                &[],
                &[],
                None,
                None,
                10,
                0,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|h| (h.num_key, h.language, h.texte))
            .collect::<Vec<_>>()
        }
    };
    let text = |s: &str| Some(s.to_string());
    assert_eq!(
        search("Ehe", &["CH"]).await,
        [(
            "1".to_string(),
            text("de"),
            text("Die Ehe wird geschieden.")
        )]
    );
    assert_eq!(
        search("français", &["CH"]).await,
        [("1".to_string(), text("fr"), text("Article 1 en français."))]
    );
    assert!(
        search("Ehe", &["FR"]).await.is_empty(),
        "outside the corpora searched"
    );
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_text_is_found_by_its_title_in_another_language() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    repo.upsert_legal_text(&text("CHTITLE")).await.unwrap();
    conn.execute(
        "UPDATE legal_text SET slug = 'loi-chtitle' WHERE text_uid = 'CHTITLE'",
        &[],
    )
    .await
    .unwrap();
    let numbered = LegalArticleRow {
        texte: Some("Erster Artikel.".to_string()),
        ..article("CHTITLE", "1")
    };
    repo.upsert_legal_article(&numbered, Fraicheur::Autoritaire)
        .await
        .unwrap();
    repo.refresh_article_denorm(Some(&["CHTITLE".to_string()]))
        .await
        .unwrap();
    repo.replace_text_aliases("CHTITLE", &[TextAlias::number("210")])
        .await
        .unwrap();
    repo.put_language_titles("de", &[("CHTITLE", "Schweizerisches Zivilgesetzbuch")])
        .await
        .unwrap();
    assert_eq!(
        repo.put_language_titles("de", &[("CHTITLE", "Zivilgesetzbuch")])
            .await
            .unwrap(),
        1
    );
    let aliases: Vec<(String, String, String)> = conn
        .query(
            "SELECT kind, lang, value FROM legal_text_alias WHERE text_uid = 'CHTITLE' ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    let alias = |k: &str, l: &str, v: &str| (k.to_string(), l.to_string(), v.to_string());
    assert_eq!(
        aliases,
        [
            alias("number", "", "210"),
            alias("title", "de", "Zivilgesetzbuch")
        ],
        "the title in that language replaced, the other names kept"
    );

    let intro = LegalTextRow {
        title: "Einführungsgesetz zum Zivilgesetzbuch".to_string(),
        ..text("CHINTRO")
    };
    repo.upsert_legal_text(&intro).await.unwrap();
    conn.execute(
        "UPDATE legal_text SET slug = 'loi-chintro' WHERE text_uid = 'CHINTRO'",
        &[],
    )
    .await
    .unwrap();
    let intro_article = LegalArticleRow {
        texte: Some("Das Zivilgesetzbuch gilt.".to_string()),
        ..article("CHINTRO", "1")
    };
    repo.upsert_legal_article(&intro_article, Fraicheur::Autoritaire)
        .await
        .unwrap();
    repo.refresh_article_denorm(Some(&["CHINTRO".to_string()]))
        .await
        .unwrap();
    repo.put_language_titles("de", &[("CHINTRO", "Zivilgesetzbuch Einführung")])
        .await
        .unwrap();

    let search = |query: &'static str| {
        let repo = &repo;
        async move {
            repo.search_articles(
                query,
                &[],
                &["CH"],
                &lj_store::repository::PlaceFilter::default(),
                None,
                &[],
                None,
                None,
                None,
                &[],
                &[],
                None,
                None,
                10,
                0,
            )
            .await
            .unwrap()
            .into_iter()
            .map(|h| (h.text_uid, h.num_key))
            .collect::<Vec<_>>()
        }
    };
    let hits = search("Zivilgesetzbuch").await;
    let container = |uid: &str| (uid.to_string(), String::new());
    assert_eq!(
        hits[0],
        container("CHTITLE"),
        "the text one of whose titles is the query, ahead of one its title and an article match: {hits:?}"
    );
    assert!(hits.contains(&container("CHINTRO")), "{hits:?}");
    assert!(
        search("Schweizerisches").await.is_empty(),
        "a title replaced"
    );
}
