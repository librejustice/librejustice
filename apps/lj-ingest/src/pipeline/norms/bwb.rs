//! The Netherlands' regelingen and treaties from the BWB: each consolidated state its manifest
//! names is a state of the text, the regelingen in force read before those that ended.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use lj_norm::text_aliases;
use lj_norm::text_aliases::TextAlias;
use lj_parse::{BwbListed, BwbState, BwbTreatyText, ConsolidatedArticle};
use lj_sources::bwb::BwbClient;
use lj_sources::eu_agreements::Agreement;
use lj_store::repository::{
    ArticleLanguageWrite, DecisionRepository, StoredArticleVersion, TreatyRecord,
};

use super::super::legal_corpus::{load_articles, load_doc, CorpusArticle, CorpusDoc};
use super::treaties::{self, BwbRecords};
use super::{article_versions, refused, stored_state, Run, Tally, Target};

pub(super) const SOURCE: &str = "bwb";
/// A run reads at most this much of one regeling's XML, newest state first: the Algemene wet
/// bestuursrecht's 187 states weigh about 0.8 GB.
const BUDGET_BYTES: usize = 1 << 30;

/// A file a dry run kept stands for KOOP's this long.
const KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(7 * 86_400);

/// Where a file a dry run fetched waits for the run that writes: the manifest and the WTI's head
/// under the regeling's id, a state under its own file name.
fn kept(cache: &Path, name: &str) -> PathBuf {
    cache.join(SOURCE).join(format!("{name}.zst"))
}

fn manifest_name(id: &str) -> String {
    format!("{id}.manifest.xml")
}

fn wti_name(id: &str) -> String {
    format!("{id}.wti")
}

fn state_name(state: &BwbState) -> &str {
    state.path.rsplit('/').next().unwrap_or(&state.path)
}

fn checksum(s: &str) -> u64 {
    xxhash_rust::xxh3::xxh3_64(s.as_bytes())
}

/// The visit of a regeling whose manifest showed it ended before any of its states was read.
fn ended_item(id: &str) -> String {
    format!("{id}#ended")
}

/// The visit of a regeling the sitemap lists and KOOP serves no manifest for.
fn absent_item(id: &str) -> String {
    format!("{id}#absent")
}

/// The visit of a regeling's abbreviations, read once from its WTI.
fn names_item(id: &str) -> String {
    format!("{id}#wti")
}

/// The language a treaty's versions are cut in: its authentic French, else its authentic Dutch,
/// else its first authentic text, else its first.
fn texte_language(texts: &[BwbTreatyText]) -> Option<String> {
    let authentic = |l: &str| texts.iter().find(|x| x.authentic && x.language == l);
    authentic("fr")
        .or_else(|| authentic("nl"))
        .or_else(|| texts.iter().find(|x| x.authentic))
        .or(texts.first())
        .map(|x| x.language.clone())
        .filter(|l| !l.is_empty())
}

/// Each other language of the newest state hung on the version in force of the article of the
/// same number: an authentic text `authentic`, the Dutch translation `official`.
async fn hang_languages(
    repo: &DecisionRepository<'_>,
    uid: &str,
    language: &str,
    texts: &[BwbTreatyText],
) -> Result<()> {
    repo.set_texte_language(uid, language)
        .await
        .map_err(|e| anyhow!("set_texte_language {uid}: {e}"))?;
    let versions = repo
        .article_version_ends(uid)
        .await
        .map_err(|e| anyhow!("article_version_ends {uid}: {e}"))?;
    let mut hung: Vec<&str> = vec![language];
    for text in texts {
        if text.language.is_empty() || hung.contains(&text.language.as_str()) {
            continue;
        }
        hung.push(&text.language);
        let by_num: HashMap<&str, &ConsolidatedArticle> =
            text.articles.iter().map(|a| (a.num.as_str(), a)).collect();
        let rows: Vec<ArticleLanguageWrite> = versions
            .iter()
            .filter(|(_, _, date_fin)| date_fin.is_none())
            .filter_map(|(id, num, _)| {
                let a = by_num.get(num.as_str())?;
                Some(ArticleLanguageWrite {
                    article_id: *id,
                    text_status: if text.authentic {
                        "authentic"
                    } else {
                        "official"
                    }
                    .to_string(),
                    texte: lj_core::normalizer::normalize_chars(&a.texte),
                    title_path: a.title_path.clone(),
                    content_checksum: i64::from_ne_bytes(checksum(&a.texte).to_ne_bytes()),
                })
            })
            .collect();
        let written = repo
            .replace_language_texts(uid, &text.language, &rows)
            .await
            .map_err(|e| anyhow!("replace_language_texts {uid} {}: {e}", text.language))?;
        tracing::info!(
            publisher = SOURCE,
            text_uid = uid,
            language = text.language,
            given = text.articles.len(),
            hung = rows.len(),
            written,
            "treaty's text in another language hung"
        );
    }
    Ok(())
}

