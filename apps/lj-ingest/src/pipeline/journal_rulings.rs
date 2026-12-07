//! The rulings the journals print, written as decisions of their issuers: each new act as its
//! journal's step writes it, the stock once by `journal-rulings`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufRead;
use std::path::Path;

use anyhow::{anyhow, Result};
use lj_core::decision::Decision;
use lj_parse::journal_ruling::{
    court_of_code, journal_rulings as rulings_of, reads_act, ruling_kind, ruling_source_fields,
    ruling_source_uid, JournalAct, RulingPrint, JORF_NATURES, JOURNALS,
};
use lj_parse::FromSourceFields;
use lj_store::repository::{DecisionRepository, JournalActKey, JournalActRead};
use serde_json::Value;

use super::batch::drain_batch;
use super::publication_text::{heading_of, printed_text};
use super::{content_checksum, generate_public_id, Candidate, IngestCounts, IngestMode, WriteMode};
use crate::config::Settings;

/// Acts read and written per statement.
const LOT: usize = 200;

/// What a sort read and wrote.
#[derive(Default)]
struct SortCounts {
    read: usize,
    rulings: BTreeMap<(&'static str, &'static str), usize>,
    /// The rulings left unwritten as the term their issuer named them for is over.
    unnamed: usize,
    written: IngestCounts,
}

/// The acts that print a ruling, each with its first ruling's provenance, by `text_uid`.
type Ruled = BTreeMap<String, String>;

fn source_of(journal: &str) -> &'static str {
    if journal == "JORF" {
        "jorf"
    } else {
        "bulletin"
    }
}

/// The candidates of the rulings an act prints, each with its provenance.
fn candidates(read: &JournalActRead, heading: Option<&str>) -> Vec<(String, Candidate)> {
    let text = printed_text(&read.act);
    let date_texte = read
        .date_texte
        .as_deref()
        .and_then(|d| d.parse::<jiff::civil::Date>().ok());
    let act = JournalAct {
        journal: &read.journal_code,
        title: &read.act.title,
        authority: read.authority.as_deref(),
        heading,
        text: &text,
        date_texte,
    };
    let rulings = rulings_of(&act);
    let gathered = rulings.first().is_some_and(|r| r.court.code == "cneser");
    let source = source_of(&read.journal_code);
    let url = read.url.clone().or_else(|| {
        (source == "jorf").then(|| {
            format!(
                "https://www.legifrance.gouv.fr/jorf/id/{}",
                read.act.text_uid
            )
        })
    });
    let print = RulingPrint {
        journal: &read.journal_code,
        text_uid: &read.act.text_uid,
        title: &read.act.title,
        issue: read.issue_uid.as_deref(),
        page: read.page,
        nor: read.nor.as_deref(),
        eli: read.eli.as_deref(),
        url: url.as_deref(),
    };
    rulings
        .iter()
        .enumerate()
        .map(|(i, ruling)| {
            let uid = ruling_source_uid(source, &read.act.text_uid, gathered.then_some(i + 1));
            let fields = ruling_source_fields(ruling, &print);
            let candidate = Candidate {
                decision_id: None,
                public_id: generate_public_id(),
                content_checksum: content_checksum(ruling.text.as_bytes()),
                decision: Decision::from_source_fields(&ruling.text, &fields, &uid),
                prebuilt_source_fields: Some(fields),
                prebuilt_extracted: None,
                raw_payload: Vec::new(),
                payload_format: "json".to_string(),
                write_mode: WriteMode::Full,
                passages: true,
                distinct: false,
            };
            (uid, candidate)
        })
        .collect()
}

