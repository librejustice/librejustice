//! The parliamentary dossiers and their documents, both chambers joined by the ids each gives the other's.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use regex::Regex;
use serde_json::json;

use lj_parse::parliament::{
    an_adopted_texts, an_document, an_dossier, an_register_entry, numbering, Document, Dosleg,
    Dossier, Law,
};
use lj_parse::questions::{copy_header, copy_values, Chamber, CopyRow};
use lj_sources::parliament::{
    an_dossier_records, an_dossiers_archive, AnRecord, Members, ParliamentClient,
    AN_REGISTER_ARCHIVE, AN_REPOSITORY, SENAT_DOSLEG,
};
use lj_store::repository::{DecisionRepository, ParliamentDocumentRow, ParliamentDossierRow};

use super::parliament_slugs::assign_parliament_slugs;

use crate::config::Settings;

const WRITE_CHUNK: usize = 2_000;
/// The legislatures of the Assemblée's dossiers in its open data.
const AN_LEGISLATURES: [u16; 3] = [15, 16, 17];

static LAW_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^loi\b[^,]{0,40}?n[°o]\s*(\d{2,4}-\d+)").unwrap());

struct Read {
    an_dossiers: Vec<Dossier>,
    an_documents: Vec<Document>,
    senat_dossiers: Vec<Dossier>,
    senat_documents: Vec<Document>,
}

