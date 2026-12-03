//! A decision's actors as one document, linked and read back through the row
//! view. Against an empty Postgres with ParadeDB and VectorChord,
//! `LIBREJUSTICE_TEST_DB_URL`.

use lj_pg::db::{build_pool, Connection};
use lj_store::migrator::{apply_migrations, MigrationIntent};
use lj_store::repository::{DecisionPartyRow, DecisionRepository};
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

fn row(quality: &str, side: Option<&str>, value: &str, key: &str) -> DecisionPartyRow {
    DecisionPartyRow {
        quality: quality.to_string(),
        side: side.map(str::to_string),
        value: value.to_string(),
        resolve_key: key.to_string(),
        nature: None,
        barreau: None,
        role: None,
        firm_ord: None,
        party_ord: None,
        sub_ord: None,
        mentions: Vec::new(),
    }
}

fn actors() -> Vec<DecisionPartyRow> {
    let mut alpha = row("party", Some("applicant"), "SAS Alpha", "alpha");
    alpha.nature = Some("morale_privee".into());
    alpha.mentions = vec![10, 19];
    let mut a = row("party", Some("defendant"), "A", "a");
    a.nature = Some("physique".into());
    let mut dupont = row("counsel_name", None, "Jean Dupont", "jean dupont");
    dupont.barreau = Some("lyon".into());
    dupont.party_ord = Some(0);
    dupont.mentions = vec![30, 41, 50, 56];
    vec![alpha, a, dupont]
}

type ActorView = (
    i32,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<i32>,
    Option<serde_json::Value>,
);

async fn view(conn: &Connection, id: i64) -> Vec<ActorView> {
    conn.query(
        "SELECT ord, quality, side, value, resolve_key, nature, entity_uid, party_ord, \
                mentions \
         FROM decision_actor WHERE decision_id = $1 ORDER BY ord",
        &[&id],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| {
        (
            r.get(0),
            r.get(1),
            r.get(2),
            r.get(3),
            r.get(4),
            r.get(5),
            r.get(6),
            r.get(7),
            r.get(8),
        )
    })
    .collect()
}

async fn terms(conn: &Connection, id: i64) -> Vec<String> {
    let mut t: Vec<String> = conn
        .query_one(
            "SELECT public.lj_actor_terms(actors) FROM decision_actors WHERE decision_id = $1",
            &[&id],
        )
        .await
        .unwrap()
        .get(0);
    t.sort();
    t
}

async fn links(conn: &Connection, id: i64) -> Vec<Option<String>> {
    view(conn, id).await.into_iter().map(|r| r.6).collect()
}