/// Sorts the acts of `keys` the sort reads, by lots, and with `apply` writes the decisions of
/// the rulings they print.
async fn sort_keys(
    repo: &DecisionRepository<'_>,
    keys: &[JournalActKey],
    apply: bool,
    counts: &mut SortCounts,
) -> Result<Ruled> {
    let read: Vec<&JournalActKey> = keys
        .iter()
        .filter(|k| k.language == "fr" && reads_act(&k.journal_code, &k.nature, &k.title))
        .collect();
    let mut ruled = Ruled::new();
    let today = chrono::Local::now().date_naive().to_string();
    for lot in read.chunks(LOT) {
        let acts = repo
            .journal_ruling_acts(lot)
            .await
            .map_err(|e| anyhow!("journal_ruling_acts: {e}"))?;
        let issues: Vec<(String, String)> = acts
            .iter()
            .filter_map(|a| Some((a.issue_uid.clone()?, a.language.clone())))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let tocs = repo
            .issue_tocs(&issues)
            .await
            .map_err(|e| anyhow!("issue_tocs: {e}"))?;
        let mut batch = Vec::new();
        for act in &acts {
            counts.read += 1;
            let heading = act
                .issue_uid
                .as_ref()
                .and_then(|i| tocs.get(&(i.clone(), act.language.clone())))
                .and_then(|toc| heading_of(toc, &act.act.text_uid));
            let found = candidates(act, heading.as_deref());
            if let Some((uid, _)) = found.first() {
                ruled.insert(act.act.text_uid.clone(), uid.clone());
            }
            for (uid, c) in found {
                let fields = c.prebuilt_source_fields.as_ref().expect("built above");
                if let Some(until) = fields["named_until"].as_str() {
                    if until <= today.as_str()
                        || repo
                            .is_expired(&uid, &c.content_checksum)
                            .await
                            .map_err(|e| anyhow!("is_expired: {e}"))?
                    {
                        counts.unnamed += 1;
                        continue;
                    }
                }
                let court = fields["issuer"]
                    .as_str()
                    .and_then(court_of_code)
                    .expect("a ruling names its court");
                let kind = ruling_kind(fields).expect("a ruling names its kind");
                *counts.rulings.entry((court.code, kind.code())).or_default() += 1;
                batch.push(c);
            }
        }
        if apply && !batch.is_empty() {
            drain_batch(
                repo.conn,
                batch,
                IngestMode::MissingHash,
                &mut counts.written,
            )
            .await?;
        }
    }
    Ok(ruled)
}

/// The decision each of `texts` leads to, its first ruling's.
async fn ruled_decisions(
    repo: &DecisionRepository<'_>,
    ruled: &Ruled,
    texts: &[String],
) -> Result<HashMap<String, i64>> {
    let provenances: Vec<String> = texts.iter().map(|t| ruled[t].clone()).collect();
    let decisions = repo
        .provenance_decisions(&provenances)
        .await
        .map_err(|e| anyhow!("provenance_decisions: {e}"))?;
    Ok(texts
        .iter()
        .filter_map(|t| Some((t.clone(), decisions.get(&ruled[t])?.0)))
        .collect())
}

/// Writes the decisions of the rulings among the acts a journal's step has just written, and
/// moves out of the norms a ruling a norm was written for. Returns the acts printing one.
pub(super) async fn sort_written(
    repo: &DecisionRepository<'_>,
    text_uids: &[String],
) -> Result<HashSet<String>> {
    let keys = repo
        .journal_ruling_keys(text_uids, &JORF_NATURES)
        .await
        .map_err(|e| anyhow!("journal_ruling_keys: {e}"))?;
    let mut counts = SortCounts::default();
    let ruled = sort_keys(repo, &keys, true, &mut counts).await?;
    let uids: Vec<String> = ruled.keys().cloned().collect();
    let held: Vec<String> = repo
        .held_norms(&uids)
        .await
        .map_err(|e| anyhow!("held_norms: {e}"))?
        .into_iter()
        .collect();
    if !held.is_empty() {
        let rulings: Vec<(String, i64)> = ruled_decisions(repo, &ruled, &held)
            .await?
            .into_iter()
            .collect();
        repo.move_to_journal(&held, &rulings)
            .await
            .map_err(|e| anyhow!("move_to_journal: {e}"))?;
    }
    if counts.read > 0 {
        tracing::info!(
            read = counts.read,
            rulings = counts.rulings.values().sum::<usize>(),
            created = counts.written.created,
            updated = counts.written.updated,
            left_norms = held.len(),
            "journal rulings"
        );
    }
    Ok(ruled.into_keys().collect())
}

