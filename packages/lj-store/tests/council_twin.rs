//! A Djibouti Council ruling its two publishers date a day apart, or leave numberless, is one.
//! Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_core::decision::Decision;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{DecisionRepository, ExtractedFields, Identity, JurisdictionRow};
use serde_json::json;

const COURT: &str = "dj_twin";

const REQUEST: &str = "Vu la requête déposée le 4 février 2013 par le groupement Union pour le \
    Salut National tendant à la désignation des membres de la Commission Electorale Nationale \
    Indépendante ; considérant que le groupement a présenté une seule liste de candidatures et ne \
    peut prétendre à trois membres par circonscription ; la requête est rejetée et la présente \
    décision sera publiée au journal officiel de la République de Djibouti.";

const PROCLAMATION: &str = "Considérant que les résultats de l'élection présidentielle du 8 avril \
    2011 ont été arrêtés par région, le Conseil Constitutionnel proclame solennellement le \
    candidat de l'UMP élu président de la République de Djibouti à l'issue du scrutin \
    présidentiel, délibéré dans ses séances des 10, 12 et 13 avril 2011.";

const CANDIDATES: &str = "Après vérification des conditions d'éligibilité prévues par la loi \
    organique relative aux élections, la liste des candidats à l'élection présidentielle, établie \
    par ordre alphabétique, est arrêtée et sera notifiée aux candidats par les soins du \
    Ministère de l'Intérieur.";

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

fn day(d: u32, m: u32, y: i32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

async fn held(conn: &Connection, uid: &str, date: NaiveDate, dockets: &[&str], text: &str) -> i64 {
    let dockets: Vec<String> = dockets.iter().map(|d| d.to_string()).collect();
    let id: i64 = conn
        .query_one(
            "INSERT INTO decisions (jurisdiction_type, jurisdiction_code, public_id, date_lecture, docket_numbers) \
             VALUES ('COUR_CONSTITUTIONNELLE', $1, $2, $3, $4) RETURNING id",
            &[&COURT, &uid, &date, &dockets],
        )
        .await
        .unwrap()
        .get(0);
    let source = uid.split_once('/').unwrap().0;
    conn.execute(
        "INSERT INTO decision_sources (decision_id, source, source_uid, content_checksum, payload_format, source_fields) \
         VALUES ($1, $2, $3, 'x', 'html', $4)",
        &[&id, &source, &uid, &json!({})],
    )
    .await
    .unwrap();
    conn.execute(
        "SELECT decision_text_put($1, $2, 'fr', $3, NULL)",
        &[&id, &uid, &text],
    )
    .await
    .unwrap();
    id
}

async fn resolve(
    repo: &DecisionRepository<'_>,
    uid: &str,
    date: NaiveDate,
    dockets: &[&str],
    text: &str,
) -> Identity {
    let decision: Decision = serde_json::from_value(json!({
        "source_uid": uid,
        "member_name": uid,
        "jurisdiction_type": "COUR_CONSTITUTIONNELLE",
        "publication_codes": [],
        "listed_counsel": [],
        "themes": [],
        "texte_integral_raw": text,
        "texte_integral_clean": text,
        "sections": [],
        "metadata_header": "",
        "parse_warnings": [],
    }))
    .unwrap();
    let extracted = ExtractedFields {
        date_lecture: Some(date),
        docket_numbers: dockets.iter().map(|d| d.to_string()).collect(),
        jurisdiction: Some(JurisdictionRow {
            code: COURT.to_string(),
            source_code: COURT.to_string(),
            jurisdiction_type: "COUR_CONSTITUTIONNELLE".to_string(),
            city: None,
            label: "Conseil constitutionnel (Djibouti)".to_string(),
            place: None,
        }),
        ..Default::default()
    };
    repo.identity_of(&decision, Some(&extracted), &json!({"lang": "fra"}))
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_council_ruling_its_site_dates_a_day_off_or_leaves_numberless_joins_the_journal_s() {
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
         VALUES ('dj_twin', 'COUR_CONSTITUTIONNELLE', 'Conseil constitutionnel', 'dj_twin')",
    )
    .await
    .unwrap();
    let request = held(
        &conn,
        "journalofficiel-dj/61595",
        day(4, 2, 2013),
        &["03/2013", "03/2013/CC"],
        REQUEST,
    )
    .await;
    let proclamation = held(
        &conn,
        "journalofficiel-dj/61162",
        day(13, 4, 2011),
        &[],
        PROCLAMATION,
    )
    .await;
    held(
        &conn,
        "journalofficiel-dj/211092",
        day(12, 3, 2026),
        &["02/2026/CC"],
        CANDIDATES,
    )
    .await;
    let repo = DecisionRepository::new(&conn);

    assert_eq!(
        resolve(
            &repo,
            "cc-dj/2204",
            day(5, 2, 2013),
            &["03/13", "03/2013/CC"],
            REQUEST
        )
        .await,
        Identity::Attach(request),
        "the same docket a day apart"
    );
    assert_eq!(
        resolve(&repo, "cc-dj/2228", day(13, 4, 2011), &[], PROCLAMATION).await,
        Identity::Attach(proclamation),
        "a numberless proclamation of the same day"
    );
    assert_eq!(
        resolve(&repo, "cc-dj/2229", day(14, 4, 2011), &[], PROCLAMATION).await,
        Identity::Create,
        "a numberless ruling of another day"
    );
    assert_eq!(
        resolve(
            &repo,
            "cc-dj/2300",
            day(10, 3, 2026),
            &["02/2026/CC"],
            PROCLAMATION
        )
        .await,
        Identity::Create,
        "another text under the same docket"
    );
}
