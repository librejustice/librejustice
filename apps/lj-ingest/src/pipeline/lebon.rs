//! `load-lebon`: the Recueil des arrêts du Conseil d'État of 1821 to 1954, cut from Gallica's OCR.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{json, Value};

use lj_core::decision::Decision;
use lj_parse::{
    lebon_decisions, lebon_description, lebon_is_tables, lebon_pagination, lebon_source_fields,
    lebon_source_uid, lebon_views, FromSourceFields, LebonCourt,
};

use lj_store::repository::DecisionRepository;

use lj_pg::db::Connection;

use super::batch::drain_batch;
use super::europe::europe_pool;
use super::{
    content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode,
    BATCH_SIZE,
};

/// A head the Recueil prints without its text, as the espèces of a group decided alike: 194 of the
/// 96,356 heads of 1848-1954 hold under 100 characters past their bracket.
const MIN_BODY_CHARS: usize = 100;

#[derive(Deserialize)]
struct Volume {
    year: i16,
    ark: String,
    views: usize,
    first: u32,
    last: u32,
}

/// The volumes another scan of the same tome holds: of two with one description and overlapping
/// pages, the one with fewer views.
fn rescanned(dir: &Path, volumes: &[Volume]) -> Result<HashSet<String>> {
    let mut by_description: BTreeMap<String, Vec<&Volume>> = BTreeMap::new();
    for v in volumes {
        let Ok(file) = fs::File::open(dir.join(format!("texte/{}.texteBrut.html", v.ark))) else {
            continue;
        };
        let mut head = Vec::new();
        file.take(1 << 16).read_to_end(&mut head)?;
        if let Some(d) = lebon_description(&String::from_utf8_lossy(&head)) {
            by_description.entry(d).or_default().push(v);
        }
    }
    Ok(by_description
        .values()
        .flat_map(|group| {
            group.iter().filter(|a| {
                group.iter().any(|b| {
                    a.ark != b.ark
                        && a.first <= b.last
                        && b.first <= a.last
                        && (a.views, &a.ark) < (b.views, &b.ark)
                })
            })
        })
        .map(|v| v.ark.clone())
        .collect())
}

/// The view a record's uid names, `gallica/<ark>/f<view>/…`.
fn uid_view(uid: &str) -> Option<usize> {
    uid.split('/').nth(2)?.strip_prefix('f')?.parse().ok()
}

/// The view and day of a record cut without a number, `gallica/<ark>/f<view>/<mm-dd>-<rank>`.
fn unnumbered_key(uid: &str) -> Option<(usize, String)> {
    let last = uid.rsplit('/').next()?;
    let b = last.as_bytes();
    let day = b.len() > 6
        && b[2] == b'-'
        && b[5] == b'-'
        && [0, 1, 3, 4].iter().all(|&i| b[i].is_ascii_digit());
    day.then(|| Some((uid_view(uid)?, last[..5].to_string())))
        .flatten()
}

/// The record each vanished uid without a number hands its provenance to: the one new head of its
/// view and day, where that view-day loses that uid alone. `came` holds each new uid's view and
/// `mm-dd`.
fn taken_over(gone: &[&str], came: &[(&str, usize, &str)]) -> Vec<(String, String)> {
    let mut lost: HashMap<(usize, String), Vec<&str>> = HashMap::new();
    for uid in gone {
        if let Some(k) = unnumbered_key(uid) {
            lost.entry(k).or_default().push(uid);
        }
    }
    let mut gained: HashMap<(usize, String), Vec<&str>> = HashMap::new();
    for (uid, view, day) in came {
        gained
            .entry((*view, day.to_string()))
            .or_default()
            .push(uid);
    }
    let mut moves: Vec<(String, String)> = lost
        .into_iter()
        .filter_map(
            |(k, from)| match (from.as_slice(), gained.get(&k).map(Vec::as_slice)) {
                ([from], Some([to])) => Some((from.to_string(), to.to_string())),
                _ => None,
            },
        )
        .collect();
    moves.sort();
    moves
}

/// Each held record paired with the new record of its view that carries the text the base holds
/// for it, where that text is one record's on both sides. `gone` and `came` hold uid and text.
fn by_text(gone: &[(&str, &str)], came: &[(&str, &str)]) -> Vec<(String, String)> {
    fn index<'a>(rs: &[(&'a str, &'a str)]) -> HashMap<(Option<usize>, &'a str), Vec<&'a str>> {
        let mut m: HashMap<(Option<usize>, &str), Vec<&str>> = HashMap::new();
        for (uid, text) in rs {
            m.entry((uid_view(uid), *text)).or_default().push(uid);
        }
        m
    }
    let (lost, found) = (index(gone), index(came));
    let mut pairs: Vec<(String, String)> = lost
        .iter()
        .filter_map(
            |(k, from)| match (from.as_slice(), found.get(k).map(Vec::as_slice)) {
                ([from], Some([to])) if from != to => Some((from.to_string(), to.to_string())),
                _ => None,
            },
        )
        .collect();
    pairs.sort();
    pairs
}