/// Whether a bulletin's act prints a ruling, read before its publication is written.
pub(super) fn prints_ruling(
    journal: &str,
    title: &str,
    text: &str,
    signed: Option<chrono::NaiveDate>,
) -> bool {
    use chrono::Datelike;
    let date_texte = signed
        .and_then(|d| jiff::civil::Date::new(d.year() as i16, d.month() as i8, d.day() as i8).ok());
    !rulings_of(&JournalAct {
        journal,
        title,
        authority: None,
        heading: None,
        text,
        date_texte,
    })
    .is_empty()
}

/// The texts of a move's trace the norms take back: a rule by `leaves_norms`, no ruling, and
/// none the norms hold today.
async fn rules_back(
    repo: &DecisionRepository<'_>,
    trace: &Path,
    ruled: &HashSet<String>,
) -> Result<Vec<Value>> {
    let file = std::fs::File::open(trace).map_err(|e| anyhow!("{}: {e}", trace.display()))?;
    let reader = std::io::BufReader::new(flate2::read::MultiGzDecoder::new(file));
    let mut back = Vec::new();
    for line in reader.lines() {
        let line: Value = serde_json::from_str(&line?)?;
        let text = &line["legal_text"];
        let field = |k: &str| text[k].as_str().unwrap_or_default();
        if lj_norm::individual::leaves_norms(field("jurisdiction"), field("nature"), field("title"))
            .is_none()
            && !lj_norm::individual::is_protected_act(field("title"))
            && !ruled.contains(field("text_uid"))
        {
            back.push(line);
        }
    }
    let uid = |l: &Value| {
        l["legal_text"]["text_uid"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let uids: Vec<String> = back.iter().map(uid).collect();
    let held = repo
        .held_norms(&uids)
        .await
        .map_err(|e| anyhow!("held_norms: {e}"))?;
    back.retain(|l| !held.contains(&uid(l)));
    Ok(back)
}

/// Sorts the stock of the journals of [`JOURNALS`] and counts its rulings per issuer and kind;
/// with `apply`, writes them and moves them out of the norms, and takes back `restore`'s rules.
pub async fn journal_rulings(apply: bool, restore: Option<&Path>) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    conn.batch_execute("SET statement_timeout = 0")
        .await
        .map_err(|e| anyhow!("set statement_timeout: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    if apply {
        repo.seed_jurisdictions(&super::jurisdiction_seed::seed())
            .await
            .map_err(|e| anyhow!("seed_jurisdictions: {e}"))?;
    }
    let keys = repo
        .journal_ruling_queue(&JOURNALS, &JORF_NATURES)
        .await
        .map_err(|e| anyhow!("journal_ruling_queue: {e}"))?;
    let mut counts = SortCounts::default();
    let ruled = sort_keys(&repo, &keys, apply, &mut counts).await?;
    for ((court, kind), rulings) in &counts.rulings {
        tracing::info!(court, kind, rulings, "journal-rulings: sorted");
    }
    let uids: Vec<String> = ruled.keys().cloned().collect();
    let held: Vec<String> = repo
        .held_norms(&uids)
        .await
        .map_err(|e| anyhow!("held_norms: {e}"))?
        .into_iter()
        .collect();
    let ruled_texts: HashSet<String> = ruled.keys().cloned().collect();
    let back = match restore {
        Some(trace) => rules_back(&repo, trace, &ruled_texts).await?,
        None => Vec::new(),
    };
    tracing::warn!(
        queued = keys.len(),
        read = counts.read,
        acts = ruled.len(),
        rulings = counts.rulings.values().sum::<usize>(),
        unnamed = counts.unnamed,
        in_norms = held.len(),
        rules_back = back.len(),
        apply,
        "journal-rulings"
    );
    if !apply {
        return Ok(());
    }
    let decisions = ruled_decisions(&repo, &ruled, &held).await?;
    let moved = super::move_to_journal::move_traced(&repo, &settings, &held, &decisions).await?;
    let restored = repo
        .restore_traced(&back)
        .await
        .map_err(|e| anyhow!("restore_traced: {e}"))?;
    tracing::warn!(
        created = counts.written.created,
        updated = counts.written.updated,
        skipped = counts.written.skipped,
        left_norms = moved.texts,
        slugs = moved.slugs,
        restored,
        "journal-rulings: written"
    );
    Ok(())
}