async fn decision(conn: &Connection, public_id: &str) -> i64 {
    conn.query_one(
        "INSERT INTO decisions (jurisdiction_type, public_id) VALUES ('TA', $1) RETURNING id",
        &[&public_id],
    )
    .await
    .unwrap()
    .get(0)
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn the_document_keeps_its_links_until_an_actor_changes() {
    let (_pool, conn) = base().await;
    let id = decision(&conn, "test-actors").await;
    let repo = DecisionRepository::new(&conn);
    assert_eq!(
        repo.replace_decision_actors_bulk(&[(id, Some(actors()))])
            .await
            .unwrap(),
        [id]
    );
    let rows = view(&conn, id).await;
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        (
            0,
            "party".into(),
            Some("applicant".into()),
            "SAS Alpha".into(),
            "alpha".into(),
            Some("morale_privee".into()),
            None,
            None,
            Some(serde_json::json!([10, 19])),
        )
    );
    assert_eq!(rows[1].5.as_deref(), Some("physique"));
    assert_eq!(rows[1].8, None);
    assert_eq!(rows[2].2, None);
    assert_eq!(rows[2].7, Some(0));
    assert_eq!(rows[2].8, Some(serde_json::json!([30, 41, 50, 56])));
    assert_eq!(terms(&conn, id).await, ["k|a", "k|alpha", "k|jean dupont"]);

    let set = |ords: &str, keys: &str, uids: &str| {
        format!(
            "UPDATE decision_actors SET actors = public.lj_actor_set_entities(actors, \
             '{ords}'::int[], '{keys}'::text[], '{uids}'::text[]) WHERE decision_id = $1"
        )
    };
    conn.execute(&set("{0}", "{beta}", "{siren:9}"), &[&id])
        .await
        .unwrap();
    assert_eq!(links(&conn, id).await, [None, None, None]);
    conn.execute(&set("{0}", "{alpha}", "{siren:1}"), &[&id])
        .await
        .unwrap();
    assert_eq!(links(&conn, id).await[0].as_deref(), Some("siren:1"));
    assert_eq!(
        terms(&conn, id).await,
        ["e|siren:1", "k|a", "k|jean dupont"]
    );

    assert!(repo
        .replace_decision_actors_bulk(&[(id, Some(actors()))])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(links(&conn, id).await[0].as_deref(), Some("siren:1"));

    let mut moved = actors();
    moved[0].mentions = vec![12, 21];
    assert!(repo
        .replace_decision_actors_bulk(&[(id, Some(moved.clone()))])
        .await
        .unwrap()
        .is_empty());
    let rows = view(&conn, id).await;
    assert_eq!(rows[0].8, Some(serde_json::json!([12, 21])));
    assert_eq!(rows[0].6.as_deref(), Some("siren:1"));

    moved[1].value = "B".into();
    moved[1].resolve_key = "b".into();
    assert_eq!(
        repo.replace_decision_actors_bulk(&[(id, Some(moved))])
            .await
            .unwrap(),
        [id]
    );
    assert_eq!(links(&conn, id).await, [Some("siren:1".into()), None, None]);

    conn.execute(&set("{0,0}", "{alpha,alpha}", "{NULL,NULL}"), &[&id])
        .await
        .unwrap();
    assert_eq!(links(&conn, id).await, [None, None, None]);

    assert_eq!(
        repo.replace_decision_actors_bulk(&[(id, None)])
            .await
            .unwrap(),
        [id]
    );
    assert!(view(&conn, id).await.is_empty());
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn a_written_key_links_the_actors_of_its_own_batch_only() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    let first = decision(&conn, "test-actors-first").await;
    repo.replace_decision_actors_bulk(&[(first, Some(actors()))])
        .await
        .unwrap();
    assert_eq!(links(&conn, first).await, [None, None, None]);
    conn.execute(
        "INSERT INTO entity (uid, nature, denomination, active, category, denominations, \
                             created) \
         VALUES ('siren:1', 'morale_privee', 'Alpha', true, 'societes', '[{\"d\": \"Alpha\"}]', \
                 '2000-01-01')",
        &[],
    )
    .await
    .unwrap();
    let second = decision(&conn, "test-actors-second").await;
    repo.replace_decision_actors_bulk(&[(second, Some(actors()))])
        .await
        .unwrap();
    assert_eq!(links(&conn, first).await, [None, None, None]);
    assert_eq!(
        links(&conn, second).await,
        [Some("siren:1".into()), None, None]
    );

    let (docs, touched) = repo
        .actor_remap_entities(&[("siren:1".into(), "siren:2".into())], true)
        .await
        .unwrap();
    assert_eq!((docs, touched), (1, vec![second]));
    assert_eq!(links(&conn, second).await[0].as_deref(), Some("siren:2"));
    assert_eq!(
        repo.actor_unlink_uids(&["siren:2".into()]).await.unwrap(),
        1
    );
    assert_eq!(links(&conn, second).await, [None, None, None]);
    assert_eq!(
        terms(&conn, second).await,
        ["k|a", "k|alpha", "k|jean dupont"]
    );
}

/// A registry entity, its nature and directory category read from its form.
async fn entity(
    conn: &Connection,
    uid: &str,
    name: &str,
    active: bool,
    forme: &str,
    created: Option<&str>,
) {
    conn.execute(
        "INSERT INTO entity (uid, nature, denomination, active, category, denominations, \
                             forme, created) \
         VALUES ($1, CASE WHEN $4 = '1000' THEN 'physique' \
                          WHEN $4 ~ '^[4789]' THEN 'morale_publique' ELSE 'morale_privee' END, \
                 $2, $3, CASE WHEN $4 = '5485' THEN 'cabinets' \
                              WHEN $4 ~ '^[4789]' THEN 'personnes_publiques' \
                              ELSE 'entreprises' END, \
                 jsonb_build_array(jsonb_build_object('d', $2::text)), $4, $5::text::date)",
        &[&uid, &name, &active, &forme, &created],
    )
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "needs LIBREJUSTICE_TEST_DB_URL, an empty Postgres with ParadeDB and VectorChord"]
async fn guards_judge_every_legal_person_link() {
    let (_pool, conn) = base().await;
    let repo = DecisionRepository::new(&conn);
    let old = Some("2000-01-01");
    for (uid, name, active, forme, created) in [
        ("siren:9010", "Banque Tie", true, "5599", old),
        ("siren:9011", "Banque Tie", false, "5499", old),
        ("siren:9080", "Lone Tie", false, "5499", old),
        ("siren:9085", "Undated Lone", false, "5499", None),
        ("siren:9110", "Form Tie", true, "5499", old),
        ("siren:9140", "Docket Tie", true, "5710", Some("2023-01-15")),
        ("siren:9150", "Frans Tie", true, "5499", old),
        ("siren:9160", "Potin Tie", true, "5499", old),
        ("siren:9190", "Good Tie", true, "5599", old),
        ("siren:217500016", "Ville de Paris", true, "7229", old),
        ("siren:9201", "Ville de Paris", true, "5499", old),
        ("siren:9220", "Chocolat Tie", true, "5499", old),
        ("siren:9230", "Solo Tie", true, "1000", old),
        ("siren:9240", "Converted Tie", true, "5710", old),
        ("siren:9250", "Maxor Tie", true, "6411", old),
        ("siren:900000003", "Maxor Tie SA", true, "5599", old),
        ("siren:9260", "Karvel Tie", true, "5485", old),
        ("siren:900000004", "Leger Tie", true, "5710", old),
        ("siren:9270", "Commune Tie", true, "7210", old),
        ("siren:9280", "Mutuelle Tie", true, "6411", old),
        ("siren:9300", "Gene Tie", true, "5499", old),
        ("siren:9301", "Societe Gene Tie", true, "5599", old),
        ("siren:9310", "Mutuelle", false, "8210", old),
        ("siren:9320", "New Name Tie", true, "5710", old),
        ("siren:9330", "Group Tie", true, "2900", old),
        ("siren:9340", "Club Tie", true, "association", old),
        ("siren:9350", "Scp Tie", true, "6585", old),
    ] {
        entity(&conn, uid, name, active, forme, created).await;
    }
    conn.batch_execute(
        "UPDATE entity SET denominations = '[{\"d\": \"New Name Tie\"}, \
             {\"d\": \"Dropped Tie\", \"du\": \"2000-01-01\", \"au\": \"2010-12-31\"}]' \
         WHERE uid = 'siren:9320'",
    )
    .await
    .unwrap();

    let mut text = String::new();
    let mut spans = Vec::new();
    for (before, name, after) in [
        (
            "la société ",
            "Frans Tie",
            ", société civile immobilière, dont le siège est ; ",
        ),
        ("la SELARL ", "Potin Tie", " ; "),
        ("la société ", "Good Tie", ", société anonyme ; "),
        (
            "la société ",
            "Maxor Tie",
            ", société anonyme immatriculée au RCS de Niort sous le numéro 900 000 003 ; ",
        ),
        (
            "représentée par la ",
            "Karvel Tie",
            ", avocat au barreau de Paris, intimée la société Leger Tie, \
             immatriculée au RCS de Paris sous le numéro 900 000 004 ; ",
        ),
    ] {
        text.push_str(before);
        let start = text.chars().count() as i32;
        text.push_str(name);
        spans.push((name, vec![start, text.chars().count() as i32]));
        text.push_str(after);
    }
    let cases = [
        ("party", "Banque Tie", "banque tie", None),
        ("party", "Lone Tie", "lone tie", Some("siren:9080")),
        ("party", "Undated Lone", "undated lone", None),
        ("party", "SASU Form Tie", "form tie", None),
        ("party", "S.C.I. Form Tie", "form tie", None),
        ("party", "Docket Tie", "docket tie", None),
        ("party", "Frans Tie", "frans tie", None),
        ("party", "Potin Tie", "potin tie", None),
        ("party", "Good Tie", "good tie", Some("siren:9190")),
        (
            "party",
            "Ville de Paris",
            "ville de paris",
            Some("siren:217500016"),
        ),
        ("law_firm", "SELAS Chocolat Tie", "chocolat tie", None),
        ("party", "SELARL Solo Tie", "solo tie", None),
        (
            "party",
            "SARL Converted Tie",
            "converted tie",
            Some("siren:9240"),
        ),
        ("party", "Maxor Tie", "maxor tie", Some("siren:900000003")),
        ("law_firm", "Karvel Tie", "karvel tie", Some("siren:9260")),
        ("party", "SOCIETE GENE TIE", "gene tie", None),
        ("party", "Mutuelle", "mutuelle", None),
        ("party", "Dropped Tie", "dropped tie", None),
        ("party", "Group Tie", "group tie", None),
        ("party", "SOCIETE Club Tie", "club tie", None),
        ("party", "SELARL Scp Tie", "scp tie", None),
    ];
    let mut parties =
        cases.map(|(quality, value, key, _)| row(quality, Some("defendant"), value, key));
    for p in &mut parties {
        if let Some((_, span)) = spans.iter().find(|(name, _)| *name == p.value) {
            p.mentions = span.clone();
        }
    }
    let id = decision(&conn, "test-actors-tie").await;
    conn.execute(
        "UPDATE decisions SET date_lecture = '2023-06-01', docket_numbers = '{22/00001}' \
         WHERE id = $1",
        &[&id],
    )
    .await
    .unwrap();
    conn.execute(
        "INSERT INTO decision_text (decision_id, lang, text_status, full_text, jurisdiction_type) \
         VALUES ($1, 'fr', 'authentic', $2, 'TA')",
        &[&id, &text],
    )
    .await
    .unwrap();
    repo.replace_decision_actors_bulk(&[(id, Some(parties.to_vec()))])
        .await
        .unwrap();
    let expected: Vec<Option<String>> = cases
        .iter()
        .map(|(_, _, _, uid)| uid.map(String::from))
        .collect();
    assert_eq!(links(&conn, id).await, expected);

    let ord = |value: &str| cases.iter().position(|c| c.1 == value).unwrap() as i32;
    conn.execute(
        "UPDATE decision_actors SET actors = public.lj_actor_set_entities(actors, $2, $3, $4) \
         WHERE decision_id = $1",
        &[
            &id,
            &vec![
                ord("SELARL Solo Tie"),
                ord("SELAS Chocolat Tie"),
                ord("Maxor Tie"),
            ],
            &vec!["solo tie", "chocolat tie", "maxor tie"],
            &vec!["siren:9230", "siren:9220", "siren:9250"],
        ],
    )
    .await
    .unwrap();
    assert_eq!(repo.rejudge_party_links(0, i64::MAX).await.unwrap(), 3);
    assert_eq!(links(&conn, id).await, expected);

    let overseas = [
        ("party", "Commune Tie", "commune tie", Some("siren:9270")),
        ("party", "Mutuelle Tie", "mutuelle tie", None),
    ];
    let far = decision(&conn, "test-actors-overseas").await;
    conn.batch_execute(
        "INSERT INTO jurisdiction (code, jurisdiction_type, label, source_code) \
         VALUES ('ta_polynesie_francaise', 'TA', 'Tribunal administratif', 'ta_polynesie')",
    )
    .await
    .unwrap();
    conn.execute(
        "UPDATE decisions SET jurisdiction_code = 'ta_polynesie_francaise', \
                              date_lecture = '2023-06-01' WHERE id = $1",
        &[&far],
    )
    .await
    .unwrap();
    let parties =
        overseas.map(|(quality, value, key, _)| row(quality, Some("defendant"), value, key));
    repo.replace_decision_actors_bulk(&[(far, Some(parties.to_vec()))])
        .await
        .unwrap();
    let expected: Vec<Option<String>> = overseas
        .iter()
        .map(|(_, _, _, uid)| uid.map(String::from))
        .collect();
    assert_eq!(links(&conn, far).await, expected);
    conn.execute(
        "UPDATE decision_actors SET actors = public.lj_actor_set_entities( \
             actors, '{1}', '{mutuelle tie}', '{siren:9280}') WHERE decision_id = $1",
        &[&far],
    )
    .await
    .unwrap();
    assert_eq!(repo.rejudge_party_links(0, i64::MAX).await.unwrap(), 1);
    assert_eq!(links(&conn, far).await, expected);
}