pub async fn sync_parliament(dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = ParliamentClient::new(&settings.egress_proxy)
        .map_err(|e| anyhow!("parliament client: {e}"))?;
    let dir = settings.cache_dir().join("parliament");
    tokio::fs::create_dir_all(&dir).await?;
    let mut archives = Vec::new();
    for legislature in AN_LEGISLATURES {
        let path = an_dossiers_archive(legislature);
        let dest = dir.join(path.replace('/', "_"));
        client
            .file(&format!("{AN_REPOSITORY}/{path}"), &dest)
            .await
            .map_err(|e| anyhow!("{path}: {e}"))?;
        archives.push(dest);
    }
    let dosleg = dir.join("senat-dosleg.zip");
    client
        .file(SENAT_DOSLEG, &dosleg)
        .await
        .map_err(|e| anyhow!("Sénat dosleg: {e}"))?;
    let register = dir.join(AN_REGISTER_ARCHIVE.replace('/', "_"));
    client
        .file(&format!("{AN_REPOSITORY}/{AN_REGISTER_ARCHIVE}"), &register)
        .await
        .map_err(|e| anyhow!("{AN_REGISTER_ARCHIVE}: {e}"))?;
    let read = tokio::task::spawn_blocking(move || read_all(&archives, &dosleg)).await??;
    let register = tokio::task::spawn_blocking(move || register_entries(&register)).await??;
    tracing::info!(
        entries = register.len(),
        "parliament: the Assemblée's register read"
    );

    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);

    let known = repo
        .parliament_dossier_ids()
        .await
        .map_err(|e| anyhow!("parliament_dossier_ids: {e}"))?;
    let mut dossiers = merge_dossiers(&read, &known);
    let laws = repo
        .french_laws()
        .await
        .map_err(|e| anyhow!("french_laws: {e}"))?;
    let resolver = LawResolver::new(&laws);
    let (mut with_law, mut resolved, mut disagree) = (0, 0, 0);
    for d in &mut dossiers {
        let Some(law) = &d.law else { continue };
        with_law += 1;
        match resolver.resolve(law) {
            Resolution::One(uid) => {
                resolved += 1;
                d.row.law_text_uid = Some(uid);
            }
            Resolution::Disagree(uids) => {
                disagree += 1;
                tracing::warn!(dossier = %d.row.uid, ?law, ?uids, "parliament: the law's keys name different texts");
            }
            Resolution::None => {}
        }
        d.row.content_checksum = xxhash_rust::xxh3::xxh3_64(
            format!("{}{:?}", d.row.content_checksum, d.row.law_text_uid).as_bytes(),
        );
    }
    tracing::info!(
        dossiers = dossiers.len(),
        with_law,
        resolved,
        disagree,
        "parliament: dossiers and their laws"
    );
    let uid_of: HashMap<&str, &str> = dossiers
        .iter()
        .flat_map(|d| {
            std::iter::once(d.row.uid.as_str())
                .chain(d.row.aliases.iter().map(String::as_str))
                .map(move |id| (id, d.row.uid.as_str()))
        })
        .collect();
    let (documents, unmatched, folded) = merge_documents(&read, &uid_of);
    let mut by_kind: HashMap<(&str, &str), usize> = HashMap::new();
    for d in &documents {
        *by_kind
            .entry((d.chamber.as_str(), d.kind.as_str()))
            .or_default() += 1;
    }
    let mut by_kind: Vec<_> = by_kind.into_iter().collect();
    by_kind.sort();
    for ((chamber, kind), count) in by_kind {
        tracing::info!(chamber, kind, count, "parliament: documents");
    }
    tracing::info!(
        documents = documents.len(),
        with_dossier = documents.iter().filter(|d| d.dossier_uid.is_some()).count(),
        unmatched,
        folded = folded.len(),
        "parliament: documents read"
    );
    if dry_run {
        return Ok(());
    }

    let renamed = repo
        .upsert_parliament_register(&register)
        .await
        .map_err(|e| anyhow!("upsert_parliament_register: {e}"))?;
    tracing::info!(renamed, "parliament: the Assemblée's register written");
    let changed: Vec<&ParliamentDossierRow> = dossiers
        .iter()
        .filter(|d| d.known != Some(d.row.content_checksum))
        .map(|d| &d.row)
        .collect();
    conn.batch_execute("BEGIN").await?;
    for d in &changed {
        if let Err(e) = repo.upsert_parliament_dossier(d).await {
            conn.batch_execute("ROLLBACK").await?;
            return Err(anyhow!("upsert_parliament_dossier {}: {e}", d.uid));
        }
    }
    conn.batch_execute("COMMIT").await?;
    tracing::info!(written = changed.len(), "parliament: dossiers written");
    let mut changed: Vec<&ParliamentDocumentRow> = Vec::new();
    for source in ["an", "senat"] {
        let known = repo
            .parliament_checksums(source)
            .await
            .map_err(|e| anyhow!("parliament_checksums: {e}"))?;
        changed.extend(
            documents
                .iter()
                .filter(|d| d.source == source && known.get(&d.uid) != Some(&d.content_checksum)),
        );
    }
    for chunk in changed.chunks(WRITE_CHUNK) {
        conn.batch_execute("BEGIN").await?;
        for d in chunk {
            if let Err(e) = repo.upsert_parliament_document(d).await {
                conn.batch_execute("ROLLBACK").await?;
                return Err(anyhow!("upsert_parliament_document {}: {e}", d.uid));
            }
        }
        conn.batch_execute("COMMIT").await?;
    }
    tracing::info!(written = changed.len(), "parliament: documents written");
    let deleted = repo
        .delete_parliament_documents(&folded)
        .await
        .map_err(|e| anyhow!("delete_parliament_documents: {e}"))?;
    tracing::info!(deleted, "parliament: adopted texts' second editions folded");
    let absorbed: Vec<(String, String)> = dossiers
        .iter()
        .flat_map(|d| d.absorbed.iter().map(|a| (a.clone(), d.row.uid.clone())))
        .collect();
    let folded = repo
        .fold_parliament_dossiers(&absorbed)
        .await
        .map_err(|e| anyhow!("fold_parliament_dossiers: {e}"))?;
    tracing::info!(
        folded,
        "parliament: dossiers of one procedure folded into one"
    );
    assign_parliament_slugs(&repo).await?;
    Ok(())
}

/// Each actor's and organ's uid and name in the Assemblée's register archive.
fn register_entries(zip: &Path) -> Result<Vec<(String, String)>> {
    let mut members = Members::open(zip, ".json")?;
    let mut entries = Vec::new();
    while let Some((name, bytes)) = members.next_member()? {
        let record: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| anyhow!("{name}: {e}"))?;
        entries.extend(an_register_entry(&record));
    }
    Ok(entries)
}

