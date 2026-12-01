//! BOFiP-Impôts : doctrine fiscale DGFiP opposable (LPF, art. L. 80 A).
//!
//! Source: the open data dataset **`bofip-vigueur`** (data.economie.gouv.fr,
//! licence ouverte), one record per doctrinal publication **in force**, fields
//! `identifiant_juridique` (`BOI-TVA-DECLA-20-30-20-30`), `serie`/`division`,
//! `titre` (the full breadcrumb), `debut_de_validite`, `contenu_html`. The JSONL
//! export is streamed to disk, then parsed line by line.
//!
//! Le corps HTML porte les **paragraphes numérotés**, l'unité que citent les
//! décisions (« paragraphe n° 130 du BOI-… »), et des intertitres `<h1>`–`<h6>`
//! qui portent le plan. Le parse rend donc un préambule puis la liste des §,
//! chacun avec son `section_path` ; les intertitres sont retirés des textes.
//! Every record is a publication of the bulletin, its news items (`type=Actualité`)
//! included; the `Contenu` records are also its doctrine.
//!
//! Chausse-trappe source : les attributs HTML arrivent avec des guillemets
//! doublés (`class=""paragraphe-western""`, artefact d'échappement CSV côté
//! Opendatasoft) — normalisés avant découpe.

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use chrono::NaiveDate;
use regex::Regex;
use serde::Deserialize;

use crate::downloader::http::get_to_file_retrying;
use crate::error::{Result, SourceError};
use crate::html_strip::strip_html;
use crate::publisher::PacedClient;

/// Export JSONL intégral du dataset (un record par ligne).
const BOFIP_EXPORT_URL: &str =
    "https://data.economie.gouv.fr/api/explore/v2.1/catalog/datasets/bofip-vigueur/exports/jsonl";

const BOFIP_USER_AGENT: &str = "librejustice-ingest/1.0 (+https://librejustice.fr)";

/// Télécharge l'export JSONL `bofip-vigueur` sous `dir` (streamé, RAM
/// ~constante). Toujours re-téléchargé : le dataset est un snapshot vivant
/// (publications en vigueur), pas un fond incrémental — l'idempotence vit dans
/// l'upsert par `content_checksum`.
pub fn fetch_bofip_vigueur(dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let dst = vigueur_export(dir);
    let tmp = dst.with_extension("jsonl.part");
    let client = reqwest::blocking::Client::builder()
        .user_agent(BOFIP_USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(3600))
        .build()?;
    let (status, _, octets) =
        crate::dila::with_stall_watchdog("GET bofip-vigueur", Duration::from_secs(600), || {
            get_to_file_retrying(BOFIP_EXPORT_URL, &tmp, || {
                client.get(BOFIP_EXPORT_URL).send()
            })
        })?;
    if status != 200 {
        return Err(SourceError::Invalid(format!(
            "export bofip-vigueur statut {status}"
        )));
    }
    fs::rename(&tmp, &dst)?;
    tracing::info!(octets, "bofip_vigueur downloaded");
    Ok(dst)
}

/// Where [`fetch_bofip_vigueur`] writes the export under `dir`.
pub fn vigueur_export(dir: &Path) -> PathBuf {
    dir.join("bofip-vigueur.jsonl")
}

/// Record brut du dataset (frontière serde).
#[derive(Debug, Deserialize)]
pub struct BofipRecord {
    #[serde(rename = "type")]
    pub kind: String,
    pub titre: Option<String>,
    pub debut_de_validite: Option<String>,
    pub identifiant_juridique: Option<String>,
    pub permalien: Option<String>,
    pub contenu_html: Option<String>,
}

/// Un paragraphe numéroté (`§ 130`) d'un document BOFiP.
#[derive(Debug, PartialEq, Eq)]
pub struct Paragraph {
    /// Numéro du § tel que publié (« 1 », « 130 »).
    pub num: String,
    pub texte: String,
    /// Intertitres englobants au point du § (du plus large au plus fin,
    /// « I. … » puis « A. … ») — le plan du document, hors texte des §.
    pub section_path: Vec<String>,
}