/// A regeling's states, and the day a treaty was concluded.
struct Manifest {
    states: Vec<BwbState>,
    concluded: Option<NaiveDate>,
}

fn ended(states: &[BwbState], today: NaiveDate) -> bool {
    states
        .last()
        .and_then(|s| s.until.as_deref())
        .is_some_and(|until| until < today.to_string().as_str())
}

/// The regelingen the sitemap lists, or its treaties with the record each named in an earlier run,
/// those whose manifest a dry run kept first, the latest changed first.
pub(super) fn targets(
    mut listed: Vec<BwbListed>,
    cache: &Path,
    selected: &dyn Fn(&str) -> bool,
    claims: Option<&HashMap<String, &str>>,
) -> Vec<Target> {
    let prefix = if claims.is_some() { "BWBV" } else { "BWBR" };
    listed.retain(|l| l.id.starts_with(prefix) && selected(&l.id));
    listed.sort_by_cached_key(|l| {
        (
            !kept(cache, &manifest_name(&l.id)).exists(),
            std::cmp::Reverse(l.lastmod.clone()),
            l.id.clone(),
        )
    });
    listed
        .into_iter()
        .map(|l| Target {
            url: BwbClient::page_url(&l.id),
            text_uid: match claims {
                Some(claims) => claims
                    .get(l.id.as_str())
                    .map_or_else(|| format!("INTL/{}", l.id), |uid| uid.to_string()),
                None => format!("NL/{}", l.id),
            },
            title: String::new(),
            title_key: None,
            nature: String::new(),
            current: Some(checksum(&l.lastmod)),
            justel: None,
            aliases: Vec::new(),
            key: l.id,
        })
        .collect()
}

fn nature(soort: &str, title: &str) -> &'static str {
    let soort = soort.to_lowercase();
    if title == "Grondwet" || title.starts_with("Statuut voor het Koninkrijk") {
        "CONSTITUTION"
    } else if title.starts_with("Burgerlijk Wetboek") || title.starts_with("Wetboek ") {
        "CODE"
    } else if soort.contains("verdrag") {
        "TRAITE"
    } else if soort.contains("amvb") || soort.starts_with("kb") {
        "DECRET"
    } else if soort.starts_with("wet") || soort.starts_with("rijkswet") {
        "LOI"
    } else if soort.starts_with("ministeriele-regeling") {
        "ARRETE"
    } else if soort.starts_with("zbo") || soort.starts_with("pbo") || soort.contains("reglement") {
        "REGLEMENT"
    } else if soort.contains("beleidsregel") || soort.contains("circulaire") {
        "CIRCULAIRE"
    } else {
        "ACTE"
    }
}