fn read_all(archives: &[PathBuf], dosleg: &Path) -> Result<Read> {
    let (mut an_dossiers, mut an_documents, mut failed) = (Vec::new(), Vec::new(), 0);
    let mut adopted = Vec::new();
    for archive in archives {
        an_dossier_records(archive, |record| match record {
            AnRecord::Dossier(r) => match an_dossier(&r) {
                Ok(d) => {
                    adopted.extend(an_adopted_texts(&r));
                    an_dossiers.push(d);
                }
                Err(e) => {
                    failed += 1;
                    tracing::warn!(error = %e, "parliament: Assemblée dossier skipped");
                }
            },
            AnRecord::Document(r) => match an_document(&r) {
                Ok(d) => an_documents.push(d),
                Err(e) => {
                    failed += 1;
                    tracing::warn!(error = %e, "parliament: Assemblée document skipped");
                }
            },
        })
        .map_err(|e| anyhow!("{}: {e}", archive.display()))?;
    }
    // After the documents' own records, which carry a title and authors the act lacks.
    an_documents.extend(adopted);
    let mut base = Dosleg::default();
    let mut table: Option<(String, Vec<String>)> = None;
    lj_sources::parliament::senat_lines(dosleg, "dosleg.sql", |line| {
        if let Some(header) = copy_header(line) {
            table = Some(header);
            return;
        }
        if line.starts_with("\\.") {
            table = None;
            return;
        }
        if let Some((name, columns)) = &table {
            base.row(
                name,
                &CopyRow {
                    columns,
                    values: copy_values(line),
                },
            );
        }
    })
    .map_err(|e| anyhow!("Sénat dosleg: {e}"))?;
    let (senat_dossiers, senat_documents, skipped) = base.finish();
    tracing::info!(
        an_dossiers = an_dossiers.len(),
        an_documents = an_documents.len(),
        failed,
        senat_dossiers = senat_dossiers.len(),
        senat_documents = senat_documents.len(),
        skipped,
        "parliament: sources read"
    );
    Ok(Read {
        an_dossiers,
        an_documents,
        senat_dossiers,
        senat_documents,
    })
}

struct MergedDossier {
    row: ParliamentDossierRow,
    law: Option<Law>,
    known: Option<u64>,
    /// The base's other dossiers of this procedure, folded into `row`.
    absorbed: Vec<String>,
}

pub(super) fn chrono_date(d: jiff::civil::Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(d.year().into(), d.month() as u32, d.day() as u32)
}

fn chamber_label(c: Chamber) -> &'static str {
    match c {
        Chamber::Assemblee => "an",
        Chamber::Senat => "senat",
    }
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

