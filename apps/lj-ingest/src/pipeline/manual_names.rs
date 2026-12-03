//! `names`: usage names written by hand, each with who wrote it and the reference it rests on.

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Result};
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use lj_core::case_names::case_name_key;
use lj_store::repository::{DecisionRepository, ElectedCaseName};

use super::content_checksum;
use crate::config::Settings;
use crate::renvois::recomposed_titles;

const SOURCE: &str = "manual";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManualName {
    pub name: String,
    pub by: String,
    pub reference: String,
    pub added: NaiveDate,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Fields {
    names: Vec<ManualName>,
}

/// The first name added is the one shown; every name is a key.
fn elected(decision_id: i64, names: &[ManualName]) -> Option<ElectedCaseName> {
    let mut keys: Vec<String> = names
        .iter()
        .map(|n| case_name_key(&n.name))
        .filter(|k| !k.is_empty())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    let shown = names.first()?;
    Some(ElectedCaseName {
        decision_id,
        name: Some(shown.name.clone()),
        keys,
        source: SOURCE,
    })
}

/// Adds `entry`, or replaces the entry whose name folds to the same key.
fn with_name(mut names: Vec<ManualName>, entry: ManualName) -> Vec<ManualName> {
    let key = case_name_key(&entry.name);
    match names.iter_mut().find(|n| case_name_key(&n.name) == key) {
        Some(n) => *n = entry,
        None => names.push(entry),
    }
    names
}

async fn open() -> Result<(deadpool_postgres::Pool, deadpool_postgres::Object)> {
    let settings = Settings::from_env()?;
    let pool = lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    Ok((pool, conn))
}

async fn names_of(repo: &DecisionRepository<'_>, decision_id: i64) -> Result<Vec<ManualName>> {
    let rows = repo.manual_names().await?;
    let Some((_, _, fields)) = rows.into_iter().find(|(id, _, _)| *id == decision_id) else {
        return Ok(Vec::new());
    };
    Ok(serde_json::from_value::<Fields>(fields)?.names)
}

async fn write(
    repo: &DecisionRepository<'_>,
    decision_id: i64,
    public_id: &str,
    names: Vec<ManualName>,
) -> Result<()> {
    let uid = format!("{SOURCE}/{public_id}");
    if names.is_empty() {
        return Ok(repo.put_manual_names(decision_id, &uid, None).await?);
    }
    let fields = serde_json::to_value(Fields { names })?;
    let checksum = content_checksum(&serde_json::to_vec(&fields)?);
    Ok(repo
        .put_manual_names(decision_id, &uid, Some((&fields, &checksum)))
        .await?)
}

async fn retitle(repo: &DecisionRepository<'_>, ids: &[i64]) -> Result<u64> {
    let titles = recomposed_titles(&repo.case_name_title_inputs(Some(ids)).await?);
    Ok(repo.set_search_titles(&titles).await?)
}

pub async fn add(public_id: &str, name: &str, by: &str, reference: &str) -> Result<()> {
    if case_name_key(name).is_empty() {
        bail!("« {name} » folds to an empty key");
    }
    let (_pool, conn) = open().await?;
    let repo = DecisionRepository::new(&conn);
    let Some(decision_id) = repo.decision_id_by_public_id(public_id).await? else {
        bail!("no live decision {public_id}");
    };
    let entry = ManualName {
        name: name.to_string(),
        by: by.to_string(),
        reference: reference.to_string(),
        added: Utc::now().date_naive(),
    };
    let names = with_name(names_of(&repo, decision_id).await?, entry);
    let elected = elected(decision_id, &names).expect("a name was just added");
    write(&repo, decision_id, public_id, names).await?;
    let changed = repo.put_case_names(&[elected]).await?;
    let retitled = retitle(&repo, &[decision_id]).await?;
    println!("names: {public_id} named « {name} », {changed} decision changed, {retitled} title rewritten");
    Ok(())
}

pub async fn drop(public_id: &str, name: &str) -> Result<()> {
    let key = case_name_key(name);
    let (_pool, conn) = open().await?;
    let repo = DecisionRepository::new(&conn);
    let Some(decision_id) = repo.decision_id_by_public_id(public_id).await? else {
        bail!("no live decision {public_id}");
    };
    let (dropped, kept): (Vec<ManualName>, Vec<ManualName>) = names_of(&repo, decision_id)
        .await?
        .into_iter()
        .partition(|n| case_name_key(&n.name) == key);
    if dropped.is_empty() {
        bail!("{public_id} has no name « {name} » written by hand");
    }
    let remaining = elected(decision_id, &kept);
    write(&repo, decision_id, public_id, kept).await?;
    repo.drop_case_name_keys(SOURCE, &[(decision_id, key)])
        .await?;
    match remaining {
        Some(e) => repo.put_case_names(&[e]).await?,
        None => repo.clear_case_names(SOURCE, &[decision_id]).await?.len() as u64,
    };
    let retitled = retitle(&repo, &[decision_id]).await?;
    println!("names: « {name} » taken off {public_id}, {retitled} title rewritten");
    Ok(())
}

pub async fn repose() -> Result<()> {
    let (_pool, conn) = open().await?;
    let repo = DecisionRepository::new(&conn);
    let (named, changed, touched) = repose_names(&repo).await?;
    let retitled = retitle(&repo, &touched).await?;
    println!(
        "names: {named} decisions named by hand, {changed} changed, {retitled} titles rewritten"
    );
    Ok(())
}

/// Run by the weekly renvois pass: a source that stops naming a decision clears its keys.
pub(crate) async fn repose_names(repo: &DecisionRepository<'_>) -> Result<(usize, u64, Vec<i64>)> {
    let mut by_decision: BTreeMap<i64, ElectedCaseName> = BTreeMap::new();
    for (decision_id, uid, fields) in repo.manual_names().await? {
        let names = serde_json::from_value::<Fields>(fields)
            .map_err(|e| anyhow!("{uid}: {e}"))?
            .names;
        if let Some(e) = elected(decision_id, &names) {
            by_decision.insert(decision_id, e);
        }
    }
    let elected: Vec<ElectedCaseName> = by_decision.into_values().collect();
    let changed = repo.put_case_names(&elected).await?;
    let kept: Vec<i64> = elected.iter().map(|e| e.decision_id).collect();
    let cleared = repo.clear_case_names_except(&[SOURCE], &kept).await?;
    let touched = kept.iter().chain(&cleared).copied().collect();
    Ok((elected.len(), changed, touched))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, by: &str) -> ManualName {
        ManualName {
            name: name.to_string(),
            by: by.to_string(),
            reference: "Tribunal des conflits, fiche".to_string(),
            added: NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(),
        }
    }

    #[test]
    fn the_first_name_is_shown_and_every_name_is_a_key() {
        let names = with_name(
            vec![entry("Mona Parfums Holding", "a")],
            entry("Mona Parfums", "a"),
        );
        let e = elected(7, &names).unwrap();
        assert_eq!(e.name.as_deref(), Some("Mona Parfums Holding"));
        assert_eq!(e.keys, ["mona parfums", "mona parfums holding"]);
        assert_eq!(e.source, "manual");
    }

    #[test]
    fn a_name_written_again_replaces_its_entry() {
        let names = with_name(
            vec![entry("Fargeot-Lenoir", "a")],
            entry("Fargeot Lenoir", "b"),
        );
        assert_eq!(names, [entry("Fargeot Lenoir", "b")]);
        assert!(elected(7, &[]).is_none());
    }
}