/// Un document doctrinal BOFiP en vigueur, prêt pour l'ingest.
#[derive(Debug)]
pub struct BofipDoc {
    /// Identifiant juridique = identité (`BOI-TVA-DECLA-20-30-20-30`).
    pub identifiant: String,
    /// Fil d'Ariane complet (« TVA - Régimes d'imposition - … »).
    pub titre: String,
    /// Date ISO de début de validité de la version en vigueur.
    pub debut_de_validite: String,
    /// URL officielle versionnée (`bofip.impots.gouv.fr/bofip/…-PGP.html/…`) —
    /// non dérivable de l'identifiant (numéro PGP opaque), donc portée en source.
    pub permalien: Option<String>,
    /// Texte avant le premier § numéroté (introduction non citable).
    pub preambule: Option<String>,
    pub paragraphs: Vec<Paragraph>,
    /// The whole page as text, for its publication.
    pub body: String,
}

/// A record of the export: a doctrinal document, or a news item announcing a
/// change of doctrine (`ACTU-2026-00169`), which is a publication alone.
#[derive(Debug)]
pub enum BofipItem {
    Doc(BofipDoc),
    News(BofipNews),
}

#[derive(Debug)]
pub struct BofipNews {
    pub identifiant: String,
    pub titre: String,
    pub date: String,
    pub permalien: Option<String>,
    pub body: String,
}

/// The lines of the export to read: one per identifier. The export repeats 23
/// identifiers on 30/11/2026, sometimes over two different documents; the record valid
/// from the latest date is the one in force, the longer page breaking a tie. A line
/// without an identifier is kept, for its parse to fail.
pub fn current_lines(path: &Path) -> Result<Vec<bool>> {
    let mut keys: Vec<Option<(String, String, usize)>> = Vec::new();
    for line in BufReader::new(fs::File::open(path)?).lines() {
        let line = line?;
        let rec: Option<BofipRecord> = serde_json::from_str(&line).ok();
        keys.push(rec.and_then(|r| {
            Some((
                r.identifiant_juridique?,
                r.debut_de_validite.unwrap_or_default(),
                r.contenu_html.map_or(0, |h| h.len()),
            ))
        }));
    }
    Ok(latest_per_identifier(&keys))
}

fn latest_per_identifier(keys: &[Option<(String, String, usize)>]) -> Vec<bool> {
    let mut best: HashMap<&str, usize> = HashMap::new();
    for (i, key) in keys.iter().enumerate() {
        let Some((id, date, len)) = key else { continue };
        best.entry(id)
            .and_modify(|b| {
                let (_, bdate, blen) = keys[*b].as_ref().expect("a kept line has its key");
                if (date, len) > (bdate, blen) {
                    *b = i;
                }
            })
            .or_insert(i);
    }
    keys.iter()
        .enumerate()
        .map(|(i, key)| key.as_ref().is_none_or(|(id, _, _)| best[id.as_str()] == i))
        .collect()
}

/// Parse une ligne JSONL de l'export. Champ d'identité manquant ou type inconnu =
/// erreur franche.
pub fn parse_bofip_record(line: &str) -> Result<BofipItem> {
    let rec: BofipRecord = serde_json::from_str(line)
        .map_err(|e| SourceError::Invalid(format!("record bofip illisible: {e}")))?;
    let identifiant = rec.identifiant_juridique.ok_or_else(|| {
        SourceError::Invalid(format!("record bofip {} sans identifiant", rec.kind))
    })?;
    let titre = rec
        .titre
        .ok_or_else(|| SourceError::Invalid(format!("bofip {identifiant}: titre absent")))?;
    let debut = rec.debut_de_validite.ok_or_else(|| {
        SourceError::Invalid(format!("bofip {identifiant}: debut_de_validite absent"))
    })?;
    let html = rec.contenu_html.as_deref().unwrap_or("");
    let body = strip_html(html).trim().to_string();
    match rec.kind.as_str() {
        "Contenu" => {
            let (preambule, paragraphs) = split_paragraphs(html);
            Ok(BofipItem::Doc(BofipDoc {
                identifiant,
                titre,
                debut_de_validite: debut,
                permalien: rec.permalien,
                preambule,
                paragraphs,
                body,
            }))
        }
        "Actualité" => Ok(BofipItem::News(BofipNews {
            identifiant,
            titre,
            date: debut,
            permalien: rec.permalien,
            body,
        })),
        other => Err(SourceError::Invalid(format!(
            "bofip {identifiant}: type {other:?} inconnu"
        ))),
    }
}

