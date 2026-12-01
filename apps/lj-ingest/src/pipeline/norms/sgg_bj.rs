//! Benin's laws and ordinances on the SGG's documenthèque, each scan read by the OCR.

use std::collections::{BTreeMap, HashMap};

use anyhow::{anyhow, Result};
use futures::StreamExt;
use lj_bucket::{key, Bucket};
use lj_parse::{SggBjAct, SggBjDoc, SggBjKind};
use lj_sources::sgg_bj::SggBjClient;
use lj_store::repository::DecisionRepository;
use serde_json::Value;

use super::super::legal_corpus::{load_doc, CorpusArticle, CorpusDoc, CorpusLink};
use super::{refused, Run, Tally};
use crate::ocr::{self, Ocr};

pub(super) const SOURCE: &str = "sgg-bj";
/// Documents read at once, one for each of the three `Ocr` accounts.
const READERS: usize = 3;

/// An act and every document the listings file it under, the latest posted first.
struct Act {
    uid: String,
    act: SggBjAct,
    docs: Vec<SggBjDoc>,
}

enum Read {
    Text {
        text: String,
        pages: usize,
    },
    /// The site serves no PDF for the listed document: a 404, or an empty file.
    Gone,
    /// No answer kept, and no OCR to read it: left to a later run.
    Unread,
}

fn uid(act: &SggBjAct) -> String {
    let number = lj_parse::journal_number_key(&act.number);
    match (act.nature, &act.day) {
        ("CONSTITUTION", Some(day)) => format!("BJ/CONSTITUTION-{}", &day[..4]),
        ("ORDONNANCE", _) => format!("BJ/ORDONNANCE-{number}"),
        _ => format!("BJ/LOI-{number}"),
    }
}