/// An article's first version opens on the day its wording came into force rather than on the
/// oldest state's, as the state that read it or the base says.
fn open_first_versions(
    articles: &mut [CorpusArticle],
    oldest: NaiveDate,
    since: Option<&HashMap<String, String>>,
    stored: &[StoredArticleVersion],
) {
    let mut earliest: HashMap<&str, NaiveDate> = HashMap::new();
    for v in stored {
        let day = earliest.entry(v.num.as_str()).or_insert(v.date_debut);
        *day = (*day).min(v.date_debut);
    }
    let oldest_day = oldest.to_string();
    for a in articles {
        let Some(first) = a.versions.as_mut().and_then(|v| v.first_mut()) else {
            continue;
        };
        if first.date_debut.as_deref() != Some(oldest_day.as_str()) {
            continue;
        }
        let read = since
            .and_then(|s| s.get(&a.num))
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
        let start = [read, earliest.get(a.num.as_str()).copied()]
            .into_iter()
            .flatten()
            .filter(|d| *d < oldest)
            .min();
        if let Some(day) = start {
            first.date_debut = Some(day.to_string());
        }
    }
}

impl Run<'_> {
    /// The regelingen whose sitemap day moved since their visit, in force first: one that ended
    /// and was never read waits for the end of the run, marked so the next run needs no manifest.
    /// A dry run fetches only the regelingen never read, so no kept manifest predates a change.
    pub(super) async fn bwb_lane(
        &self,
        client: &BwbClient,
        targets: &[Target],
        records: Option<(&[TreatyRecord], &[Agreement])>,
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        let mut matcher = records.map(|(records, dutch)| BwbRecords::new(records, dutch));
        let mut later: Vec<(&Target, Option<Manifest>)> = Vec::new();
        let mut left = 0usize;
        for t in targets {
            if limit.is_some_and(|l| tally.listed >= l) {
                break;
            }
            if self
                .visits
                .get(&t.key)
                .is_some_and(|v| Some(v.content_checksum) == t.current)
            {
                tally.unchanged += 1;
                if !self
                    .bwb_names_once(client, t, &t.text_uid, &mut tally)
                    .await
                {
                    return tally;
                }
                continue;
            }
            let never_read = !self.visits.contains_key(&t.key);
            if never_read
                && self
                    .visits
                    .get(&ended_item(&t.key))
                    .is_some_and(|v| Some(v.content_checksum) == t.current)
            {
                later.push((t, None));
                continue;
            }
            if never_read
                && self
                    .visits
                    .get(&absent_item(&t.key))
                    .is_some_and(|v| Some(v.content_checksum) == t.current)
            {
                tally.unchanged += 1;
                continue;
            }
            if self.left_for_later(&t.key) {
                left += 1;
                continue;
            }
            if self.dry_run && (!never_read || self.bwb_manifest_kept(&t.key)) {
                tally.unchanged += 1;
                continue;
            }
            tally.listed += 1;
            let manifest = match self.bwb_states(client, &t.key).await {
                Ok(Some(manifest)) => manifest,
                Ok(None) => {
                    tracing::warn!(
                        publisher = SOURCE,
                        key = t.key,
                        "KOOP serves no manifest, the regeling waits for its sitemap day to move"
                    );
                    if let Err(e) = self.mark(t, absent_item(&t.key)).await {
                        tracing::error!(publisher = SOURCE, key = t.key, error = %e, "absent mark not written");
                    }
                    continue;
                }
                Err(e) => {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "manifest failed");
                    tally.failed.push(t.key.clone());
                    if refused(&e) {
                        return tally;
                    }
                    continue;
                }
            };
            if never_read && ended(&manifest.states, self.read_on) {
                if let Err(e) = self.mark(t, ended_item(&t.key)).await {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "ended mark not written");
                }
                later.push((t, Some(manifest)));
                continue;
            }
            match self
                .bwb_text(client, t, manifest, matcher.as_mut(), &mut tally)
                .await
            {
                Ok(uid) => {
                    if !self.bwb_names_once(client, t, &uid, &mut tally).await {
                        return tally;
                    }
                }
                Err(e) => {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "regeling failed");
                    tally.failed.push(t.key.clone());
                    if refused(&e) {
                        return tally;
                    }
                }
            }
        }
        tracing::info!(
            publisher = SOURCE,
            ended = later.len(),
            "regelingen in force read, those that ended follow"
        );
        for (t, manifest) in later {
            if limit.is_some_and(|l| tally.listed >= l) {
                break;
            }
            if self.left_for_later(&t.key) {
                left += 1;
                continue;
            }
            if manifest.is_none() && self.dry_run && self.bwb_manifest_kept(&t.key) {
                tally.unchanged += 1;
                continue;
            }
            let read = async {
                let manifest = match manifest {
                    Some(manifest) => manifest,
                    None => {
                        tally.listed += 1;
                        self.bwb_states(client, &t.key)
                            .await?
                            .ok_or_else(|| anyhow!("KOOP no longer serves its manifest"))?
                    }
                };
                self.bwb_text(client, t, manifest, matcher.as_mut(), &mut tally)
                    .await
            };
            match read.await {
                Ok(uid) => {
                    if !self.bwb_names_once(client, t, &uid, &mut tally).await {
                        break;
                    }
                }
                Err(e) => {
                    tracing::error!(publisher = SOURCE, key = t.key, error = %e, "regeling failed");
                    tally.failed.push(t.key.clone());
                    if refused(&e) {
                        break;
                    }
                }
            }
        }
        self.budget_spent(SOURCE, left);
        tally
    }

    /// Reads the regeling's abbreviations unless a visit did, written to `uid`; false once the
    /// publisher refuses.
    async fn bwb_names_once(
        &self,
        client: &BwbClient,
        t: &Target,
        uid: &str,
        tally: &mut Tally,
    ) -> bool {
        if self.visits.contains_key(&names_item(&t.key)) {
            return true;
        }
        match self.bwb_names(client, t, uid).await {
            Ok(()) => true,
            Err(e) => {
                tracing::error!(publisher = SOURCE, key = t.key, error = %e, "abbreviations failed");
                tally.failed.push(names_item(&t.key));
                !refused(&e)
            }
        }
    }

    /// A treaty's names join those of the record it is, a regeling's replace its own.
    async fn bwb_names(&self, client: &BwbClient, t: &Target, uid: &str) -> Result<()> {
        let head = self
            .bwb_file(&wti_name(&t.key), client.wti_head(&t.key))
            .await?;
        let names = lj_parse::bwb_abbreviations(&String::from_utf8_lossy(&head))
            .map_err(|e| anyhow!("{}: {e}", BwbClient::wti_url(&t.key)))?;
        if self.dry_run {
            return Ok(());
        }
        let named: Vec<TextAlias> = names
            .iter()
            .map(|n| TextAlias::abbreviation("nl", n))
            .collect();
        let all = [text_aliases::of(uid), t.aliases.clone(), named].concat();
        let rows: Vec<(&str, &TextAlias)> = all.iter().map(|a| (uid, a)).collect();
        let replaced: &[&str] = if t.key.starts_with("BWBV") {
            &[]
        } else {
            &[uid]
        };
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        repo.put_text_aliases(replaced, &rows)
            .await
            .map_err(|e| anyhow!("put_text_aliases {uid}: {e}"))?;
        repo.put_norm_visits(SOURCE, &[(names_item(&t.key), checksum(&names.join("\n")))])
            .await
            .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))
    }

    /// Folds a treaty's own record into the record the base holds for it, its slug kept as a
    /// redirect.
    async fn bwb_fold_own(&self, own: &str, into: &str) -> Result<()> {
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let folded = DecisionRepository::new(&conn)
            .collapse_legal_text(own, into)
            .await
            .map_err(|e| anyhow!("collapse_legal_text {own} into {into}: {e}"))?;
        tracing::warn!(
            publisher = SOURCE,
            text_uid = own,
            into,
            articles = folded.map_or(0, |f| f.articles),
            "treaty's own record folded into the record it takes"
        );
        Ok(())
    }

    /// Whether a dry run kept the regeling's manifest under [`KEPT_FOR`] ago.
    fn bwb_manifest_kept(&self, id: &str) -> bool {
        std::fs::metadata(kept(&self.cache, &manifest_name(id)))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < KEPT_FOR))
    }

    /// The regeling's states, `None` when KOOP serves no manifest for it.
    async fn bwb_states(&self, client: &BwbClient, id: &str) -> Result<Option<Manifest>> {
        let name = manifest_name(id);
        let xml = match self.take_kept(&name)? {
            Some(xml) => xml,
            None => {
                let Some(xml) = client.manifest(id).await? else {
                    return Ok(None);
                };
                self.keep(&name, &xml)?;
                xml
            }
        };
        let read = std::str::from_utf8(&xml)
            .map_err(|e| e.to_string())
            .and_then(|xml| Ok((lj_parse::bwb_manifest(xml)?, lj_parse::bwb_concluded(xml)?)))
            .map_err(|e| anyhow!("{}: {e}", BwbClient::manifest_url(id)))?;
        Ok(Some(Manifest {
            states: read.0,
            concluded: read
                .1
                .and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()),
        }))
    }

    /// The file a dry run kept under [`KEPT_FOR`] ago, read once, else KOOP's; a dry run keeps
    /// what it fetches.
    async fn bwb_file(
        &self,
        name: &str,
        fetch: impl Future<Output = lj_sources::error::Result<Vec<u8>>>,
    ) -> Result<Vec<u8>> {
        if let Some(file) = self.take_kept(name)? {
            return Ok(file);
        }
        let file = fetch.await?;
        self.keep(name, &file)?;
        Ok(file)
    }

    /// The file a dry run kept under [`KEPT_FOR`] ago; a run that writes takes it once.
    fn take_kept(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let path = kept(&self.cache, name);
        let Ok(meta) = std::fs::metadata(&path) else {
            return Ok(None);
        };
        let fresh = meta.modified()?.elapsed().is_ok_and(|age| age < KEPT_FOR);
        let file = fresh
            .then(|| zstd::decode_all(std::fs::File::open(&path)?))
            .transpose()?;
        if !self.dry_run || !fresh {
            std::fs::remove_file(&path)?;
        }
        Ok(file)
    }

    fn keep(&self, name: &str, file: &[u8]) -> Result<()> {
        if !self.dry_run {
            return Ok(());
        }
        let path = kept(&self.cache, name);
        std::fs::create_dir_all(path.parent().expect("a kept file has a folder"))?;
        let partial = path.with_extension("partial");
        std::fs::write(&partial, zstd::encode_all(file, 3)?)?;
        std::fs::rename(&partial, &path)?;
        Ok(())
    }

    async fn mark(&self, t: &Target, item: String) -> Result<()> {
        let Some(current) = t.current.filter(|_| !self.dry_run) else {
            return Ok(());
        };
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        DecisionRepository::new(&conn)
            .put_norm_visits(SOURCE, &[(item, current)])
            .await
            .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))
    }

    /// The states no visit read, newest first within [`BUDGET_BYTES`], the newest whenever any is,
    /// written to the uid it returns: a treaty's first read, to the record `matcher` finds.
    async fn bwb_text(
        &self,
        client: &BwbClient,
        t: &Target,
        manifest: Manifest,
        matcher: Option<&mut BwbRecords<'_>>,
        tally: &mut Tally,
    ) -> Result<String> {
        let states = manifest.states;
        let treaty = t.key.starts_with("BWBV");
        let tokens: Vec<(String, u64)> = states
            .iter()
            .map(|s| {
                let token = format!("{}{:?}", s.hash, s.until);
                (format!("{}@{}", t.key, s.applies_from), checksum(&token))
            })
            .collect();
        let due: Vec<bool> = tokens
            .iter()
            .map(|(item, token)| {
                self.visits
                    .get(item)
                    .is_none_or(|v| v.content_checksum != *token)
            })
            .collect();
        let any_due = due.iter().any(|d| *d);
        let mut kept: Vec<(NaiveDate, Option<Vec<ConsolidatedArticle>>)> = Vec::new();
        let mut read: Vec<(String, u64)> = Vec::new();
        let mut newest = None;
        let mut since: Option<(NaiveDate, HashMap<String, String>)> = None;
        let (mut bytes, mut cut, mut repeated) = (0usize, None, 0usize);
        let mut language = String::new();
        let mut texts: Vec<BwbTreatyText> = Vec::new();
        for (i, s) in states.iter().enumerate().rev() {
            let day = NaiveDate::parse_from_str(&s.applies_from, "%Y-%m-%d")
                .map_err(|e| anyhow!("{} state {:?}: {e}", t.key, s.applies_from))?;
            let wanted = due[i] || (any_due && i + 1 == states.len());
            if !wanted {
                kept.push((day, None));
                continue;
            }
            if bytes >= BUDGET_BYTES {
                cut = Some(s.applies_from.clone());
                break;
            }
            let xml = self
                .bwb_file(state_name(s), client.state(&t.key, s))
                .await?;
            bytes += xml.len();
            let toestand = std::str::from_utf8(&xml)
                .map_err(|e| e.to_string())
                .and_then(lj_parse::bwb_toestand)
                .map_err(|e| anyhow!("{}: {e}", BwbClient::state_url(&t.key, s)))?;
            let mut articles = if !treaty || toestand.texts.is_empty() {
                if treaty && newest.is_none() {
                    language = "nl".to_string();
                }
                repeated += toestand.repeated.len();
                toestand.articles
            } else {
                if newest.is_none() {
                    language = texte_language(&toestand.texts)
                        .ok_or_else(|| anyhow!("{} names no treaty language", t.key))?;
                    texts = toestand.texts.clone();
                }
                let text = toestand.texts.into_iter().find(|x| x.language == language);
                repeated += text.as_ref().map_or(0, |x| x.repeated.len());
                text.map_or_else(Vec::new, |x| x.articles)
            };
            for a in &mut articles {
                a.texte = lj_core::normalizer::normalize_chars(&a.texte);
            }
            read.push(tokens[i].clone());
            if newest.is_none() {
                newest = Some((toestand.title, toestand.soort, toestand.adopted));
            }
            since = Some((day, toestand.since));
            if articles.is_empty() {
                continue;
            }
            kept.push((day, Some(articles)));
        }
        kept.reverse();
        if let Some(day) = &cut {
            tracing::warn!(
                publisher = SOURCE,
                key = t.key,
                bytes,
                history_from = ?kept.first().map(|k| k.0),
                cut_at = day,
                "regeling past its download budget, its history starts at the earliest state read"
            );
        }
        if let Some(until) = states.last().and_then(|s| s.until.as_deref()) {
            let last = NaiveDate::parse_from_str(until, "%Y-%m-%d")
                .map_err(|e| anyhow!("{} end {until:?}: {e}", t.key))?;
            if let Some(next) = last.succ_opt() {
                kept.push((next, Some(Vec::new())));
            }
        }
        tracing::info!(
            publisher = SOURCE,
            key = t.key,
            states = states.len(),
            read = read.len(),
            repeated,
            mb = bytes / 1_000_000,
            "regeling listed"
        );
        let mut uid = t.text_uid.clone();
        let mut named_only = self.named_only.contains(&uid);
        if let (Some(matcher), Some(day), true) = (
            matcher,
            manifest.concluded,
            uid.starts_with(treaties::BWB_PREFIX),
        ) {
            let titled = |l: &str| {
                texts
                    .iter()
                    .find(|x| {
                        x.language == l
                            && (x.authentic || l == "fr")
                            && !x.title.is_empty()
                            && treaties::names_kind(&x.title, l)
                    })
                    .map(|x| x.title.as_str())
            };
            let dutch: Vec<&str> = newest
                .iter()
                .map(|(title, _, _)| title.as_str())
                .chain(
                    texts
                        .iter()
                        .filter(|x| x.language == "nl" && !x.title.is_empty())
                        .map(|x| x.title.as_str()),
                )
                .collect();
            let held = matcher.holds(&uid);
            if let Some(r) = matcher.record(&uid, day, titled("fr"), titled("en"), &dutch) {
                tracing::info!(
                    publisher = SOURCE,
                    key = t.key,
                    text_uid = r.text_uid,
                    title = r.title,
                    articles = r.articles,
                    "treaty matched"
                );
                if held && !self.dry_run {
                    self.bwb_fold_own(&uid, &r.text_uid).await?;
                }
                uid = r.text_uid.clone();
                named_only = r.articles;
            }
        }
        let dutch = newest.as_ref().map(|(title, _, _)| title.clone());
        let mut visits = read;
        visits.push((t.key.clone(), t.current.unwrap_or_default()));
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let written = kept
            .iter()
            .any(|(_, a)| a.as_ref().is_some_and(|a| !a.is_empty()));
        if let (Some((title, soort, adopted)), true, false) = (newest, written, named_only) {
            let stored = if kept.iter().any(|(_, a)| a.is_none()) {
                repo.stored_article_versions(&uid)
                    .await
                    .map_err(|e| anyhow!("stored_article_versions {uid}: {e}"))?
            } else {
                Vec::new()
            };
            let kept: Vec<(NaiveDate, Vec<ConsolidatedArticle>)> = kept
                .into_iter()
                .map(|(day, arts)| (day, arts.unwrap_or_else(|| stored_state(&stored, day))))
                .collect();
            let mut articles = article_versions(&kept);
            let oldest = kept[0].0;
            let read_since = since
                .as_ref()
                .filter(|(day, _)| *day == oldest)
                .map(|(_, s)| s);
            open_first_versions(&mut articles, oldest, read_since, &stored);
            for a in &mut articles {
                if a.num.is_empty() {
                    a.num_key = Some("body".to_string());
                }
            }
            let versions: usize = articles
                .iter()
                .map(|a| a.versions.as_ref().map_or(0, Vec::len))
                .sum();
            let (title, nature, date_texte) = match treaty {
                false => (title.clone(), nature(&soort, &title).to_string(), adopted),
                true => {
                    let title = texts
                        .iter()
                        .find(|x| {
                            x.language == language
                                && !x.title.is_empty()
                                && treaties::names_kind(&x.title, &language)
                        })
                        .map_or(title, |x| x.title.clone());
                    let nature = treaties::titled_nature(&title, &language);
                    (
                        title,
                        nature,
                        manifest.concluded.map(|d| d.to_string()).or(adopted),
                    )
                }
            };
            tracing::info!(
                publisher = SOURCE,
                key = t.key,
                text_uid = uid,
                title,
                soort,
                language,
                articles = articles.len(),
                versions,
                "regeling rebuilt"
            );
            if self.dry_run {
                return Ok(uid);
            }
            let doc = CorpusDoc {
                text_uid: uid.clone(),
                source: SOURCE.to_string(),
                jurisdiction: self.jurisdiction.to_string(),
                nature,
                title,
                title_key: None,
                translation: "officiel".to_string(),
                source_url: Some(t.url.clone()),
                source_asof: None,
                source_upstream_url: None,
                date_texte,
                effect_date: None,
                detect_abrogation: false,
                num_prefix_agnostic: false,
                articles,
                links: Vec::new(),
            };
            match !treaty || uid.starts_with(treaties::BWB_PREFIX) {
                true => {
                    load_doc(&repo, &doc, self.read_on, SOURCE, &mut tally.publie_targets).await?
                }
                false => load_articles(&repo, &doc, self.read_on).await?,
            }
            match treaty {
                true => hang_languages(&repo, &uid, &language, &texts).await?,
                false => {
                    repo.set_texte_language(&uid, "nl")
                        .await
                        .map_err(|e| anyhow!("set_texte_language {uid}: {e}"))?;
                }
            }
            tally.written += 1;
        }
        if self.dry_run {
            return Ok(uid);
        }
        if treaty {
            let (titles, letterheads): (Vec<&BwbTreatyText>, Vec<&BwbTreatyText>) = texts
                .iter()
                .filter(|x| !x.title.is_empty() && x.language != "nl")
                .partition(|x| treaties::names_kind(&x.title, &x.language));
            let names: Vec<TextAlias> = [TextAlias::number(&t.key)]
                .into_iter()
                .chain(
                    titles
                        .iter()
                        .map(|x| TextAlias::title(&x.language, &x.title)),
                )
                .chain(dutch.map(|d| TextAlias::title("nl", &d)))
                .collect();
            let rows: Vec<(&str, &TextAlias)> = names.iter().map(|a| (uid.as_str(), a)).collect();
            repo.put_text_aliases(&[], &rows)
                .await
                .map_err(|e| anyhow!("put_text_aliases {uid}: {e}"))?;
            let dropped: Vec<(&str, &str, &str)> = letterheads
                .iter()
                .map(|x| (uid.as_str(), x.language.as_str(), x.title.as_str()))
                .collect();
            repo.drop_text_titles(&dropped)
                .await
                .map_err(|e| anyhow!("drop_text_titles {uid}: {e}"))?;
        }
        repo.put_norm_visits(SOURCE, &visits)
            .await
            .map_err(|e| anyhow!("put_norm_visits {SOURCE}: {e}"))?;
        Ok(uid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(from: &str, until: Option<&str>) -> BwbState {
        BwbState {
            applies_from: from.to_string(),
            until: until.map(str::to_string),
            hash: String::new(),
            path: String::new(),
        }
    }

    #[test]
    fn a_regeling_ended_once_its_last_state_closed_before_today() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
        assert!(ended(&[state("2002-01-01", Some("2026-11-18"))], today));
        assert!(!ended(&[state("2002-01-01", Some("2026-11-19"))], today));
        assert!(!ended(&[state("2026-07-01", None)], today));
        assert!(!ended(&[], today));
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn a_first_version_opens_on_the_day_its_wording_came_into_force() {
        let art = |num: &str, texte: &str| ConsolidatedArticle {
            num: num.to_string(),
            title_path: None,
            texte: texte.to_string(),
            nota: None,
        };
        let states = vec![
            (day("2002-04-12"), vec![art("1", "a"), art("2", "b")]),
            (
                day("2005-01-01"),
                vec![art("1", "a"), art("2", "b2"), art("3", "c")],
            ),
        ];
        let since = HashMap::from([
            ("1".to_string(), "1992-01-01".to_string()),
            ("2".to_string(), "2002-04-12".to_string()),
        ]);
        let mut articles = article_versions(&states);
        open_first_versions(&mut articles, day("2002-04-12"), Some(&since), &[]);
        let starts: Vec<(&str, Vec<Option<&str>>)> = articles
            .iter()
            .map(|a| {
                let v = a.versions.as_ref().unwrap();
                (
                    a.num.as_str(),
                    v.iter().map(|v| v.date_debut.as_deref()).collect(),
                )
            })
            .collect();
        assert_eq!(
            starts,
            [
                ("1", vec![Some("1992-01-01")]),
                ("2", vec![Some("2002-04-12"), Some("2005-01-01")]),
                ("3", vec![Some("2005-01-01")]),
            ]
        );
        let stored = [StoredArticleVersion {
            num: "1".to_string(),
            position: Some(0),
            title_path: None,
            nota: None,
            texte: "a".to_string(),
            date_debut: day("1992-01-01"),
            date_fin: None,
        }];
        let mut rebuilt = article_versions(&states);
        open_first_versions(&mut rebuilt, day("2002-04-12"), None, &stored);
        assert_eq!(
            rebuilt[0].versions.as_ref().unwrap()[0]
                .date_debut
                .as_deref(),
            Some("1992-01-01")
        );
    }

    #[test]
    fn a_regeling_s_nature_is_read_from_its_kind_and_title() {
        assert_eq!(nature("wet", "Grondwet"), "CONSTITUTION");
        assert_eq!(nature("wet", "Burgerlijk Wetboek Boek 6"), "CODE");
        assert_eq!(nature("wet", "Wetboek van Strafrecht"), "CODE");
        assert_eq!(nature("wet", "Algemene wet bestuursrecht"), "LOI");
        assert_eq!(nature("AMvB", "Bouwbesluit"), "DECRET");
        assert_eq!(nature("ministeriele-regeling", "Regeling x"), "ARRETE");
        assert_eq!(nature("pbo", "Verordening Bosschap"), "REGLEMENT");
        assert_eq!(nature("beleidsregel", "Terugwerkende kracht"), "CIRCULAIRE");
    }
}