/// The renames that carry these pairs, each onto a uid no record holds by then: a pair waits for
/// the pair that frees its target, and a cycle goes through a temporary uid.
fn rename_order(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut pending: Vec<(String, String)> = pairs.to_vec();
    let mut order = Vec::with_capacity(pairs.len());
    while !pending.is_empty() {
        let held: HashSet<&str> = pending.iter().map(|(f, _)| f.as_str()).collect();
        match pending.iter().position(|(_, t)| !held.contains(t.as_str())) {
            Some(i) => order.push(pending.remove(i)),
            None => {
                let parked = format!("{}~", pending[0].0);
                order.push((pending[0].0.clone(), parked.clone()));
                pending[0].0 = parked;
            }
        }
    }
    order
}

/// The pairs [`by_text`] gives that a run carries: one onto a uid the base holds only where that
/// uid's own record moves away, and, for a record alone on its decision, none whose head falls on
/// a decision another source holds.
async fn text_moves(
    repo: &DecisionRepository<'_>,
    pairs: Vec<(String, String)>,
    cut: &HashMap<&str, (&Value, &str)>,
) -> Result<Vec<(String, String)>> {
    let tos: Vec<String> = pairs.iter().map(|(_, t)| t.clone()).collect();
    let known = repo.known_source_uids(&tos).await?;
    let froms: Vec<String> = pairs.iter().map(|(f, _)| f.clone()).collect();
    let shared: HashSet<String> = repo.shared_provenances(&froms).await?.into_iter().collect();
    let mut kept = Vec::with_capacity(pairs.len());
    for (from, to) in pairs {
        if shared.contains(&from) || !joins_another_source(repo, cut[to.as_str()].0).await? {
            kept.push((from, to));
        }
    }
    loop {
        let leaving: HashSet<String> = kept.iter().map(|(f, _)| f.clone()).collect();
        let before = kept.len();
        kept.retain(|(_, t)| !known.contains(t) || leaving.contains(t));
        if kept.len() == before {
            return Ok(kept);
        }
    }
}

/// A record's head as its `source_fields` give it: its day, its numbers, its name folded to
/// letters and digits.
struct Head {
    date: String,
    numbers: Vec<String>,
    name: String,
}

fn head(fields: &Value) -> Head {
    let text = |k: &str| fields.get(k).and_then(Value::as_str).unwrap_or_default();
    Head {
        date: text("decision_date").to_string(),
        numbers: fields
            .get("numbers")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        name: lj_fold::fold(text("case_name"))
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect(),
    }
}

/// How many characters two strings of one length differ by; `usize::MAX` across lengths.
fn chars_apart(a: &str, b: &str) -> usize {
    if a.len() != b.len() {
        return usize::MAX;
    }
    a.bytes().zip(b.bytes()).filter(|(x, y)| x != y).count()
}

/// Dice's coefficient over the two names' character pairs.
fn name_likeness(a: &str, b: &str) -> f64 {
    fn pairs(s: &str) -> HashMap<&[u8], usize> {
        let mut c: HashMap<&[u8], usize> = HashMap::new();
        for w in s.as_bytes().windows(2) {
            *c.entry(w).or_default() += 1;
        }
        c
    }
    let (pa, pb) = (pairs(a), pairs(b));
    let total: usize = pa.values().sum::<usize>() + pb.values().sum::<usize>();
    if total == 0 {
        return 0.0;
    }
    let shared: usize = pa
        .iter()
        .map(|(k, n)| (*n).min(pb.get(k).copied().unwrap_or(0)))
        .sum();
    2.0 * shared as f64 / total as f64
}

/// How far a new head reads as a vanished one: none when their days differ by more than one
/// digit, else their names' likeness plus 1 for a number in common or 0.8 for one a digit off.
fn likeness(gone: &Head, came: &Head) -> Option<f64> {
    if chars_apart(&gone.date, &came.date) > 1 {
        return None;
    }
    let number = gone
        .numbers
        .iter()
        .flat_map(|a| came.numbers.iter().map(move |b| chars_apart(a, b)))
        .map(|d| match d {
            0 => 1.0,
            1 => 0.8,
            _ => 0.0,
        })
        .fold(0.0, f64::max);
    Some(name_likeness(&gone.name, &came.name) + number)
}

// At these two, 123 of the 134 records the 1836 and 1845 reloads retired find a successor.
/// The least likeness a successor shows.
const SUCCESSOR_LIKENESS: f64 = 0.6;
/// The lead a successor holds over the next new head of its view.
const SUCCESSOR_LEAD: f64 = 0.3;