/// Découpe le corps HTML en (préambule, §). Deux types de coupes : marqueur de
/// § (`<p class="numero-de-paragraphe-western">N</p>`) et intertitre
/// (`<h1>`–`<h6>`). Le texte entre deux coupes va au § ouvert (au préambule
/// avant le premier) ; les intertitres tiennent la pile de sections courante
/// et sortent des textes. Sans aucun marqueur de §, tout le corps devient le
/// préambule (documents-plans, corps courts).
fn split_paragraphs(html: &str) -> (Option<String>, Vec<Paragraph>) {
    // Guillemets doublés (artefact CSV Opendatasoft) → HTML propre.
    split_numbered(&html.replace("\"\"", "\""), paragraph_marker())
}

fn paragraph_marker() -> &'static Regex {
    static MARKER_RE: OnceLock<Regex> = OnceLock::new();
    MARKER_RE.get_or_init(|| {
        Regex::new(r#"(?is)<p\b[^>]*numero-de-paragraphe-western[^>]*>(.*?)</p>"#)
            .expect("regex marqueur § valide")
    })
}

/// Whether a document's text withdraws all of its comments.
pub fn withdrawn(text: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:commentaires|dispositions)\s+(?:(?:contenus|exprimés|figurant)\s+)?(?:dans|au)\s+(?:le\s+)?(?:présent|ce)\s+(?:BOI|document)[^.]{0,120}?\s(?:sont|ont\s+été)\s+(?:(?:en\s+conséquence|donc|désormais)\s+)?(?:retirés|rapportés|supprimés)|Ils\s+sont\s+(?:(?:donc|en\s+conséquence)\s+)?retirés\s+à\s+compter",
        )
        .expect("withdrawal regex")
    })
    .is_match(text)
}

/// One version of a document on bofip.impots.gouv.fr: the day it applies from, and its page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteVersion {
    pub from: NaiveDate,
    pub url: String,
}

/// The versions a document's page lists under « Versions publiées », oldest first.
pub fn site_versions(page: &str) -> Result<Vec<SiteVersion>> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"<a href="([^"]+)"[^>]*>\s*Version en vigueur du (\d{2}/\d{2}/\d{4})"#)
            .expect("version regex")
    });
    let mut versions = re
        .captures_iter(page)
        .map(|c| {
            let from = NaiveDate::parse_from_str(&c[2], "%d/%m/%Y")
                .map_err(|e| SourceError::Invalid(format!("bofip version {:?}: {e}", &c[2])))?;
            Ok(SiteVersion {
                from,
                url: c[1].replace("%3D", "="),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    versions.sort_by_key(|v| v.from);
    Ok(versions)
}

/// The text and the numbered paragraphs of a document's page on the site, `None` when the page
/// holds no document.
pub fn site_document(page: &str) -> Option<(String, Vec<Paragraph>)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"(?s)<div class="field-{2}name-body">(.*?)<div class="content-permalien""#)
            .expect("document body regex")
    });
    let body = re.captures(page)?.get(1)?.as_str();
    let (_, paragraphs) = split_numbered(body, paragraph_marker());
    Some((strip_html(body).trim().to_string(), paragraphs))
}

/// bofip.impots.gouv.fr through the egress proxy.
pub struct BofipSiteClient {
    paced: PacedClient,
}

impl BofipSiteClient {
    pub fn new(proxy: &str) -> Result<Self> {
        Ok(Self {
            paced: PacedClient::new(proxy, "bofip.impots.gouv.fr")?,
        })
    }

