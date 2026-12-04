//! A company agreement's body piece ends at its term; needs `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_pg::db::build_pool;
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{BodyWrite, CompanyAgreementRow, DecisionRepository, LegalTextRow};

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn agreement(uid: &str, ends: Option<&str>) -> (LegalTextRow, CompanyAgreementRow) {
    let text = LegalTextRow {
        text_uid: uid.to_string(),
        jurisdiction: "FR".to_string(),
        title: format!("Accord {uid}"),
        title_key: uid.to_lowercase(),
        nature: "ACCORD_ENTREPRISE".to_string(),
        last_modified: Some(day("2026-11-23")),
        date_texte: Some(day("2024-12-19")),
        date_publi: Some(day("2026-11-30")),
        eli: None,
        nor: None,
        instrument_key: None,
        status: None,
    };
    let row = CompanyAgreementRow {
        text_uid: uid.to_string(),
        deposit_number: "T05425061521".to_string(),
        siret: "77561551100018".to_string(),
        company: "CARSAT".to_string(),
        ape: Some("8430A".to_string()),
        sector: None,
        idcc: Some("218".to_string()),
        whole: true,
        themes: vec!["Astreintes".to_string()],
        unions: vec!["CGT".to_string()],
        deposited: day("2025-03-17"),
        signed: day("2024-12-19"),
        effective: Some(day("2025-03-13")),
        ends: ends.map(day),
        updated: day("2026-11-23"),
    };
    (text, row)
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL"]
async fn an_agreement_s_body_ends_at_its_term() {
    let url = std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL");
    let pool = build_pool(&url, 1).unwrap();
    let conn = pool.get().await.unwrap();
    apply_migrations(&conn, MigrationIntent::Apply)
        .await
        .unwrap();
    let repo = DecisionRepository::new(&conn);
    let cases = [
        ("ACCOTEST1", Some("2026-01-31")),
        ("ACCOTEST2", Some("2029-03-12")),
        ("ACCOTEST3", None),
    ];
    let mut rows = Vec::new();
    for (uid, ends) in cases {
        let (text, row) = agreement(uid, ends);
        repo.upsert_legal_text(&text).await.unwrap();
        repo.write_text_bodies_until(
            "acco",
            &[(uid.to_string(), format!("Texte {uid}"))],
            &[row.ends],
            BodyWrite::Replace,
        )
        .await
        .unwrap();
        rows.push(row);
    }
    repo.upsert_company_agreements(&rows).await.unwrap();
    let uids: Vec<String> = cases.iter().map(|(u, _)| u.to_string()).collect();
    let held = repo.company_agreement_updates(&uids).await.unwrap();
    assert_eq!(held.get("ACCOTEST2"), Some(&day("2026-11-23")));

    let ends = |uid: &'static str| {
        let conn = &conn;
        async move {
            conn.query_one(
                "SELECT date_fin FROM legal_article WHERE text_uid = $1 AND num_key = 'body'",
                &[&uid],
            )
            .await
            .map(|r| r.get::<_, Option<NaiveDate>>(0))
            .unwrap()
        }
    };
    assert_eq!(ends("ACCOTEST1").await, Some(day("2026-01-31")));
    assert_eq!(ends("ACCOTEST2").await, Some(day("2029-03-12")));
    assert_eq!(ends("ACCOTEST3").await, None);
}