/// The new record each vanished record hands its decision to: the new head of its view that reads
/// as its own head, by [`likeness`], ahead of any other, and claimed by no other vanished record.
/// Each other vanished record comes back with the new heads that read close to it, none or
/// several.
#[allow(clippy::type_complexity)]
fn successors(
    gone: &[(String, Head)],
    came: &[(&str, Head)],
) -> (Vec<(String, String)>, Vec<(String, Vec<String>)>) {
    let close: Vec<(&str, Vec<(f64, &str)>)> = gone
        .iter()
        .map(|(uid, g)| {
            let mut c: Vec<(f64, &str)> = came
                .iter()
                .filter(|(n, _)| uid_view(n) == uid_view(uid))
                .filter_map(|(n, h)| Some((likeness(g, h)?, *n)))
                .filter(|(s, _)| *s >= SUCCESSOR_LIKENESS)
                .collect();
            c.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
            (uid.as_str(), c)
        })
        .collect();
    let pick = |c: &[(f64, &str)]| match c {
        [(_, n)] => Some(n.to_string()),
        [(a, n), (b, _), ..] if a - b >= SUCCESSOR_LEAD => Some(n.to_string()),
        _ => None,
    };
    let mut claimed: HashMap<String, usize> = HashMap::new();
    for (_, c) in &close {
        if let Some(n) = pick(c) {
            *claimed.entry(n).or_default() += 1;
        }
    }
    let (mut moves, mut unresolved) = (Vec::new(), Vec::new());
    for (uid, c) in close {
        match pick(&c) {
            Some(n) if claimed[&n] == 1 => moves.push((uid.to_string(), n)),
            _ => unresolved.push((
                uid.to_string(),
                c.into_iter().map(|(_, n)| n.to_string()).collect(),
            )),
        }
    }
    (moves, unresolved)
}

/// The checksum a record is written under: its fields and text.
fn record_checksum(fields: &Value, text: &str) -> Result<String> {
    Ok(content_checksum(&serde_json::to_vec(
        &json!({"fields": fields, "text": text}),
    )?))
}

/// Whether the record of these fields falls, by court, day and number, on a decision another
/// source holds.
async fn joins_another_source(repo: &DecisionRepository<'_>, fields: &Value) -> Result<bool> {
    let h = head(fields);
    let court = fields.get("court").and_then(Value::as_str);
    let date = NaiveDate::parse_from_str(&h.date, "%Y-%m-%d");
    match (court, date) {
        (Some(court), Ok(date)) if !h.numbers.is_empty() => Ok(repo
            .held_by_another_source_at(&court.to_lowercase(), date, &h.numbers, "gallica")
            .await?),
        _ => Ok(false),
    }
}