/// Both chambers' dossiers joined on the ids each names, under the uid the base holds, else the Assemblée's.
fn merge_dossiers(read: &Read, known: &[(String, Vec<String>, u64)]) -> Vec<MergedDossier> {
    let all: Vec<(&Dossier, &str)> = read
        .an_dossiers
        .iter()
        .map(|d| (d, "an"))
        .chain(read.senat_dossiers.iter().map(|d| (d, "senat")))
        .collect();
    let mut parent: Vec<usize> = (0..all.len()).collect();
    let mut first: HashMap<String, usize> = HashMap::new();
    for (i, (d, _)) in all.iter().enumerate() {
        // Each chamber records some procedures under an id the other never names; the law they gave joins them.
        let law = d
            .law
            .as_ref()
            .and_then(|l| l.number.as_deref())
            .map(|n| format!("loi {}", n.trim()));
        for key in d.ids.iter().cloned().chain(law) {
            match first.get(&key) {
                Some(&j) => {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a] = b;
                }
                None => {
                    first.insert(key, i);
                }
            }
        }
    }
    let mut clusters: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..all.len() {
        let r = root(&mut parent, i);
        clusters.entry(r).or_default().push(i);
    }
    let held: HashMap<&str, (&str, u64)> = known
        .iter()
        .flat_map(|(uid, aliases, checksum)| {
            std::iter::once(uid.as_str())
                .chain(aliases.iter().map(String::as_str))
                .map(move |id| (id, (uid.as_str(), *checksum)))
        })
        .collect();
    let mut clusters: Vec<Vec<(&Dossier, &str)>> = clusters
        .into_values()
        .map(|members| {
            let mut members: Vec<(&Dossier, &str)> = members.iter().map(|&i| all[i]).collect();
            members.sort_by(|a, b| (a.1 != "an", &a.0.ids[0]).cmp(&(b.1 != "an", &b.0.ids[0])));
            members
        })
        .collect();
    clusters
        .sort_by(|a, b| (a[0].1 != "an", &a[0].0.ids[0]).cmp(&(b[0].1 != "an", &b[0].0.ids[0])));
    let cluster_ids: Vec<BTreeSet<&str>> = clusters
        .iter()
        .map(|members| {
            members
                .iter()
                .flat_map(|(d, _)| d.ids.iter().map(String::as_str))
                .collect()
        })
        .collect();
    // A row the base holds that the source now reads as several procedures stays with the one
    // that names its uid, the others minting their own.
    let mut keeper: HashMap<&str, usize> = HashMap::new();
    for (c, ids) in cluster_ids.iter().enumerate() {
        for (uid, _) in ids.iter().filter_map(|id| held.get(id)) {
            let at = keeper.entry(uid).or_insert(c);
            if ids.contains(uid) {
                *at = c;
            }
        }
    }
    let mut out = Vec::new();
    for (c, (members, ids)) in clusters.into_iter().zip(cluster_ids).enumerate() {
        let (lead, source) = members[0];
        let mut owners: Vec<(&str, u64)> = ids
            .iter()
            .filter_map(|id| held.get(id))
            .filter(|(uid, _)| keeper[uid] == c)
            .copied()
            .collect();
        owners.sort();
        owners.dedup();
        let uid = owners
            .first()
            .map_or(lead.ids[0].as_str(), |(uid, _)| uid)
            .to_string();
        let absorbed: Vec<String> = owners.iter().skip(1).map(|(u, _)| u.to_string()).collect();
        let law = members
            .iter()
            .fold(None::<Law>, |acc, (d, _)| match (acc, &d.law) {
                (None, l) => l.clone(),
                (Some(a), None) => Some(a),
                (Some(a), Some(b)) => Some(Law {
                    number: a.number.or(b.number.clone()),
                    nor: a.nor.or(b.nor.clone()),
                    jorftext: a.jorftext.or(b.jorftext.clone()),
                    signed: a.signed.or(b.signed),
                }),
            });
        let state = if law.is_some() {
            "promulgated".to_string()
        } else {
            lead.state.clone()
        };
        let opened = members.iter().filter_map(|(d, _)| d.opened).min();
        let closed = members.iter().find_map(|(d, _)| d.closed);
        let aliases: Vec<String> = ids
            .iter()
            .filter(|id| **id != uid)
            .map(|id| id.to_string())
            .collect();
        let known = owners.first().filter(|(u, _)| *u == uid).map(|(_, c)| *c);
        let procedure = json!(members
            .iter()
            .find(|(d, _)| !d.procedure.is_empty())
            .map_or(&[][..], |(d, _)| d.procedure.as_slice())
            .iter()
            .map(|s| json!({
                "stage": s.stage,
                "stage_label": s.stage_label,
                "code": s.code,
                "label": s.label,
                "date": s.dated.and_then(chrono_date),
                "organ": s.organ,
                "rapporteurs": s.rapporteurs,
                "texts": s.texts,
                "outcome": s.outcome,
            }))
            .collect::<Vec<_>>());
        let mut row = ParliamentDossierRow {
            uid,
            aliases,
            title: lead.title.clone(),
            kind: lead.kind.clone(),
            state,
            opened: opened.and_then(chrono_date),
            closed: closed.and_then(chrono_date),
            law_text_uid: None,
            source: source.to_string(),
            procedure,
            content_checksum: 0,
        };
        row.content_checksum = xxhash_rust::xxh3::xxh3_64(
            format!(
                "{:?}{:?}{}{}{}{:?}{:?}{}{}",
                row.aliases,
                law,
                row.title,
                row.kind,
                row.state,
                row.opened,
                row.closed,
                row.source,
                row.procedure
            )
            .as_bytes(),
        );
        out.push(MergedDossier {
            row,
            law,
            known,
            absorbed,
        });
    }
    out.sort_by(|a, b| a.row.uid.cmp(&b.row.uid));
    out
}

