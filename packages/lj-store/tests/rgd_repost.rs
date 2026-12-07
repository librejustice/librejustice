//! A decision the Revue générale du droit posts twice is one, and another text under the same
//! docket is not. Against an empty Postgres with ParadeDB and VectorChord, `LIBREJUSTICE_TEST_DB_URL`.

use chrono::NaiveDate;
use lj_core::decision::Decision;
use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{DecisionRepository, ExtractedFields, Identity, JurisdictionRow};
use serde_json::json;

const COURT: &str = "ce_repost";

const RULING: &str = "Vu la requête, enregistrée le 17 juin 2009 au secrétariat du contentieux du \
    Conseil d'Etat, présentée pour l'association SOS Racisme, qui demande au Conseil d'Etat \
    d'annuler pour excès de pouvoir la délibération du conseil d'administration de l'université ; \
    considérant que les dispositions invoquées ne font pas obstacle à ce que l'administration \
    prenne en compte la situation des candidats ; que, par suite, la requête doit être rejetée ; \
    décide : article 1er, la requête de l'association SOS Racisme est rejetée.";

const OTHER: &str = "Vu la décision du 13 janvier 1993 par laquelle le Conseil d'Etat statuant au \
    contentieux a déclaré l'Etat responsable des conséquences dommageables de l'accident et ordonné \
    une expertise ; vu le rapport de l'expert déposé le 2 juin 1993 ; considérant qu'il sera fait \
    une juste appréciation du préjudice en condamnant l'Etat à verser une indemnité de cent mille \
    francs ; décide : article 1er, l'Etat versera la somme fixée ci-dessus.";

fn url() -> String {
    std::env::var("LIBREJUSTICE_TEST_DB_URL").expect("LIBREJUSTICE_TEST_DB_URL")
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2013, 1, 18).unwrap()
}

async fn held(conn: &Connection, uids: &[&str], dockets: &[&str], text: &str) -> i64 {
    let dockets: Vec<String> = dockets.iter().map(|d| d.to_string()).collect();
    let id: i64 = conn
        .query_one(
            "INSERT INTO decisions (jurisdiction_type, jurisdiction_code, public_id, date_lecture, docket_numbers) \
             VALUES ('CE', $1, $2, $3, $4) RETURNING id",
            &[&COURT, &uids[0], &day(), &dockets],
        )
        .await
        .unwrap()
        .get(0);
    for uid in uids {
        let source = uid.split_once('/').unwrap().0;
        conn.execute(
            "INSERT INTO decision_sources (decision_id, source, source_uid, content_checksum, payload_format, source_fields) \
             VALUES ($1, $2, $3, 'x', 'html', $4)",
            &[&id, &source, uid, &json!({})],
        )
        .await
        .unwrap();
    }
    conn.execute(
        "SELECT decision_text_put($1, $2, 'fr', $3, NULL)",
        &[&id, &uids[0], &text],
    )
    .await
    .unwrap();
    id
}

async fn resolve(
    repo: &DecisionRepository<'_>,
    uid: &str,
    dockets: &[&str],
    text: &str,
) -> Identity {
    let decision: Decision = serde_json::from_value(json!({
        "source_uid": uid,
        "member_name": uid,
        "jurisdiction_type": "CE",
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
        date_lecture: Some(day()),
        docket_numbers: dockets.iter().map(|d| d.to_string()).collect(),
        jurisdiction: Some(JurisdictionRow {
            code: COURT.to_string(),
            source_code: COURT.to_string(),
            jurisdiction_type: "CE".to_string(),
            city: None,
            label: "Conseil d'État".to_string(),
            place: None,
        }),
        ..Default::default()
    };
    repo.identity_of(&decision, Some(&extracted), &json!({}))
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_second_rgd_post_joins_the_decision_its_first_post_sits_on_when_its_text_is_held_there() {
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
         VALUES ('ce_repost', 'CE', 'Conseil d''État', 'ce_repost')",
    )
    .await
    .unwrap();
    let ruling = held(
        &conn,
        &["dila-jade/CETATEXT000027000001", "rgd/4960"],
        &["328230"],
        RULING,
    )
    .await;
    let repo = DecisionRepository::new(&conn);

    assert_eq!(
        resolve(&repo, "rgd/5167", &["328230"], RULING).await,
        Identity::Attach(ruling),
        "the same decision posted again"
    );
    assert_eq!(
        resolve(&repo, "rgd/25417", &["328230"], OTHER).await,
        Identity::Create,
        "another decision's text under the same docket"
    );
}