/// A uid as compared across spellings: a two-digit year read in the 1900s, every number without
/// its leading zeros. `BJ/LOI-98-007` and `BJ/LOI-1998-7` are `LOI-1998-7`.
fn compared(uid: &str) -> String {
    let rest = uid.strip_prefix("BJ/").unwrap_or(uid);
    rest.split('-')
        .enumerate()
        .map(|(i, part)| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return part.to_string();
            }
            match (i, part.len()) {
                (1, 2) => format!("19{part}"),
                _ => match part.trim_start_matches('0') {
                    "" => "0".to_string(),
                    bare => bare.to_string(),
                },
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// The act a base text's title names as its own, compared, a lettered or « bis » number none.
fn title_compared(title: &str) -> Option<String> {
    let act = lj_norm::text_identity::act_number(title)?;
    let nature = match act.nature {
        "loi" => "LOI",
        "ordonnance" => "ORDONNANCE",
        _ => return None,
    };
    let folded = lj_fold::fold(title);
    let after = &folded[folded.find(&act.number)? + act.number.len()..];
    let word = after
        .trim_start()
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default();
    if after.starts_with(char::is_alphanumeric) || matches!(word, "bis" | "ter") {
        return None;
    }
    Some(compared(&format!(
        "{nature}-{}",
        act.number.replace('/', "-")
    )))
}

fn checksum(doc: &SggBjDoc) -> u64 {
    xxhash_rust::xxh3::xxh3_64(
        format!(
            "{}|{}|{}|{}|{}",
            doc.id, doc.number, doc.slug, doc.label, doc.summary
        )
        .as_bytes(),
    )
}

/// The listed documents grouped by act, and those whose number gives no year.
fn acts(docs: Vec<SggBjDoc>) -> (Vec<Act>, Vec<SggBjDoc>) {
    let mut by_act: BTreeMap<String, Act> = BTreeMap::new();
    let mut unnumbered = Vec::new();
    for doc in docs {
        let Some(act) = lj_parse::sgg_bj_act(&doc) else {
            unnumbered.push(doc);
            continue;
        };
        let uid = uid(&act);
        let entry = by_act.entry(compared(&uid)).or_insert_with(|| Act {
            uid: uid.clone(),
            act: act.clone(),
            docs: Vec::new(),
        });
        if entry.docs.iter().all(|d| d.id < doc.id) {
            entry.uid = uid;
            entry.act = act;
            entry.docs.insert(0, doc);
        } else {
            entry.docs.push(doc);
        }
    }
    (by_act.into_values().collect(), unnumbered)
}

pub(super) fn article(
    num: String,
    num_key: Option<String>,
    texte: &str,
    path: Option<String>,
) -> CorpusArticle {
    CorpusArticle {
        num,
        num_key,
        texte: Some(lj_core::normalizer::normalize_chars(texte)),
        texte_original: None,
        lang_original: None,
        translation: None,
        nota: None,
        versions: None,
        title_path: path,
    }
}

fn doc(act: &Act, text: &str, known: &HashMap<String, String>) -> CorpusDoc {
    let numbered: Vec<CorpusArticle> = lj_parse::journal_text_articles(text)
        .into_iter()
        .map(|a| article(a.num, None, &a.texte, a.title_path))
        .collect();
    let articles = match numbered.is_empty() {
        true => vec![article(
            String::new(),
            Some("body".to_string()),
            &lj_parse::journal_text_body(text),
            None,
        )],
        false => numbered,
    };
    let links = lj_parse::ejo_effects(&act.act.title)
        .into_iter()
        .map(|e| {
            let number = lj_parse::sgg_bj_number(&e.reference).unwrap_or(e.reference);
            let target = format!(
                "BJ/{}-{}",
                e.nature.code(),
                lj_parse::journal_number_key(&number)
            );
            CorpusLink {
                verb: e.verb.to_string(),
                direction: "outgoing".to_string(),
                target_text_uid: known.get(&compared(&target)).cloned().unwrap_or(target),
                target_label: e.label,
                date: None,
            }
        })
        .filter(|l| l.target_text_uid != act.uid)
        .collect();
    let latest = &act.docs[0];
    CorpusDoc {
        text_uid: act.uid.clone(),
        source: SOURCE.to_string(),
        jurisdiction: "BJ".to_string(),
        title: act.act.title.clone(),
        title_key: lj_parse::anbenin_constitution(&act.act.title),
        nature: act.act.nature.to_string(),
        translation: "officiel".to_string(),
        source_url: Some(SggBjClient::page_url(&latest.slug)),
        source_asof: None,
        source_upstream_url: Some(SggBjClient::download_url(&latest.slug)),
        date_texte: act.act.day.clone(),
        effect_date: act.act.day.clone(),
        detect_abrogation: false,
        num_prefix_agnostic: false,
        articles,
        links,
    }
}

impl Run<'_> {
    /// Reads the acts `uids` names, else those listed anew, the base's and the individual aside.
    pub(super) async fn sgg_bj_lane(
        &self,
        client: &SggBjClient,
        uids: &[String],
        limit: Option<usize>,
    ) -> Tally {
        let mut tally = Tally::default();
        if let Err(e) = self.sgg_bj(client, uids, limit, &mut tally).await {
            tracing::error!(publisher = self.source, error = %e, "SGG documentheque run stopped");
            tally.failed.push("sgg-bj".to_string());
        }
        tally
    }

    fn sgg_bj_visited(&self, doc: &SggBjDoc) -> bool {
        self.visits
            .get(&doc.id.to_string())
            .is_some_and(|v| v.content_checksum == checksum(doc))
    }

    /// The listing pages, newest first, a daily run stopping after a page it wholly visited.
    async fn sgg_bj_listed(&self, client: &SggBjClient, whole: bool) -> Result<Vec<SggBjDoc>> {
        let mut docs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for kind in [SggBjKind::Loi, SggBjKind::Ordonnance] {
            for page in 1.. {
                let read = client.page(kind, page).await?;
                if read.is_empty() {
                    break;
                }
                let known = read.iter().all(|d| self.sgg_bj_visited(d));
                // The listing order is not stable from one page to the next: a document may show on two.
                docs.extend(read.into_iter().filter(|d| seen.insert(d.id)));
                if known && !whole {
                    break;
                }
            }
        }
        Ok(docs)
    }

    async fn sgg_bj_read(
        &self,
        client: &SggBjClient,
        ocr: Option<&Ocr>,
        bucket: &Bucket,
        doc: &SggBjDoc,
    ) -> Result<Read> {
        let file = key::sgg_bj(doc.id);
        let answer = key::ocr(&file);
        if let Some(pages) = ocr::kept::<Vec<Value>>(bucket, &answer).await? {
            return Ok(Read::Text {
                text: lj_parse::clean_ocr_markdown(&ocr::text(&pages)),
                pages: 0,
            });
        }
        let Some(ocr) = ocr.filter(|o| !o.spent()) else {
            return Ok(Read::Unread);
        };
        let pdf = match bucket.get(&file).await? {
            Some(pdf) => pdf.to_vec(),
            None => match client.pdf(&doc.slug).await? {
                Some(pdf) if pdf.starts_with(b"%PDF") => {
                    bucket.put(&file, pdf.clone()).await?;
                    pdf
                }
                _ => return Ok(Read::Gone),
            },
        };
        let reading = ocr
            .document_kept(bucket, &answer, &pdf, &format!("sgg-bj-{}", doc.id))
            .await?;
        Ok(Read::Text {
            text: lj_parse::clean_ocr_markdown(&reading.text()),
            pages: reading.pages.len(),
        })
    }

    async fn sgg_bj(
        &self,
        client: &SggBjClient,
        uids: &[String],
        limit: Option<usize>,
        tally: &mut Tally,
    ) -> Result<()> {
        let whole = !uids.is_empty() || self.relist_before.is_some();
        let (acts, unnumbered) = acts(self.sgg_bj_listed(client, whole).await?);
        let asked: Vec<String> = uids.iter().map(|u| compared(u)).collect();
        let missing: Vec<&String> = uids
            .iter()
            .zip(&asked)
            .filter(|(_, a)| !acts.iter().any(|act| compared(&act.uid) == **a))
            .map(|(u, _)| u)
            .collect();
        if !missing.is_empty() {
            anyhow::bail!("no SGG document is keyed {missing:?}");
        }
        for doc in &unnumbered {
            tracing::warn!(
                publisher = self.source,
                id = doc.id,
                number = doc.number,
                label = doc.label,
                "a document whose number gives no year, not read"
            );
        }
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let held: HashMap<String, String> = repo
            .country_texts("BJ")
            .await?
            .into_iter()
            .flat_map(|t| {
                let titled = title_compared(&t.title).map(|k| (k, t.text_uid.clone()));
                [(compared(&t.text_uid), t.text_uid)]
                    .into_iter()
                    .chain(titled)
            })
            .collect();
        let mut known = held.clone();
        known.extend(acts.iter().map(|a| (compared(&a.uid), a.uid.clone())));
        let visits_of = |act: &Act| -> Vec<(String, u64)> {
            act.docs
                .iter()
                .map(|d| (d.id.to_string(), checksum(d)))
                .collect()
        };
        let mut visited: Vec<(String, u64)> = Vec::new();
        let mut to_read: Vec<&Act> = Vec::new();
        let (mut in_base, mut individual) = (0usize, 0usize);
        for act in &acts {
            if !uids.is_empty() {
                if asked.contains(&compared(&act.uid)) {
                    to_read.push(act);
                }
                continue;
            }
            if act.docs.iter().all(|d| self.sgg_bj_visited(d)) {
                tally.unchanged += 1;
            } else if held.contains_key(&compared(&act.uid)) {
                in_base += 1;
                visited.extend(visits_of(act));
            } else if lj_parse::sgg_bj_individual(&act.act.title) {
                individual += 1;
                visited.extend(visits_of(act));
            } else {
                to_read.push(act);
            }
        }
        if let Some(limit) = limit {
            to_read.truncate(limit);
        }
        tracing::info!(
            publisher = self.source,
            listed = acts.len(),
            unnumbered = unnumbered.len(),
            unchanged = tally.unchanged,
            in_base,
            individual,
            to_read = to_read.len(),
            "SGG documents listed"
        );
        let ocr = match &self.ocr_tenant {
            Some(tenant) => Ocr::tenants_or_warn(&repo, tenant).await?,
            None => None,
        };
        let bucket = crate::config::Settings::from_env()?.bucket()?;
        let mut reads = futures::stream::iter(to_read)
            .map(|act| {
                let (ocr, bucket) = (ocr.as_ref(), &bucket);
                async move {
                    let latest = &act.docs[0];
                    if self.left_for_later(&latest.id.to_string()) {
                        return (act, Ok(Read::Unread));
                    }
                    (act, self.sgg_bj_read(client, ocr, bucket, latest).await)
                }
            })
            .buffer_unordered(READERS);
        let (mut pages_read, mut left) = (0usize, 0usize);
        while let Some((act, read)) = reads.next().await {
            let (text, pages) = match read {
                Ok(Read::Text { text, pages }) => (text, pages),
                Ok(Read::Unread) => {
                    left += 1;
                    continue;
                }
                Ok(Read::Gone) => {
                    tracing::warn!(
                        publisher = self.source,
                        key = act.uid,
                        id = act.docs[0].id,
                        slug = act.docs[0].slug,
                        "the site serves no PDF for a listed document, visited and not written"
                    );
                    visited.extend(visits_of(act));
                    continue;
                }
                Err(e) => {
                    tracing::error!(publisher = self.source, key = act.uid, id = act.docs[0].id, error = %e, "followed text failed");
                    tally.failed.push(act.uid.clone());
                    if refused(&e) {
                        break;
                    }
                    continue;
                }
            };
            tally.listed += 1;
            pages_read += pages;
            let doc = doc(act, &text, &known);
            tracing::info!(
                publisher = self.source,
                key = act.uid,
                id = act.docs[0].id,
                pages,
                articles = doc.articles.len(),
                chars = text.len(),
                title = doc.title,
                "SGG act read"
            );
            if self.dry_run {
                continue;
            }
            match load_doc(
                &repo,
                &doc,
                self.read_on,
                self.source,
                &mut tally.publie_targets,
            )
            .await
            {
                Ok(_) => {
                    tally.written += 1;
                    visited.extend(visits_of(act));
                }
                Err(e) => {
                    tracing::error!(publisher = self.source, key = act.uid, error = %e, "followed text failed");
                    tally.failed.push(act.uid.clone());
                }
            }
            if visited.len() >= 100 {
                repo.put_norm_visits(self.source, &visited)
                    .await
                    .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
                visited.clear();
            }
        }
        drop(reads);
        if !self.dry_run {
            repo.put_norm_visits(self.source, &visited)
                .await
                .map_err(|e| anyhow!("put_norm_visits {}: {e}", self.source))?;
        }
        self.budget_spent(self.jurisdiction, left);
        if let Some(ocr) = &ocr {
            ocr.park_spent(&repo).await?;
        }
        tracing::info!(
            publisher = self.source,
            read = tally.listed,
            pages = pages_read,
            left,
            dry_run = self.dry_run,
            "SGG acts read"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: u64, number: &str, label: &str) -> SggBjDoc {
        SggBjDoc {
            id,
            kind: SggBjKind::Ordonnance,
            number: number.to_string(),
            slug: format!("ordonnance-{number}"),
            label: label.to_string(),
            summary: "portant loi des Finances pour la gestion 2014".to_string(),
        }
    }

    #[test]
    fn spellings_of_one_number_compare_alike() {
        assert_eq!(compared("BJ/LOI-98-007"), "LOI-1998-7");
        assert_eq!(compared("BJ/LOI-1998-7"), "LOI-1998-7");
        assert_eq!(compared("BJ/LOI-2009-22-A"), "LOI-2009-22-A");
        assert_eq!(compared("BJ/CONSTITUTION-1990"), "CONSTITUTION-1990");
        assert_ne!(compared("BJ/ORDONNANCE-73-52"), compared("BJ/LOI-73-52"));
    }

    #[test]
    fn a_title_holds_the_act_it_names_as_its_own() {
        for (title, held) in [
            (
                "Code des personnes et de la famille (Bénin), loi n° 2002-07",
                Some("LOI-2002-7"),
            ),
            (
                "Code de la nationalité béninoise (loi n° 2022-32 du 20 décembre 2022)",
                Some("LOI-2022-32"),
            ),
            (
                "Loi n° 2021-13 du 20 décembre 2021 modifiant la loi n° 2002-07",
                Some("LOI-2021-13"),
            ),
            (
                "Ordonnance n° 73-52 du 26 juillet 1973",
                Some("ORDONNANCE-1973-52"),
            ),
            ("Loi N° 2006-09A du 2 août 2006 portant autorisation", None),
            (
                "Loi N°84-001 Bis du 13 août 1984 portant loi de finances",
                None,
            ),
            ("Décret n° 2015-035 du 29 janvier 2015", None),
        ] {
            assert_eq!(title_compared(title).as_deref(), held, "{title}");
        }
    }

    #[test]
    fn an_act_posted_twice_is_read_once_from_its_latest_document() {
        let (acts, unnumbered) = acts(vec![
            listed(30651, "2014-001", "Ordonnance N° 2014-001 du 02 janv. 2014"),
            listed(31352, "2014-01", "Ordonnance N° 2014-01 du 02 janv. 2014"),
            listed(1, "8", "Ordonnance N° du 19 déc. 1963"),
        ]);
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].uid, "BJ/ORDONNANCE-2014-01");
        assert_eq!(
            acts[0].docs.iter().map(|d| d.id).collect::<Vec<_>>(),
            [31352, 30651]
        );
        assert_eq!(unnumbered.len(), 1);
    }
}