/// Every document under its chamber's id, a Sénat one the Assemblée names taking that uid as an alias,
/// and an adopted text's `TAP` edition folded into its `BTA` one; the `TAP` uids folded.
fn merge_documents(
    read: &Read,
    dossier: &HashMap<&str, &str>,
) -> (Vec<ParliamentDocumentRow>, usize, Vec<String>) {
    let uids: HashSet<&str> = read
        .an_documents
        .iter()
        .map(|d| d.ids[0].as_str())
        .collect();
    let mut editions: HashMap<String, Vec<String>> = HashMap::new();
    for d in &read.an_documents {
        let uid = &d.ids[0];
        let bta = uid.replacen("TAP", "BTA", 1);
        if bta != *uid && uids.contains(bta.as_str()) {
            editions.entry(bta).or_default().push(uid.clone());
        }
    }
    let folded: BTreeSet<String> = editions.values().flatten().cloned().collect();
    let mut senat_keys: HashMap<(Chamber, String, bool, u32), Vec<usize>> = HashMap::new();
    for (i, d) in read.senat_documents.iter().enumerate() {
        if d.chamber == Chamber::Senat {
            if let Some(key) = numbering(d) {
                senat_keys.entry(key).or_default().push(i);
            }
        }
    }
    let mut aliases: HashMap<usize, Vec<String>> = HashMap::new();
    let mut unmatched = 0;
    let mut documents = Vec::new();
    for d in &read.an_documents {
        if d.chamber == Chamber::Senat {
            match numbering(d).and_then(|k| senat_keys.get(&k)) {
                Some(hits) if hits.len() == 1 => {
                    aliases.entry(hits[0]).or_default().push(d.ids[0].clone());
                }
                _ => unmatched += 1,
            }
            continue;
        }
        if folded.contains(&d.ids[0]) {
            continue;
        }
        let extra = editions.get(&d.ids[0]).map_or(&[][..], Vec::as_slice);
        documents.push(row(d, extra, "an", dossier));
    }
    for (i, d) in read.senat_documents.iter().enumerate() {
        let extra = aliases.get(&i).map_or(&[][..], Vec::as_slice);
        documents.push(row(d, extra, "senat", dossier));
    }
    let mut seen = HashSet::new();
    documents.retain(|d| seen.insert(d.uid.clone()));
    (documents, unmatched, folded.into_iter().collect())
}

fn row(
    d: &Document,
    extra: &[String],
    source: &str,
    dossier: &HashMap<&str, &str>,
) -> ParliamentDocumentRow {
    let mut aliases: Vec<String> = d.ids[1..].iter().chain(extra).cloned().collect();
    aliases.sort();
    aliases.dedup();
    let authors = json!(d
        .authors
        .iter()
        .map(|a| json!({"name": a.name, "actor": a.actor, "quality": a.quality, "organ": a.organ}))
        .collect::<Vec<_>>());
    let dossier_uid = d
        .dossier
        .as_deref()
        .and_then(|id| dossier.get(id))
        .map(|u| u.to_string());
    let checksum =
        xxhash_rust::xxh3::xxh3_64(format!("{d:?}{aliases:?}{dossier_uid:?}").as_bytes());
    ParliamentDocumentRow {
        uid: d.ids[0].clone(),
        aliases,
        chamber: chamber_label(d.chamber).to_string(),
        kind: d.kind.clone(),
        legislature: d.legislature.map(|l| l as i16),
        session: d.session.clone(),
        number: d.number.clone(),
        title: d.title.clone(),
        analysis: None,
        authors,
        ministry: None,
        dated: d.dated.and_then(chrono_date),
        printings: json!([]),
        url: d.url.clone(),
        dossier_uid,
        fate: d.fate.clone(),
        text_uid: None,
        source: source.to_string(),
        source_uid: d.ids[0].clone(),
        content_checksum: checksum,
    }
}

enum Resolution {
    One(String),
    Disagree(Vec<String>),
    None,
}

/// A dossier's law found in the base by JORFTEXT, NOR, or a number one law alone carries.
struct LawResolver<'a> {
    uids: HashSet<&'a str>,
    by_nor: HashMap<&'a str, &'a str>,
    by_number: HashMap<String, Vec<&'a str>>,
}

impl<'a> LawResolver<'a> {
    /// A rectificatif carries its law's number and title, and gave no dossier.
    fn new(laws: &'a [(String, String, Option<String>)]) -> Self {
        let laws: Vec<_> = laws
            .iter()
            .filter(|(_, title, _)| !title.contains("(rectificatif)"))
            .collect();
        let mut by_number: HashMap<String, Vec<&str>> = HashMap::new();
        for (uid, title, _) in &laws {
            if let Some(c) = LAW_NUMBER.captures(title) {
                by_number.entry(c[1].to_string()).or_default().push(uid);
            }
        }
        Self {
            uids: laws.iter().map(|(u, _, _)| u.as_str()).collect(),
            by_nor: laws
                .iter()
                .filter_map(|(u, _, n)| n.as_deref().map(|n| (n, u.as_str())))
                .collect(),
            by_number,
        }
    }

