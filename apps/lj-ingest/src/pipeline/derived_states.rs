//! A journal-only country's article states derived from its amending acts,
//! written apart from `legal_article`. Dry run by default, `--apply` to write.

use std::collections::BTreeMap;

use anyhow::{anyhow, Result};
use chrono::{Datelike, NaiveDate};
use lj_derive::country::{self, State, DERIVER_VERSION};
use lj_derive::in_force::Start;
use lj_store::repository::{CountryArticle, DecisionRepository, DerivedStateWrite};
use tracing::info;

use crate::config::Settings;

fn jiff_date(d: NaiveDate) -> jiff::civil::Date {
    jiff::civil::date(d.year() as i16, d.month() as i8, d.day() as i8)
}

fn chrono_date(d: jiff::civil::Date) -> NaiveDate {
    NaiveDate::from_ymd_opt(d.year() as i32, d.month() as u32, d.day() as u32).unwrap()
}

fn view(arts: &[CountryArticle]) -> Vec<country::Article<'_>> {
    arts.iter()
        .map(|x| country::Article {
            text_uid: &x.text_uid,
            num_key: &x.num_key,
            text: &x.texte,
        })
        .collect()
}

pub async fn derive_article_states(jurisdiction: &str, apply: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let rows = repo.country_texts(jurisdiction).await?;
    let texts: Vec<country::Text> = rows
        .iter()
        .map(|t| country::Text {
            uid: &t.text_uid,
            title: &t.title,
            published: t.published.map(jiff_date),
            signed: t.signed.map(jiff_date),
        })
        .collect();
    let amending: Vec<&str> = texts
        .iter()
        .filter(|t| country::amends(t.title))
        .map(|t| t.uid)
        .collect();
    let mut arts = Vec::new();
    for chunk in amending.chunks(300) {
        arts.extend(repo.country_articles(chunk).await?);
    }
    let targets: Vec<String> = country::targets(&texts, &view(&arts), &country::index(&texts))
        .into_iter()
        .filter(|u| !amending.contains(&u.as_str()))
        .collect();
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    for chunk in targets.chunks(300) {
        arts.extend(repo.country_articles(chunk).await?);
    }
    let articles = view(&arts);
    let mut counts: BTreeMap<(&'static str, String), usize> = BTreeMap::new();
    let derived = country::derive(&texts, &articles, &mut |n| {
        *counts.entry((n.section, n.key)).or_default() += 1;
    });
    let mut writes: Vec<DerivedStateWrite> = Vec::with_capacity(derived.len());
    for d in derived {
        let (start_origin, starts_on) = match d.start {
            Start::Received(x) => ("received", Some(chrono_date(x))),
            Start::Computed(x) => ("computed", Some(chrono_date(x))),
            Start::Unknown => ("unknown", None),
        };
        let (state, wording, stop_reason) = match d.state {
            State::Wording(w) => ("wording", Some(w.render()), None),
            State::Repealed => ("repealed", None, None),
            State::Stopped(why) => ("stopped", None, Some(why)),
        };
        writes.push(DerivedStateWrite {
            text_uid: d.text_uid,
            num_key: d.num_key,
            seq: 0,
            starts_on,
            ends_on: None,
            start_origin,
            state,
            wording,
            stop_reason,
            act_uid: d.act_uid,
            act_article: d.act_article,
        });
    }
    writes.sort_by(|a, b| (&a.text_uid, &a.num_key).cmp(&(&b.text_uid, &b.num_key)));
    renumber(&mut writes);
    for ((section, key), n) in &counts {
        info!(jurisdiction, section, key = key.as_str(), n, "derive");
    }
    info!(
        jurisdiction,
        states = writes.len(),
        apply,
        "derived article states"
    );
    if apply {
        let n = repo
            .replace_derived_states(jurisdiction, DERIVER_VERSION, &writes)
            .await?;
        info!(jurisdiction, written = n, "derived article states written");
    }
    Ok(())
}

/// Each article's states numbered in the order of the acts, each ending
/// where the next one starts.
fn renumber(writes: &mut [DerivedStateWrite]) {
    for k in 0..writes.len() {
        let same = |a: &DerivedStateWrite, b: &DerivedStateWrite| {
            a.text_uid == b.text_uid && a.num_key == b.num_key
        };
        writes[k].seq = match k {
            0 => 1,
            _ if same(&writes[k - 1], &writes[k]) => writes[k - 1].seq + 1,
            _ => 1,
        };
        if k > 0 && same(&writes[k - 1], &writes[k]) {
            writes[k - 1].ends_on = writes[k].starts_on;
        }
    }
}