/// Vanished records each with the record that takes its place and the rule that paired them,
/// `view-day` for [`taken_over`] or `head` for [`successors`], and the others each with why none
/// does.
type Pairing = (Vec<(String, String, &'static str)>, Vec<(String, String)>);

/// Each vanished record paired with the new record that takes its place, [`taken_over`] where the
/// two share day, Recueil page and formation, then [`successors`]; and each other one with the new
/// heads that read close to it, none or several.
fn pair(gone: &[(String, Value)], came: &[(&str, &Value)]) -> Pairing {
    let days: Vec<(&str, usize, &str)> = came
        .iter()
        .filter_map(|(uid, f)| {
            let day = f.get("decision_date")?.as_str()?.get(5..)?;
            Some((*uid, uid_view(uid)?, day))
        })
        .collect();
    let uids: Vec<&str> = gone.iter().map(|(u, _)| u.as_str()).collect();
    let gone_fields: HashMap<&str, &Value> = gone.iter().map(|(u, f)| (u.as_str(), f)).collect();
    let came_fields: HashMap<&str, &Value> = came.iter().copied().collect();
    let same_place = |a: &Value, b: &Value| {
        ["decision_date", "recueil_page", "formation"]
            .iter()
            .all(|k| a.get(k) == b.get(k))
    };
    let mut moves: Vec<(String, String, &'static str)> = taken_over(&uids, &days)
        .into_iter()
        .filter(|(f, t)| same_place(gone_fields[f.as_str()], came_fields[t.as_str()]))
        .map(|(f, t)| (f, t, "view-day"))
        .collect();
    let from: HashSet<&str> = moves.iter().map(|(f, _, _)| f.as_str()).collect();
    let to: HashSet<&str> = moves.iter().map(|(_, t, _)| t.as_str()).collect();
    let gone_heads: Vec<(String, Head)> = gone
        .iter()
        .filter(|(u, _)| !from.contains(u.as_str()))
        .map(|(u, f)| (u.clone(), head(f)))
        .collect();
    let came_heads: Vec<(&str, Head)> = came
        .iter()
        .filter(|(u, _)| !to.contains(u))
        .map(|(u, f)| (*u, head(f)))
        .collect();
    let (found, close) = successors(&gone_heads, &came_heads);
    moves.extend(found.into_iter().map(|(f, t)| (f, t, "head")));
    let unresolved = close
        .into_iter()
        .map(|(uid, c)| {
            let why = if c.is_empty() {
                "none".to_string()
            } else {
                format!("several: {}", c.join(" "))
            };
            (uid, why)
        })
        .collect();
    (moves, unresolved)
}

/// Each vanished record of a volume renamed onto its successor, by [`pair`]; and each other one
/// with why it has none. A successor written before, or, for a record alone on its decision, one
/// falling on a decision another source holds, is none.
async fn successions(
    repo: &DecisionRepository<'_>,
    gone: &[&str],
    came: &[(&str, &Value)],
) -> Result<Pairing> {
    let uids: Vec<String> = gone.iter().map(|u| u.to_string()).collect();
    let (moves, mut unresolved) = pair(&repo.provenance_fields(&uids).await?, came);
    let tos: Vec<String> = moves.iter().map(|(_, t, _)| t.clone()).collect();
    let written: HashSet<String> = repo
        .provenance_fields(&tos)
        .await?
        .into_iter()
        .map(|(u, _)| u)
        .collect();
    let froms: Vec<String> = moves.iter().map(|(f, _, _)| f.clone()).collect();
    let shared: HashSet<String> = repo.shared_provenances(&froms).await?.into_iter().collect();
    let fields: HashMap<&str, &Value> = came.iter().copied().collect();
    let mut kept = Vec::with_capacity(moves.len());
    for (from, to, by) in moves {
        if written.contains(&to) {
            unresolved.push((from, format!("{to}, written before")));
        } else if !shared.contains(&from) && joins_another_source(repo, fields[to.as_str()]).await?
        {
            unresolved.push((from, format!("{to}, on a decision another source holds")));
        } else {
            kept.push((from, to, by));
        }
    }
    kept.sort();
    unresolved.sort();
    Ok((kept, unresolved))
}

/// The candidate a record of these fields and text is written as.
fn candidate(uid: &str, fields: &Value, text: &str) -> Result<Candidate> {
    Ok(Candidate {
        decision_id: None,
        public_id: generate_public_id(),
        content_checksum: record_checksum(fields, text)?,
        decision: Decision::from_source_fields(text, fields, uid),
        prebuilt_source_fields: Some(fields.clone()),
        prebuilt_extracted: None,
        raw_payload: Vec::new(),
        payload_format: "html".to_string(),
        write_mode: WriteMode::Full,
        passages: true,
        distinct: false,
    })
}

/// Puts each record of the volume an earlier reload retired back on its decision: the record that
/// took its place, by [`pair`] among the records alone on a decision newer than every retired
/// record's of the volume, moves onto that decision and is written there, and its own decision
/// leaves as an absorbed copy does. Returns the records restored and those left retired.
async fn restore_volume(
    conn: &Connection,
    ark: &str,
    records: &[(&str, &Value, &str)],
    dry_run: bool,
    counts: &mut IngestCounts,
) -> Result<(usize, usize)> {
    let repo = DecisionRepository::new(conn);
    let retired = repo
        .retired_provenances("gallica", &format!("gallica/{ark}/"))
        .await?;
    let Some(floor) = retired.iter().map(|(_, id, _)| *id).max() else {
        return Ok((0, 0));
    };
    let uids: Vec<String> = records.iter().map(|(u, _, _)| u.to_string()).collect();
    let held = repo.find_ingest_states(&uids).await?;
    let shared: HashSet<String> = repo.shared_provenances(&uids).await?.into_iter().collect();
    let came: Vec<(&str, &Value)> = records
        .iter()
        .filter(|(u, _, _)| held.get(*u).is_some_and(|s| s.id > floor) && !shared.contains(*u))
        .map(|(u, f, _)| (*u, *f))
        .collect();
    let gone: Vec<(String, Value)> = retired
        .iter()
        .map(|(u, _, f)| (u.clone(), f.clone()))
        .collect();
    let keeper: HashMap<&str, i64> = retired.iter().map(|(u, id, _)| (u.as_str(), *id)).collect();
    let by_uid: HashMap<&str, (&Value, &str)> =
        records.iter().map(|(u, f, t)| (*u, (*f, *t))).collect();
    let (mut moves, mut unresolved) = pair(&gone, &came);
    moves.sort();
    unresolved.sort();
    for (from, to, by) in &moves {
        let keeper = keeper[from.as_str()];
        if !dry_run {
            super::extract_ctx(conn).await?;
            repo.restore_onto(from, keeper, to).await?;
            let (fields, text) = by_uid[to.as_str()];
            drain_batch(
                conn,
                vec![candidate(to, fields, text)?],
                IngestMode::MissingHash,
                counts,
            )
            .await?;
        }
        tracing::warn!(
            from,
            to,
            by,
            keeper,
            dry_run,
            "lebon: retired record restored"
        );
    }
    for (uid, successor) in &unresolved {
        tracing::warn!(
            uid,
            successor,
            dry_run,
            "lebon: retired record left retired"
        );
    }
    Ok((moves.len(), unresolved.len()))
}

/// What writing these records would count, read from the base: a record held under the same
/// checksum is unchanged; one held otherwise, renamed onto, ranked anew, written before or falling
/// on a decision another source holds is updated; any other is created.
async fn count_writes(
    repo: &DecisionRepository<'_>,
    records: &[(&str, &Value, String)],
    renamed_to: &HashSet<&str>,
    ranked_anew: &HashSet<String>,
    counts: &mut IngestCounts,
) -> Result<()> {
    let uids: Vec<String> = records.iter().map(|(u, _, _)| u.to_string()).collect();
    let held = repo.find_ingest_states(&uids).await?;
    let unheld: Vec<String> = uids
        .iter()
        .filter(|u| !held.contains_key(*u))
        .cloned()
        .collect();
    let written: HashSet<String> = repo
        .provenance_fields(&unheld)
        .await?
        .into_iter()
        .map(|(u, _)| u)
        .collect();
    for (uid, fields, checksum) in records {
        if renamed_to.contains(uid) || ranked_anew.contains(*uid) || written.contains(*uid) {
            counts.updated += 1;
        } else if let Some(state) = held.get(*uid) {
            if &state.content_checksum == checksum {
                counts.skipped += 1;
            } else {
                counts.updated += 1;
            }
        } else if joins_another_source(repo, fields).await? {
            counts.updated += 1;
        } else {
            counts.created += 1;
        }
    }
    Ok(())
}

/// Cuts the listed volumes, or `arks` alone, and writes their decisions, or with `restore` puts
/// the records earlier reloads retired back on their decisions; a dry run reads the base, counts
/// what the run would write and writes `cut/<ark>.jsonl` instead.
pub async fn load_lebon(dir: &Path, arks: &[String], restore: bool, dry_run: bool) -> Result<()> {
    let listing = dir.join("listing/volumes.json");
    let volumes: Vec<Volume> = serde_json::from_slice(
        &fs::read(&listing).with_context(|| listing.display().to_string())?,
    )?;
    let volumes: Vec<Volume> = volumes
        .into_iter()
        .filter(|v| arks.is_empty() || arks.contains(&v.ark))
        .collect();
    if volumes.is_empty() {
        bail!("no volume under {}", listing.display());
    }
    let rescanned = rescanned(dir, &volumes)?;
    if dry_run {
        fs::create_dir_all(dir.join("cut"))?;
    }
    let pool = europe_pool().await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    // A record the cut of its view no longer gives, read again from that view, is renamed onto its
    // successor, or retired.
    let mut held: HashMap<String, Vec<String>> = HashMap::new();
    for uid in repo.active_source_uids_of("gallica").await? {
        if let Some(ark) = uid.split('/').nth(1) {
            held.entry(ark.to_string()).or_default().push(uid);
        }
    }
    let mut retired = 0usize;
    let mut renamed = 0usize;
    let (mut restored, mut left_retired) = (0usize, 0usize);
    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    let mut counts = IngestCounts::default();
    let mut total = 0usize;
    for volume in &volumes {
        if rescanned.contains(&volume.ark) {
            *skipped.entry("rescanned").or_default() += 1;
            continue;
        }
        let texte = dir.join(format!("texte/{}.texteBrut.html", volume.ark));
        let Ok(html) = fs::read_to_string(&texte) else {
            *skipped.entry("not_fetched").or_default() += 1;
            continue;
        };
        let description = lebon_description(&html).unwrap_or_default();
        if lebon_is_tables(&description) {
            *skipped.entry("tables").or_default() += 1;
            continue;
        }
        let xml =
            fs::read_to_string(dir.join(format!("pagination/{}.pagination.xml", volume.ark)))?;
        let pages = lebon_pagination(&xml).map_err(|e| anyhow!("{}: {e}", volume.ark))?;
        let views = lebon_views(&html, &pages);
        let year = description
            .get(..4)
            .and_then(|y| y.parse().ok())
            .unwrap_or(volume.year);
        let mut decisions = lebon_decisions(&views, year);
        let heads = decisions.len();
        decisions.retain(|d| {
            d.text
                .get(d.head_len..)
                .is_some_and(|body| body.trim().chars().count() >= MIN_BODY_CHARS)
        });
        *skipped.entry("head_only").or_default() += heads - decisions.len();
        if decisions.is_empty() {
            tracing::warn!(
                ark = volume.ark,
                description,
                "lebon: a volume without a decision"
            );
            *skipped.entry("no_decision").or_default() += 1;
            continue;
        }
        let mut uids = HashSet::new();
        let mut unnumbered_on_view: BTreeMap<usize, usize> = BTreeMap::new();
        let mut candidates = Vec::with_capacity(decisions.len());
        for d in &decisions {
            let rank = unnumbered_on_view.entry(d.view).or_default();
            if d.numbers.is_empty() {
                *rank += 1;
            }
            let base = lebon_source_uid(&volume.ark, d, *rank);
            let mut uid = base.clone();
            let mut n = 1;
            while !uids.insert(uid.clone()) {
                n += 1;
                uid = format!("{base}-{n}");
            }
            candidates.push((uid, lebon_source_fields(&volume.ark, d), d));
        }
        let tc = decisions
            .iter()
            .filter(|d| d.court == LebonCourt::Tc)
            .count();
        let numbered = decisions.iter().filter(|d| !d.numbers.is_empty()).count();
        let named = decisions.iter().filter(|d| d.name.is_some()).count();
        tracing::warn!(
            ark = volume.ark,
            year,
            description,
            decisions = decisions.len(),
            tc,
            numbered,
            named,
            "lebon: volume cut"
        );
        total += decisions.len();

        if dry_run {
            let mut out = fs::File::create(dir.join(format!("cut/{}.jsonl", volume.ark)))?;
            for (uid, fields, d) in &candidates {
                serde_json::to_writer(
                    &mut out,
                    &json!({"uid": uid, "fields": fields, "text": d.text}),
                )?;
                out.write_all(b"\n")?;
            }
        }
        if restore {
            let records: Vec<(&str, &Value, &str)> = candidates
                .iter()
                .map(|(uid, fields, d)| (uid.as_str(), fields, d.text.as_str()))
                .collect();
            let (r, l) = restore_volume(&conn, &volume.ark, &records, dry_run, &mut counts).await?;
            restored += r;
            left_retired += l;
            continue;
        }
        let read: HashSet<usize> = views
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.text.trim().is_empty())
            .map(|(k, _)| k)
            .collect();
        let on_read: Vec<String> = held
            .remove(&volume.ark)
            .unwrap_or_default()
            .into_iter()
            .filter(|uid| uid_view(uid).is_some_and(|v| read.contains(&v)))
            .collect();
        let held_here: HashSet<String> = on_read.iter().cloned().collect();
        let cut: HashMap<&str, (&Value, &str)> = candidates
            .iter()
            .map(|(uid, fields, d)| (uid.as_str(), (fields, d.text.as_str())))
            .collect();
        let states = repo.find_ingest_states(&on_read).await?;
        let mut changed = Vec::new();
        for uid in &on_read {
            let same = match (cut.get(uid.as_str()), states.get(uid)) {
                (Some((fields, text)), Some(state)) => {
                    state.content_checksum == record_checksum(fields, text)?
                }
                _ => false,
            };
            if !same {
                changed.push(uid.clone());
            }
        }
        let held_text: HashMap<String, String> =
            repo.provenance_texts(&changed).await?.into_iter().collect();
        let moved: HashSet<&str> = changed
            .iter()
            .filter(|u| {
                cut.get(u.as_str())
                    .is_some_and(|(_, t)| held_text.get(*u).is_some_and(|h| h != t))
            })
            .map(String::as_str)
            .collect();
        let gone_text: Vec<(&str, &str)> = changed
            .iter()
            .filter(|u| !cut.contains_key(u.as_str()) || moved.contains(u.as_str()))
            .filter_map(|u| Some((u.as_str(), held_text.get(u)?.as_str())))
            .collect();
        let came_text: Vec<(&str, &str)> = candidates
            .iter()
            .filter(|(u, _, _)| !held_here.contains(u) || moved.contains(u.as_str()))
            .map(|(u, _, d)| (u.as_str(), d.text.as_str()))
            .collect();
        let text_renames = text_moves(&repo, by_text(&gone_text, &came_text), &cut).await?;
        for (from, to) in &text_renames {
            renamed += 1;
            tracing::warn!(
                from,
                to,
                by = "text",
                dry_run,
                "lebon: record renamed onto its successor"
            );
        }
        if !dry_run {
            for (from, to) in rename_order(&text_renames) {
                repo.rename_provenance(&from, &to).await?;
            }
        }
        let text_from: HashSet<&str> = text_renames.iter().map(|(f, _)| f.as_str()).collect();
        let text_to: HashSet<&str> = text_renames.iter().map(|(_, t)| t.as_str()).collect();
        // A view-day whose count of heads without a number changed ranks them anew: a rank-based
        // uid the cut still gives under another text now names another head, retired before the write.
        let count = |us: &mut dyn Iterator<Item = &String>| {
            let mut c: HashMap<(usize, String), usize> = HashMap::new();
            for k in us.filter_map(|u| unnumbered_key(u)) {
                *c.entry(k).or_default() += 1;
            }
            c
        };
        let (was, now) = (count(&mut on_read.iter()), count(&mut uids.iter()));
        let unread: HashSet<&str> = changed
            .iter()
            .filter(|u| !held_text.contains_key(*u))
            .map(String::as_str)
            .collect();
        let mut kept = Vec::with_capacity(on_read.len());
        let mut ranked_anew = HashSet::new();
        for uid in &on_read {
            let shifted = uids.contains(uid)
                && !text_from.contains(uid.as_str())
                && (moved.contains(uid.as_str()) || unread.contains(uid.as_str()))
                && unnumbered_key(uid)
                    .is_some_and(|k| now.get(&k).is_some_and(|n| Some(n) != was.get(&k)));
            if shifted {
                if !dry_run {
                    repo.delete(uid).await?;
                }
                retired += 1;
                tracing::warn!(
                    uid,
                    dry_run,
                    "lebon: record retired, its view-day ranked anew"
                );
                ranked_anew.insert(uid.clone());
            } else {
                kept.push(uid);
            }
        }
        let gone: Vec<&str> = kept
            .iter()
            .filter(|uid| !uids.contains(**uid) && !text_from.contains(uid.as_str()))
            .map(|uid| uid.as_str())
            .collect();
        let came: Vec<(&str, &Value)> = candidates
            .iter()
            .filter(|(uid, _, _)| !held_here.contains(uid) && !text_to.contains(uid.as_str()))
            .map(|(uid, fields, _)| (uid.as_str(), fields))
            .collect();
        let (moves, unresolved) = successions(&repo, &gone, &came).await?;
        for (from, to, by) in &moves {
            if !dry_run {
                repo.rename_provenance(from, to).await?;
            }
            renamed += 1;
            tracing::warn!(
                from,
                to,
                by,
                dry_run,
                "lebon: record renamed onto its successor"
            );
        }
        if dry_run {
            let renamed_to: HashSet<&str> = moves
                .iter()
                .map(|(_, to, _)| to.as_str())
                .chain(text_to.iter().copied())
                .collect();
            let records = candidates
                .iter()
                .map(|(uid, fields, d)| {
                    Ok((uid.as_str(), fields, record_checksum(fields, &d.text)?))
                })
                .collect::<Result<Vec<_>>>()?;
            count_writes(&repo, &records, &renamed_to, &ranked_anew, &mut counts).await?;
        } else {
            let mut batch = Vec::with_capacity(BATCH_SIZE);
            for (uid, fields, d) in &candidates {
                batch.push(candidate(uid, fields, &d.text)?);
                if batch.len() >= BATCH_SIZE {
                    drain_batch(
                        &conn,
                        std::mem::take(&mut batch),
                        IngestMode::MissingHash,
                        &mut counts,
                    )
                    .await?;
                }
            }
            drain_batch(&conn, batch, IngestMode::MissingHash, &mut counts).await?;
        }
        for (uid, successor) in unresolved {
            if !dry_run {
                repo.delete(&uid).await?;
            }
            retired += 1;
            tracing::warn!(
                uid,
                successor,
                dry_run,
                "lebon: record retired, its view no longer cuts it"
            );
        }
    }
    tracing::warn!(
        volumes = volumes.len(),
        decisions = total,
        skipped = ?skipped,
        created = counts.created,
        updated = counts.updated,
        unchanged = counts.skipped,
        held = counts.held,
        copies = counts.copies,
        errors = counts.errors,
        retired,
        renamed,
        restored,
        left_retired,
        dry_run,
        "lebon: done"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_without_a_number_is_keyed_by_its_view_and_day() {
        assert_eq!(
            unnumbered_key("gallica/bpt6k57465508/f602/06-17-1"),
            Some((602, "06-17".to_string()))
        );
        assert_eq!(
            unnumbered_key("gallica/bpt6k57465508/f602/06-17-1-2"),
            Some((602, "06-17".to_string()))
        );
        assert_eq!(unnumbered_key("gallica/bpt6k57465508/f602/12045"), None);
        assert_eq!(uid_view("gallica/bpt6k57465508/f602/12045"), Some(602));
    }

    #[test]
    fn a_record_follows_its_text_to_the_uid_its_view_now_gives_it_and_the_renames_never_collide() {
        let uid = |tail: &str| format!("gallica/bpt6k57465508/{tail}");
        // f177 held two heads without a number; the first gained 10714, the second moved up a rank.
        // f300 held two whose numbers the cut now reads, f410 a text read nowhere else.
        let gone: Vec<(String, &str)> = [
            ("f177/02-13-1", "Sect. Cont. 10,714. Sieur A"),
            ("f177/02-13-2", "Sect. Cont. Sieur B"),
            ("f300/03-01-1", "30,111. Sieur C"),
            ("f300/03-01-2", "30,112. Sieur D"),
            ("f410/21295", "21,295. Sieur E"),
            ("f500/05-02-1", "Sieur F"),
        ]
        .map(|(t, x)| (uid(t), x))
        .into();
        let came: Vec<(String, &str)> = [
            ("f177/10714", "Sect. Cont. 10,714. Sieur A"),
            ("f177/02-13-1", "Sect. Cont. Sieur B"),
            ("f300/30112", "30,112. Sieur D"),
            ("f300/30111", "30,111. Sieur C"),
            ("f410/21296", "21,296. Sieur E"),
            ("f600/05-02-1", "Sieur F"),
        ]
        .map(|(t, x)| (uid(t), x))
        .into();
        let gone: Vec<(&str, &str)> = gone.iter().map(|(u, x)| (u.as_str(), *x)).collect();
        let came: Vec<(&str, &str)> = came.iter().map(|(u, x)| (u.as_str(), *x)).collect();
        let pairs = by_text(&gone, &came);
        let pair = |a: &str, b: &str| (uid(a), uid(b));
        assert_eq!(
            pairs,
            vec![
                pair("f177/02-13-1", "f177/10714"),
                pair("f177/02-13-2", "f177/02-13-1"),
                pair("f300/03-01-1", "f300/30111"),
                pair("f300/03-01-2", "f300/30112"),
            ]
        );
        assert_eq!(
            rename_order(&pairs),
            vec![
                pair("f177/02-13-1", "f177/10714"),
                pair("f177/02-13-2", "f177/02-13-1"),
                pair("f300/03-01-1", "f300/30111"),
                pair("f300/03-01-2", "f300/30112"),
            ]
        );
        let swap = vec![
            pair("f1/01-01-1", "f1/01-01-2"),
            pair("f1/01-01-2", "f1/01-01-1"),
        ];
        assert_eq!(
            rename_order(&swap),
            vec![
                pair("f1/01-01-1", "f1/01-01-1~"),
                pair("f1/01-01-2", "f1/01-01-1"),
                pair("f1/01-01-1~", "f1/01-01-2"),
            ]
        );
    }

    #[test]
    fn a_head_that_gained_its_number_takes_over_the_record_its_view_day_lost() {
        let uid = |tail: &str| format!("gallica/bpt6k57465508/{tail}");
        let gone: Vec<String> = [
            "f602/06-17-1",
            "f177/02-13-1",
            "f177/02-13-2",
            "f300/03-01-1",
            "f410/21295",
        ]
        .map(uid)
        .into();
        let came: Vec<(String, usize, &str)> = [
            ("f602/12045", 602, "06-17"),
            ("f177/10714", 177, "02-13"),
            ("f177/10589", 177, "02-13"),
            ("f300/30111", 300, "03-01"),
            ("f300/30112", 300, "03-01"),
            ("f410/21296", 410, "05-02"),
        ]
        .map(|(t, v, d)| (uid(t), v, d))
        .into();
        let gone: Vec<&str> = gone.iter().map(String::as_str).collect();
        let came: Vec<(&str, usize, &str)> =
            came.iter().map(|(u, v, d)| (u.as_str(), *v, *d)).collect();
        assert_eq!(
            taken_over(&gone, &came),
            vec![(uid("f602/06-17-1"), uid("f602/12045"))]
        );
    }

    #[test]
    fn a_vanished_record_hands_its_decision_to_the_one_new_head_of_its_view_that_reads_as_its_own()
    {
        let h = |date: &str, numbers: &[&str], name: &str| {
            head(&json!({"decision_date": date, "numbers": numbers, "case_name": name}))
        };
        let gone = vec![
            // The name read again, the number a digit longer.
            (
                "gallica/a/f101/641".to_string(),
                h("1845-02-28", &["641"], "Spenlè"),
            ),
            // Day and number each a digit off, the name half read.
            (
                "gallica/a/f148/12074".to_string(),
                h("1836-05-25", &["12074"], "Picfa de la Seine"),
            ),
            // Three new heads on the view, one its own.
            (
                "gallica/a/f246/17163".to_string(),
                h("1845-05-02", &["17163"], "Ser"),
            ),
            // No new head reads as it.
            (
                "gallica/a/f29/17808".to_string(),
                h("1845-01-18", &["17808"], "Réboulet"),
            ),
            // Two vanished records read as one new head.
            (
                "gallica/a/f50/17313".to_string(),
                h("1845-01-24", &["17313"], "Dandry"),
            ),
            (
                "gallica/a/f50/17315-2".to_string(),
                h("1845-01-24", &["17315"], "Dandry"),
            ),
            // The same name on another view.
            (
                "gallica/a/f60/17000".to_string(),
                h("1845-01-24", &["17000"], "Frigard"),
            ),
        ];
        let came = [
            (
                "gallica/a/f101/16641",
                h("1845-02-28", &["16641"], "Spenlé"),
            ),
            (
                "gallica/a/f148/12574",
                h("1836-03-25", &["12574"], "Préfet de la Seine"),
            ),
            (
                "gallica/a/f246/17185",
                h("1845-05-02", &["17185", "17195"], "Heuzey et Deneirousse"),
            ),
            ("gallica/a/f246/17165", h("1845-05-02", &["17165"], "Ser")),
            ("gallica/a/f246/17181", h("1845-05-02", &["17181"], "Outin")),
            ("gallica/a/f29/16915", h("1845-01-18", &["16915"], "Perrin")),
            ("gallica/a/f50/17316", h("1845-01-24", &["17316"], "Dandry")),
            (
                "gallica/a/f61/17000",
                h("1845-01-24", &["17000"], "Frigard"),
            ),
        ];
        let (mut moves, mut unresolved) = successors(&gone, &came);
        moves.sort();
        unresolved.sort();
        assert_eq!(
            moves,
            vec![
                (
                    "gallica/a/f101/641".to_string(),
                    "gallica/a/f101/16641".to_string()
                ),
                (
                    "gallica/a/f148/12074".to_string(),
                    "gallica/a/f148/12574".to_string()
                ),
                (
                    "gallica/a/f246/17163".to_string(),
                    "gallica/a/f246/17165".to_string()
                ),
            ]
        );
        assert_eq!(
            unresolved,
            vec![
                ("gallica/a/f29/17808".to_string(), Vec::<String>::new()),
                (
                    "gallica/a/f50/17313".to_string(),
                    vec!["gallica/a/f50/17316".to_string()]
                ),
                (
                    "gallica/a/f50/17315-2".to_string(),
                    vec!["gallica/a/f50/17316".to_string()]
                ),
                ("gallica/a/f60/17000".to_string(), Vec::<String>::new()),
            ]
        );
    }
    #[test]
    fn a_view_day_pair_holds_where_both_records_open_on_one_page_of_one_formation() {
        let f = |date: &str, page: &str, name: &str| json!({"decision_date": date, "recueil_page": page, "formation": "Section", "case_name": name, "numbers": []});
        let gone = vec![
            (
                "gallica/a/f764/07-26-1".to_string(),
                f("1938-07-26", "757", "plénière)"),
            ),
            (
                "gallica/a/f765/07-26-2".to_string(),
                f("1938-07-26", "758", "plénière)"),
            ),
        ];
        let (a, b) = (
            f("1938-07-26", "757", "Sieur Delzoncle"),
            f("1938-07-26", "757", "Sieur Jouy"),
        );
        let came = vec![("gallica/a/f764/3055", &a), ("gallica/a/f765/2318", &b)];
        let (moves, unresolved) = pair(&gone, &came);
        assert_eq!(
            moves,
            vec![(
                "gallica/a/f764/07-26-1".to_string(),
                "gallica/a/f764/3055".to_string(),
                "view-day"
            )]
        );
        assert_eq!(
            unresolved,
            vec![("gallica/a/f765/07-26-2".to_string(), "none".to_string())]
        );
    }
}