    fn resolve(&self, law: &Law) -> Resolution {
        let mut found: Vec<&str> = Vec::new();
        if let Some(uid) = law.jorftext.as_deref().filter(|u| self.uids.contains(u)) {
            found.push(uid);
        }
        if let Some(uid) = law.nor.as_deref().and_then(|n| self.by_nor.get(n)) {
            found.push(uid);
        }
        if let Some([uid]) = law
            .number
            .as_deref()
            .and_then(|n| self.by_number.get(n))
            .map(Vec::as_slice)
        {
            found.push(uid);
        }
        found.sort_unstable();
        found.dedup();
        match found.as_slice() {
            [] => Resolution::None,
            [one] => Resolution::One(one.to_string()),
            _ => Resolution::Disagree(found.iter().map(|u| u.to_string()).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dossier(ids: &[&str], law: Option<&str>) -> Dossier {
        Dossier {
            ids: ids.iter().map(|i| i.to_string()).collect(),
            title: ids[0].to_string(),
            kind: "pjl".to_string(),
            state: "promulgated".to_string(),
            opened: None,
            closed: None,
            law: law.map(|n| Law {
                number: Some(n.to_string()),
                nor: None,
                jorftext: None,
                signed: None,
            }),
            procedure: Vec::new(),
        }
    }

    /// A procedure each chamber holds under an id the other never names is one dossier when
    /// both name the same law, the base's second row absorbed into the first.
    #[test]
    fn two_chambers_dossiers_of_one_law_are_one_dossier() {
        let read = Read {
            an_dossiers: vec![
                dossier(&["DLR5L15N39206"], Some("2020-365")),
                dossier(&["DLR5L15N39207"], Some("2020-366")),
            ],
            an_documents: Vec::new(),
            senat_dossiers: vec![dossier(&["pjl19-377"], Some("2020-365  "))],
            senat_documents: Vec::new(),
        };
        let known = [
            ("DLR5L15N39206".to_string(), Vec::new(), 1),
            ("pjl19-377".to_string(), Vec::new(), 2),
        ];
        let merged = merge_dossiers(&read, &known);
        let summary: Vec<(&str, &[String], &[String])> = merged
            .iter()
            .map(|d| (d.row.uid.as_str(), &d.row.aliases[..], &d.absorbed[..]))
            .collect();
        assert_eq!(
            summary,
            [
                (
                    "DLR5L15N39206",
                    &["pjl19-377".to_string()][..],
                    &["pjl19-377".to_string()][..]
                ),
                ("DLR5L15N39207", &[][..], &[][..]),
            ]
        );
    }

    /// A row the base fused from two procedures the source now reads apart stays with the one
    /// that names its uid; the other takes its own, and nothing is absorbed.
    #[test]
    fn a_fused_dossier_splits_when_the_source_reads_two_procedures() {
        let read = Read {
            an_dossiers: vec![dossier(&["DLR5L15N36418", "pjl17-324"], Some("2021-1"))],
            an_documents: Vec::new(),
            senat_dossiers: vec![
                dossier(&["pjl17-324"], None),
                dossier(&["pjl14-359"], Some("2016-1087")),
            ],
            senat_documents: Vec::new(),
        };
        let known = [(
            "DLR5L15N36418".to_string(),
            vec!["pjl14-359".to_string(), "pjl17-324".to_string()],
            1,
        )];
        let merged = merge_dossiers(&read, &known);
        let summary: Vec<(&str, &[String], &[String])> = merged
            .iter()
            .map(|d| (d.row.uid.as_str(), &d.row.aliases[..], &d.absorbed[..]))
            .collect();
        assert_eq!(
            summary,
            [
                ("DLR5L15N36418", &["pjl17-324".to_string()][..], &[][..]),
                ("pjl14-359", &[][..], &[][..]),
            ]
        );
        assert_eq!(
            merged.iter().map(|d| d.known).collect::<Vec<_>>(),
            [Some(1), None]
        );
    }

    /// The Sénat's link to a rectificatif and the number both name the law.
    #[test]
    fn a_law_s_rectificatif_resolves_to_the_law() {
        let laws = [
            (
                "JORFTEXT000031044385".to_string(),
                "LOI n° 2015-992 du 17 août 2015 relative à la transition énergétique pour la croissance verte (1)".to_string(),
                Some("DEVX1413992L".to_string()),
            ),
            (
                "JORFTEXT000031183299".to_string(),
                "LOI n° 2015-992 du 17 août 2015 relative à la transition énergétique pour la croissance verte (rectificatif)".to_string(),
                None,
            ),
        ];
        let law = Law {
            number: Some("2015-992".to_string()),
            nor: None,
            jorftext: Some("JORFTEXT000031183299".to_string()),
            signed: None,
        };
        assert!(matches!(
            LawResolver::new(&laws).resolve(&law),
            Resolution::One(uid) if uid == "JORFTEXT000031044385"
        ));
    }
}