    /// The page, `None` when the site answers 404.
    pub async fn page(&self, url: &str) -> Result<Option<String>> {
        let Some(body) = self.paced.send_found(|| self.paced.http.get(url)).await? else {
            return Ok(None);
        };
        String::from_utf8(body)
            .map(Some)
            .map_err(|e| SourceError::Invalid(format!("{url} is not UTF-8: {e}")))
    }
}

/// The preamble and the numbered paragraphs of a page whose `marker` captures
/// each paragraph's number, its headings `<h1>` to `<h6>` giving their sections.
pub(crate) fn split_numbered(html: &str, re: &Regex) -> (Option<String>, Vec<Paragraph>) {
    static HEADING_RE: OnceLock<Regex> = OnceLock::new();
    let hre = HEADING_RE.get_or_init(|| {
        Regex::new(r#"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]\s*>"#).expect("regex intertitre valide")
    });

    enum Cut {
        Para(String),
        Heading(u8, String),
    }
    let mut cuts: Vec<(usize, usize, Cut)> = re
        .captures_iter(html)
        .filter_map(|c| {
            let m = c.get(0).expect("groupe 0 toujours présent");
            let num: String = strip_html(&c[1]).trim().to_string();
            // Un marqueur vide/non numérique n'ouvre pas de § (bruit de mise en page).
            if num.is_empty() || !num.chars().all(|ch| ch.is_ascii_digit()) {
                return None;
            }
            Some((m.start(), m.end(), Cut::Para(num)))
        })
        .collect();
    cuts.extend(hre.captures_iter(html).filter_map(|c| {
        let m = c.get(0).expect("groupe 0 toujours présent");
        let level: u8 = c[1].parse().expect("niveau h1-h6 à un chiffre");
        let title = strip_html(&c[2]).trim().to_string();
        // Un intertitre vide n'est pas une section (bruit de mise en page).
        (!title.is_empty()).then(|| (m.start(), m.end(), Cut::Heading(level, title)))
    }));
    cuts.sort_by_key(|(start, _, _)| *start);

    let mut stack: Vec<(u8, String)> = Vec::new();
    let mut preambule = String::new();
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    let mut cursor = 0usize;
    let mut push_text = |chunk: &str, paragraphs: &mut Vec<Paragraph>| {
        let text = strip_html(chunk);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let dst = match paragraphs.last_mut() {
            Some(p) => &mut p.texte,
            None => &mut preambule,
        };
        if !dst.is_empty() {
            dst.push('\n');
        }
        dst.push_str(text);
    };
    for (start, end, cut) in cuts {
        push_text(&html[cursor..start], &mut paragraphs);
        cursor = end;
        match cut {
            Cut::Heading(level, title) => {
                while stack.last().is_some_and(|(l, _)| *l >= level) {
                    stack.pop();
                }
                stack.push((level, title));
                // Un § encore vide devant l'intertitre en est le porte-numéro
                // (layout BOFiP : « 20 » étiquette le titre « II. … ») : il
                // adopte la section qu'il ouvre.
                if let Some(p) = paragraphs.last_mut() {
                    if p.texte.is_empty() {
                        p.section_path = stack.iter().map(|(_, t)| t.clone()).collect();
                    }
                }
            }
            Cut::Para(num) => paragraphs.push(Paragraph {
                num,
                texte: String::new(),
                section_path: stack.iter().map(|(_, t)| t.clone()).collect(),
            }),
        }
    }
    push_text(&html[cursor..], &mut paragraphs);

    (non_empty(preambule), paragraphs)
}

fn non_empty(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_preambule_puis_paragraphes() {
        let html = r#"<p class=""paragraphe-western"">Intro du document.</p>
            <h1 id=""x"">I. Section</h1>
            <p class=""numero-de-paragraphe-western"" id=""1_00"">1</p>
            <p class=""paragraphe-western"">Contenu du § 1.</p>
            <p class=""numero-de-paragraphe-western"" id=""10_0"">10</p>
            <p class=""paragraphe-western"">Contenu du § 10, phrase A.</p>
            <p class=""paragraphe-western"">Phrase B.</p>"#;
        let (pre, paras) = split_paragraphs(html);
        assert_eq!(pre.as_deref(), Some("Intro du document."));
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[0].num, "1");
        assert_eq!(paras[0].texte, "Contenu du § 1.");
        assert_eq!(paras[0].section_path, vec!["I. Section"]);
        assert_eq!(paras[1].num, "10");
        assert!(paras[1].texte.contains("phrase A"));
        assert!(paras[1].texte.contains("Phrase B"));
        assert_eq!(paras[1].section_path, vec!["I. Section"]);
    }

    #[test]
    fn intertitres_hierarchie_et_hors_texte() {
        let html = r#"<h1>I. Premier</h1>
            <p class=""numero-de-paragraphe-western"">30</p>
            <p>Fin du § 30.</p>
            <h2>A. Sous-section</h2>
            <p class=""numero-de-paragraphe-western"">40</p>
            <p>Corps du § 40.</p>
            <h1>II. Second</h1>
            <p class=""numero-de-paragraphe-western"">50</p>
            <p>Corps du § 50.</p>"#;
        let (pre, paras) = split_paragraphs(html);
        assert_eq!(pre, None);
        assert_eq!(paras[0].texte, "Fin du § 30.");
        assert_eq!(paras[0].section_path, vec!["I. Premier"]);
        assert_eq!(paras[1].section_path, vec!["I. Premier", "A. Sous-section"]);
        assert_eq!(paras[1].texte, "Corps du § 40.");
        assert_eq!(paras[2].section_path, vec!["II. Second"]);
    }

    #[test]
    fn paragraphe_porte_numero_conserve_et_rattache_a_sa_section() {
        let html = r#"<p class=""numero-de-paragraphe-western"">10</p>
            <p>Corps du § 10.</p>
            <p class=""numero-de-paragraphe-western"">20</p>
            <h1>II. Section ouverte par le § 20</h1>
            <p class=""numero-de-paragraphe-western"">30</p>
            <p>Corps du § 30.</p>"#;
        let (_, paras) = split_paragraphs(html);
        assert_eq!(paras.len(), 3);
        assert_eq!(paras[1].num, "20");
        assert_eq!(paras[1].texte, "");
        assert_eq!(
            paras[1].section_path,
            vec!["II. Section ouverte par le § 20"]
        );
        assert_eq!(
            paras[2].section_path,
            vec!["II. Section ouverte par le § 20"]
        );
    }

    #[test]
    fn corps_sans_marqueur_devient_preambule() {
        let (pre, paras) = split_paragraphs("<p>Plan de la série.</p>");
        assert_eq!(pre.as_deref(), Some("Plan de la série."));
        assert!(paras.is_empty());
    }

    #[test]
    fn an_actualite_is_a_news_item() {
        let line = r#"{"type":"Actualité","titre":"IF - Actualisation des plafonds","debut_de_validite":"2026-11-04","serie":"IF","division":null,"identifiant_juridique":"ACTU-2026-00169","permalien":"https://bofip.impots.gouv.fr/bofip/15227-PGP.html/ACTU-2026-00169","contenu":null,"contenu_html":"<p class=\"\"paragraphe-western\"\">Les exonérations temporaires.</p>"}"#;
        let BofipItem::News(news) = parse_bofip_record(line).unwrap() else {
            panic!("an Actualité parses as a news item");
        };
        assert_eq!(news.identifiant, "ACTU-2026-00169");
        assert_eq!(news.date, "2026-11-04");
        assert_eq!(news.body, "Les exonérations temporaires.");
    }

    #[test]
    fn the_latest_record_of_an_identifier_wins_the_longer_on_a_tie() {
        let key = |id: &str, date: &str, len| Some((id.to_string(), date.to_string(), len));
        let keys = [
            key("BOI-BA-BASE-30-30-20", "2019-06-19", 1428),
            key("BOI-IF-TH-10-50-40", "2020-12-22", 6339),
            None,
            key("BOI-IF-TH-10-50-40", "2020-12-22", 355),
            key("BOI-BA-BASE-30-30-20", "2014-04-17", 719),
            key("ACTU-2026-00169", "2026-11-04", 80),
        ];
        assert_eq!(
            latest_per_identifier(&keys),
            [true, true, true, false, false, true]
        );
    }

    #[test]
    fn a_whole_document_withdrawal_is_told_from_a_paragraph_withdrawn() {
        for whole in [
            "Les commentaires contenus dans le présent BOI sont retirés à compter de la publication du 06/05/2026.",
            "Les commentaires exprimés dans ce document sont en conséquence retirés.",
            "Les dispositions figurant au présent\u{a0}BOI ont été rapportés.",
            "Ils sont donc retirés à compter du 12/03/2025.",
        ] {
            assert!(withdrawn(whole), "{whole}");
        }
        assert!(!withdrawn(
            "Les commentaires figurant au § 130 sont retirés."
        ));
    }

    #[test]
    fn the_site_lists_its_versions_newest_first_read_oldest_first() {
        let page = r#"<label for="doc-1"><a href="https://bofip.impots.gouv.fr/bofip/2035-PGP.html/identifiant%3DBOI-BIC-RICI-10-50-20260506" tabindex="0">Version en vigueur du 06/05/2026 à aujourd&#039;hui</a></label>
            <label for="doc-2"><a href="https://bofip.impots.gouv.fr/bofip/2035-PGP.html/identifiant%3DBOI-BIC-RICI-10-50-20230208" tabindex="0">Version en vigueur du 08/02/2023 au 06/05/2026</a></label>"#;
        let versions = site_versions(page).unwrap();
        assert_eq!(
            versions,
            [
                SiteVersion {
                    from: NaiveDate::from_ymd_opt(2023, 2, 8).unwrap(),
                    url: "https://bofip.impots.gouv.fr/bofip/2035-PGP.html/identifiant=BOI-BIC-RICI-10-50-20230208".to_string(),
                },
                SiteVersion {
                    from: NaiveDate::from_ymd_opt(2026, 5, 6).unwrap(),
                    url: "https://bofip.impots.gouv.fr/bofip/2035-PGP.html/identifiant=BOI-BIC-RICI-10-50-20260506".to_string(),
                },
            ]
        );
    }

    #[test]
    fn a_site_page_gives_its_paragraphs_without_the_permalink() {
        let page = concat!(
            r#"<h1>BIC</h1><div class="field-"#,
            r#"-name-body"><p class="commentaire-de-tableau-western">Actualité liée : 08/02/2023</p>
            <p class="numero-de-paragraphe-western" id="1_1667" name="1_1667">1</p>
            <p class="paragraphe-western">Le crédit d'impôt.</p>
            <h1 id="c">I. Champ d'application</h1>
            <p class="numero-de-paragraphe-western" id="1_00" name="1_00">5</p>
            <p class="paragraphe-western">Les entreprises.</p>
            </div><div class="content-permalien"><label>Permalien du document :</label></div>"#
        );
        let (text, paragraphs) = site_document(page).unwrap();
        assert!(!text.contains("Permalien"));
        assert_eq!(paragraphs.len(), 2);
        assert_eq!(paragraphs[0].texte, "Le crédit d'impôt.");
        assert_eq!(paragraphs[1].num, "5");
        assert_eq!(paragraphs[1].section_path, ["I. Champ d'application"]);
        assert_eq!(site_document("<p>Document non trouvé</p>"), None);
    }

    #[test]
    fn a_page_without_a_serie_is_a_doc() {
        let line = r#"{"type":"Contenu","titre":"Annexes \"Barèmes\"","debut_de_validite":"2012-09-12","serie":null,"division":null,"identifiant_juridique":"BOI-BAREME-000000","permalien":null,"contenu":null,"contenu_html":"<p>Liste des barèmes.</p>"}"#;
        assert!(matches!(
            parse_bofip_record(line).unwrap(),
            BofipItem::Doc(doc) if doc.identifiant == "BOI-BAREME-000000"
        ));
    }
}
