//! Loader générique de corpus de loi curé → `legal_text` + `legal_article`.
//!
//! Source-agnostique et **pur inséreur** : le dataset arrive sous
//! `<state_dir>/ingest/corpus/`, articles déjà découpés et nettoyés, et `texte`
//! est inséré **VERBATIM**. Les seules dérivations sont des clés calculées à
//! partir des champs fournis (`num_key`, `status`, `instrument_key`).
//!
//! ⛔ Aucun nettoyage ni normalisation de texte ici : glyphes PUA, césures,
//! en-têtes, mojibake, reflux de paragraphes se corrigent chez le producteur du
//! dataset, qui recharge. Seul `lj_core::normalizer::normalize_chars`, invariant
//! et commun à toutes les sources, s'applique en aval.
//!
//! Chaque article du dataset est **mono-version** (`texte` : forme consolidée,
//! `effect_date` = `date_debut` commun) ou **multi-versions** (`versions[]` :
//! historique par article, une ligne `legal_article` par version datée).
//!
//! Le dataset est **autoritaire** pour son texte : on purge ses articles avant
//! rechargement. DB uniquement via le repository `lj-store`.

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;

use lj_store::repository::{
    ArticleLanguageWrite, DecisionRepository, LegalArticleRow, LegalLinkOwner, LegalLinkRow,
    LegalTextRow,
};

use lj_norm::text_aliases::{self, TextAlias};

use crate::config::Settings;

/// Un texte curé : métadonnées `legal_text` + chemin du markdown OCR à segmenter.
#[derive(Deserialize)]
pub(crate) struct CorpusDoc {
    pub(crate) text_uid: String,
    pub(crate) source: String,
    pub(crate) jurisdiction: String,
    pub(crate) title: String,
    /// Clé de liaison des citations (fold du linker sur `title_key`). Absente, elle
    /// est dérivée du `title` par `normalize_instrument`. Override explicite quand la
    /// forme citée par les juridictions (« code civil guinéen ») diffère du `title`
    /// canonique d'affichage.
    #[serde(default)]
    pub(crate) title_key: Option<String>,
    pub(crate) nature: String,
    /// Provenance structurée du `texte` : `officiel` / `non_officiel` /
    /// `automatique`. Défaut `non_officiel`.
    #[serde(default = "default_translation")]
    pub(crate) translation: String,
    #[serde(default)]
    pub(crate) source_url: Option<String>,
    /// Date « as-of » de fraîcheur, ISO `YYYY-MM-DD` : dernière date à laquelle
    /// cette copie reflète le droit en vigueur. Absente ⇒ le loader pose la date du
    /// run.
    #[serde(default)]
    pub(crate) source_asof: Option<String>,
    /// Source secondaire amont : site qu'un agrégateur pointe. Rare.
    #[serde(default)]
    pub(crate) source_upstream_url: Option<String>,
    /// Date du texte (signature/adoption) si connue, ISO `YYYY-MM-DD`.
    #[serde(default)]
    pub(crate) date_texte: Option<String>,
    /// Date d'effet de la forme consolidée (ISO `YYYY-MM-DD`) : `date_debut` des
    /// articles **mono-version** (law-at-date). Absent ⇒ borne ouverte (sentinelle).
    /// Ignoré pour les articles **multi-versions**, chaque version portant sa propre
    /// `date_debut`.
    #[serde(default)]
    pub(crate) effect_date: Option<String>,
    /// Si vrai, le `status` de chaque article est dérivé du corps (`(Abrogé…)`/vide
    /// ⇒ `ABROGE`, sinon `VIGUEUR`) au lieu d'être forcé `VIGUEUR` — pour les formes
    /// consolidées qui annotent leurs articles abrogés. Défaut : `false`.
    #[serde(default)]
    pub(crate) detect_abrogation: bool,
    /// Si vrai, la résolution d'article de ce texte est PRÉFIXE-AGNOSTIQUE : une
    /// citation matche sur le cœur numérique quel que soit le préfixe d'instrument
    /// (codes territoriaux PF/NC cités « L./D./A./nu » alors que l'officiel est
    /// « A./LP. »). À poser SEULEMENT si le n° identifie l'article à lui seul dans ce
    /// code. Défaut : `false`.
    #[serde(default)]
    pub(crate) num_prefix_agnostic: bool,
    /// Articles déjà segmentés par la curation Python. Chaque article est
    /// **mono-version** (`texte`) ou **multi-versions** (`versions[]`, historique daté).
    pub(crate) articles: Vec<CorpusArticle>,
    /// Arêtes de graphe curées (`legal_link`) possédées par CE texte au niveau
    /// texte, en remplacement-par-propriétaire comme les articles. Réservées aux uid
    /// hors fonds DILA, où les arêtes texte-niveau appartiennent aux fonds.
    #[serde(default)]
    pub(crate) links: Vec<CorpusLink>,
}

/// Une arête curée. `direction` vue du texte propriétaire : `outgoing` = il
/// agit (défaut), `incoming` = il subit — un instrument porte son arête `publie`
/// en `incoming` (« publié par le véhicule »), les fonds ne connaissant jamais
/// son uid.
#[derive(Deserialize)]
pub(crate) struct CorpusLink {
    pub(crate) verb: String,
    #[serde(default = "default_link_direction")]
    pub(crate) direction: String,
    pub(crate) target_text_uid: String,
    /// Libellé affichable de la cible (repris tel quel par les consommateurs
    /// quand la cible n'est pas résolue en base).
    pub(crate) target_label: String,
    /// Date de l'acte cible (ISO `YYYY-MM-DD`), si connue.
    #[serde(default)]
    pub(crate) date: Option<String>,
}

/// Défaut de `CorpusLink::direction` (le propriétaire agit).
fn default_link_direction() -> String {
    "outgoing".to_string()
}

/// Un uid appartenant aux fonds DILA : leurs arêtes texte-niveau sont
/// re-livrées par les syncs (remplacement-par-propriétaire), un dataset curé ne
/// doit jamais posséder d'arêtes sur ces uid.
fn is_dila_uid(uid: &str) -> bool {
    ["JORFTEXT", "LEGITEXT", "KALI", "BOI-"]
        .iter()
        .any(|p| uid.starts_with(p))
}

/// Un article fourni en ligne. Forme **mono-version** (`texte` seul) ou
/// **multi-versions** (`versions[]`) — exclusives.
#[derive(Deserialize)]
pub(crate) struct CorpusArticle {
    pub(crate) num: String,
    /// The key of a piece with no number: `body`, a text's whole content when it numbers no article.
    #[serde(default)]
    pub(crate) num_key: Option<String>,
    /// Mono-version : corps consolidé (jafbase, UE, traités non amendés).
    #[serde(default)]
    pub(crate) texte: Option<String>,
    /// Corps dans la langue d'origine, si disponible — mono-version uniquement.
    #[serde(default)]
    pub(crate) texte_original: Option<String>,
    /// Langue de `texte_original` (ISO-639-1, `ar`…).
    #[serde(default)]
    pub(crate) lang_original: Option<String>,
    /// Override de `translation` pour CET article : une curation fusionne parfois
    /// des provenances de traduction hétérogènes dans un seul texte. Absent ⇒ hérite
    /// de `doc.translation`.
    #[serde(default)]
    pub(crate) translation: Option<String>,
    /// Apparat éditorial affiché construit par la curation : jurisprudence et
    /// doctrine extraites du corps des éditions annotées, renvois « voir aussi » vers
    /// les instruments insérés. Inséré tel quel dans `legal_article.nota`.
    #[serde(default)]
    pub(crate) nota: Option<String>,
    /// Multi-versions : historique daté (avenants des traités). Exclusif avec `texte`.
    #[serde(default)]
    pub(crate) versions: Option<Vec<CorpusVersion>>,
    /// Fil d'Ariane des divisions englobantes, segments joints par ` > ` — même
    /// sérialisation que `legal_article.title_path` côté LEGI. Le loader en dérive
    /// aussi les arêtes `legal_toc_edge`. Pour un article multi-versions, le chemin est
    /// celui de la structure COURANTE, chaque version recevant une arête fenêtrée à sa
    /// place.
    #[serde(default)]
    pub(crate) title_path: Option<String>,
}

/// Défaut de `CorpusDoc::translation` (cas jafbase courant : traduction tierce).
fn default_translation() -> String {
    "non_officiel".to_string()
}

/// Une version datée d'un article. `date_fin = None` ⇒ version courante.
///
/// Provenance **par version** : un traité et ses avenants combinent des sources et
/// des dates distinctes. Chaque champ, absent, retombe sur la valeur doc-level.
/// `source` reste un **libellé de diffuseur** (`legifrance`, `jorf`…), jamais une
/// URL ni une catégorie.
#[derive(Deserialize)]
pub(crate) struct CorpusVersion {
    /// Absente ⇒ borne ouverte (version la plus ancienne dont le début n'est pas
    /// connu). Au plus une par article : la PK `(text_uid, num_key, date_debut)` porte
    /// une sentinelle.
    #[serde(default)]
    pub(crate) date_debut: Option<String>,
    #[serde(default)]
    pub(crate) date_fin: Option<String>,
    pub(crate) status: String,
    pub(crate) texte: String,
    #[serde(default)]
    pub(crate) source: Option<String>,
    #[serde(default)]
    pub(crate) source_url: Option<String>,
    /// Fraîcheur « as-of » propre à la version (ISO `YYYY-MM-DD`). Absente ⇒ doc-level.
    #[serde(default)]
    pub(crate) source_asof: Option<String>,
    #[serde(default)]
    pub(crate) source_upstream_url: Option<String>,
}

/// Le corps s'OUVRE-t-il sur une annonce d'abrogation ? (`(Abrogé par …)`,
/// `Article abrogé`, `Abrogé`, `Implicitement abrogé …`.)
///
/// Le participe reste ACCENTUÉ à dessein — « abroge » nu est la forme verbale d'un
/// article EN VIGUEUR qui en abroge un autre, et l'accepter retournerait le statut
/// de son porteur.
fn opens_on_abrogation(texte: &str) -> bool {
    let low = texte.trim_start().to_lowercase();
    let low = ["implicitement ", "tacitement "]
        .iter()
        .find_map(|adv| low.strip_prefix(adv))
        .unwrap_or(&low);
    low.starts_with("abrogé")
        || low.starts_with("article abrogé")
        || low.starts_with("(abrogé")
        || low.starts_with("[abrogé")
}

/// Retire UN préfixe éditorial de tête : une référence d'acte parenthésée que
/// les formes consolidées posent avant le corps (« ( L. du 20 juillet 2018 ) »,
/// « (ancien article 30bis) »). `None` si le corps n'en ouvre pas un.
///
/// Groupe non imbriqué et borné : au-delà, ce n'est plus une référence d'acte mais
/// de la prose parenthésée, qu'on ne saute pas.
fn strip_act_reference(texte: &str) -> Option<&str> {
    const MAX_REF: usize = 80;
    let rest = texte.strip_prefix('(')?;
    let close = rest
        .char_indices()
        .take(MAX_REF)
        .find_map(|(i, c)| match c {
            ')' => Some(Some(i)),
            '(' => Some(None),
            _ => None,
        })??;
    Some(rest[close + 1..].trim_start())
}

/// Statut d'un article d'une forme consolidée : `ABROGE` si le corps n'est que
/// l'annonce de son abrogation, ou vide ; `VIGUEUR` sinon.
///
/// L'annonce est cherchée en tête, puis derrière chaque référence d'acte que la
/// consolidation a posée devant elle. La reconnaissance ne peut qu'AJOUTER
/// `ABROGE` : un corps déjà reconnu en tête n'est jamais rouvert, et un reliquat
/// vide n'en fait pas un.
pub(crate) fn article_status(texte: &str) -> &'static str {
    const MAX_PREFIXES: usize = 4;
    let mut t = texte.trim();
    if t.is_empty() {
        return "ABROGE";
    }
    for _ in 0..MAX_PREFIXES {
        if opens_on_abrogation(t) {
            return "ABROGE";
        }
        match strip_act_reference(t) {
            Some(rest) if !rest.is_empty() => t = rest,
            _ => break,
        }
    }
    "VIGUEUR"
}

fn parse_date(iso: &str) -> Result<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map_err(|e| anyhow!("date {iso:?} invalide: {e}"))
}

/// Date de dernière modification d'un fichier dataset → `NaiveDate` UTC, proxy
/// de fraîcheur « as-of » par défaut.
fn file_mtime_date(path: &std::path::Path) -> Result<chrono::NaiveDate> {
    let mtime = std::fs::metadata(path)
        .with_context(|| format!("metadata {}", path.display()))?
        .modified()
        .with_context(|| format!("mtime {}", path.display()))?;
    Ok(chrono::DateTime::<chrono::Utc>::from(mtime).date_naive())
}

fn dataset_files(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("lecture {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    Ok(files)
}

/// Charge les datasets de `<state_dir>/ingest/corpus/*.json`. `only`
/// (sous-chaîne du nom de fichier) restreint le chargement à un lot curé, sans
/// réasserter tous les datasets déjà en base.
pub async fn load_legal_corpus(only: Option<&str>) -> Result<()> {
    let settings = Settings::from_env()?;
    let dir = settings.legal_corpus_dir();
    let mut files = dataset_files(&dir)?;
    if let Some(pat) = only {
        files.retain(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.contains(pat))
        });
    }
    if files.is_empty() {
        tracing::warn!(dir = %dir.display(), "no legal-corpus dataset (.local empty)");
        return Ok(());
    }

    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);

    // Cibles des arêtes `publie` écrites par ce chargement : candidates au rôle
    //     `vehicule`, classifiées en fin de load.
    let mut publie_targets: std::collections::HashSet<String> = std::collections::HashSet::new();
    for file in &files {
        load_dataset_file(&repo, file, &mut publie_targets).await?;
    }
    run_corpus_finishers(&repo, publie_targets).await
}

/// Charge UN dataset (texte + articles + TOC + arêtes) — corps de boucle du
/// loader, partagé avec `sync-eu-law` qui recharge les seuls datasets régénérés.
/// Accumule les cibles `publie` pour les finisseurs.
pub(crate) async fn load_dataset_file(
    repo: &DecisionRepository<'_>,
    file: &std::path::Path,
    publie_targets: &mut std::collections::HashSet<String>,
) -> Result<()> {
    let raw =
        std::fs::read_to_string(file).with_context(|| format!("lecture {}", file.display()))?;
    let doc: CorpusDoc = serde_json::from_str(&raw)
        .with_context(|| format!("dataset legal-corpus invalide: {}", file.display()))?;
    // A dataset without its read date was read when the file was written.
    let read_on = match doc.source_asof.as_deref() {
        Some(s) => parse_date(s)?,
        None => file_mtime_date(file)?,
    };
    load_doc(
        repo,
        &doc,
        read_on,
        &file.display().to_string(),
        publie_targets,
    )
    .await?;
    let languages: LanguageTexts = serde_json::from_str(&raw)
        .with_context(|| format!("dataset legal-corpus invalide: {}", file.display()))?;
    if let Some(language) = languages.language.as_deref() {
        repo.set_texte_language(&doc.text_uid, language)
            .await
            .map_err(|e| anyhow!("set_texte_language {}: {e}", doc.text_uid))?;
    }
    write_language_texts(repo, &doc.text_uid, &languages.articles).await?;
    write_aliases(repo, &doc.text_uid, &text_aliases::of(&doc.text_uid)).await
}

/// The language of a dataset's `texte`, French unless it names one, and the texts it gives its
/// articles in other languages.
#[derive(Deserialize)]
struct LanguageTexts {
    #[serde(default)]
    language: Option<String>,
    articles: Vec<ArticleTexts>,
}

#[derive(Deserialize)]
struct ArticleTexts {
    num: String,
    #[serde(default)]
    texts: Vec<ArticleText>,
}

#[derive(Deserialize)]
struct ArticleText {
    language: String,
    /// `authentic`, `official`, `translation` or `automatic`.
    text_status: String,
    texte: String,
}

/// Each language's texts hung on the version in force of the article of the same number, a
/// language the dataset gives replacing that language's texts of the whole text.
async fn write_language_texts(
    repo: &DecisionRepository<'_>,
    text_uid: &str,
    articles: &[ArticleTexts],
) -> Result<()> {
    let mut by_language: std::collections::BTreeMap<
        &str,
        std::collections::HashMap<&str, &ArticleText>,
    > = std::collections::BTreeMap::new();
    for a in articles {
        for t in &a.texts {
            by_language
                .entry(t.language.as_str())
                .or_default()
                .insert(a.num.as_str(), t);
        }
    }
    if by_language.is_empty() {
        return Ok(());
    }
    let versions = repo
        .article_version_ends(text_uid)
        .await
        .map_err(|e| anyhow!("article_version_ends {text_uid}: {e}"))?;
    for (language, texts) in by_language {
        let rows: Vec<ArticleLanguageWrite> = versions
            .iter()
            .filter(|(_, _, date_fin)| date_fin.is_none())
            .filter_map(|(id, num, _)| {
                let t = texts.get(num.as_str())?;
                Some(ArticleLanguageWrite {
                    article_id: *id,
                    text_status: t.text_status.clone(),
                    texte: lj_core::normalizer::normalize_chars(&t.texte),
                    title_path: None,
                    content_checksum: i64::from_ne_bytes(
                        xxhash_rust::xxh3::xxh3_64(t.texte.as_bytes()).to_ne_bytes(),
                    ),
                })
            })
            .collect();
        let written = repo
            .replace_language_texts(text_uid, language, &rows)
            .await
            .map_err(|e| anyhow!("replace_language_texts {text_uid} {language}: {e}"))?;
        tracing::info!(
            text_uid,
            language,
            given = texts.len(),
            hung = rows.len(),
            written,
            "legal corpus: texts in another language hung"
        );
    }
    Ok(())
}

/// Writes the hand-written names of texts no sync writes, from lj-norm's `text_aliases.tsv`.
pub async fn write_text_aliases(uids: &[String]) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    for uid in uids {
        let aliases = text_aliases::of(uid);
        if aliases.is_empty() {
            bail!("{uid}: no row in text_aliases.tsv");
        }
        write_aliases(&repo, uid, &aliases).await?;
        tracing::info!(text_uid = %uid, aliases = aliases.len(), "text aliases written");
    }
    Ok(())
}

/// Replaces the names a loaded text is cited by, in one transaction.
pub(crate) async fn write_aliases(
    repo: &DecisionRepository<'_>,
    text_uid: &str,
    aliases: &[TextAlias],
) -> Result<()> {
    repo.conn
        .batch_execute("BEGIN")
        .await
        .map_err(|e| anyhow!("BEGIN aliases {text_uid}: {e}"))?;
    match repo.replace_text_aliases(text_uid, aliases).await {
        Ok(()) => repo
            .conn
            .batch_execute("COMMIT")
            .await
            .map_err(|e| anyhow!("COMMIT aliases {text_uid}: {e}")),
        Err(e) => {
            let _ = repo.conn.batch_execute("ROLLBACK").await;
            Err(anyhow!("replace_text_aliases {text_uid}: {e}"))
        }
    }
}

/// Writes one text authoritatively: its articles and their versions replace the base's, its
/// structure and its text-level links too. `label` names the text's origin in errors and logs.
///
/// One transaction: the text row its upsert locks holds back a concurrent slug pass until every
/// article is written, so the copies of the text the triggers give the articles carry its slug.
pub(crate) async fn load_doc(
    repo: &DecisionRepository<'_>,
    doc: &CorpusDoc,
    read_on: chrono::NaiveDate,
    label: &str,
    publie_targets: &mut std::collections::HashSet<String>,
) -> Result<()> {
    load_docs(repo, &[doc], read_on, label, publie_targets).await
}

/// Writes several texts as [`load_doc`] writes one, in one transaction.
pub(crate) async fn load_docs(
    repo: &DecisionRepository<'_>,
    docs: &[&CorpusDoc],
    read_on: chrono::NaiveDate,
    label: &str,
    publie_targets: &mut std::collections::HashSet<String>,
) -> Result<()> {
    let first = docs.first().map_or("", |d| d.text_uid.as_str());
    repo.conn
        .batch_execute("BEGIN")
        .await
        .map_err(|e| anyhow!("BEGIN {first}: {e}"))?;
    let mut written = Ok(());
    for doc in docs {
        written = write_doc(repo, doc, read_on, label, publie_targets).await;
        if written.is_err() {
            break;
        }
    }
    match written {
        Ok(()) => repo
            .conn
            .batch_execute("COMMIT")
            .await
            .map_err(|e| anyhow!("COMMIT {first}: {e}")),
        Err(e) => {
            let _ = repo.conn.batch_execute("ROLLBACK").await;
            Err(e)
        }
    }
}

async fn write_doc(
    repo: &DecisionRepository<'_>,
    doc: &CorpusDoc,
    read_on: chrono::NaiveDate,
    label: &str,
    publie_targets: &mut std::collections::HashSet<String>,
) -> Result<()> {
    {
        if lj_norm::jurisdictions::from_url_segment(&doc.jurisdiction.to_ascii_lowercase())
            != Some(doc.jurisdiction.as_str())
        {
            bail!("{label}: unknown jurisdiction {:?}", doc.jurisdiction);
        }

        let date_texte = doc.date_texte.as_deref().map(parse_date).transpose()?;
        if date_texte.is_none() {
            tracing::warn!(text_uid = %doc.text_uid, dataset = %label, "dataset without date_texte: the text has no date");
        }
        let trow = LegalTextRow {
            text_uid: doc.text_uid.clone(),
            jurisdiction: doc.jurisdiction.clone(),
            title: doc.title.clone(),
            title_key: doc
                .title_key
                .clone()
                .unwrap_or_else(|| lj_extract::extract::normalize_instrument(&doc.title)),
            nature: doc.nature.clone(),
            last_modified: None,
            date_texte,
            date_publi: None,
            eli: None,
            nor: None,
            instrument_key: None,
            status: None,
        };
        repo.upsert_legal_text(&trow)
            .await
            .map_err(|e| anyhow!("upsert_legal_text {}: {e}", doc.text_uid))?;
        repo.set_legal_text_num_prefix_agnostic(&doc.text_uid, doc.num_prefix_agnostic)
            .await
            .map_err(|e| anyhow!("set num_prefix_agnostic {}: {e}", doc.text_uid))?;

        let (n, deleted, toc_edges) = write_articles(repo, doc, read_on).await?;

        // Arêtes curées : le dataset est autoritaire sur les arêtes texte-niveau de
        // son uid — remplacement-par-propriétaire, un `links` vide purge. Uniquement hors
        // uid DILA : là-bas les arêtes appartiennent aux fonds.
        if is_dila_uid(&doc.text_uid) {
            if !doc.links.is_empty() {
                bail!(
                    "dataset {} : `links[]` interdit sur un uid DILA — les arêtes \
                     texte-niveau y appartiennent aux fonds (ancrer l'instrument \
                     sur un uid propre)",
                    doc.text_uid
                );
            }
        } else {
            write_text_links(repo, &doc.text_uid, &doc.links, publie_targets).await?;
        }

        tracing::info!(
            text_uid = doc.text_uid,
            source = doc.source,
            jurisdiction = doc.jurisdiction,
            articles = n,
            deleted,
            toc_edges,
            "legal corpus loaded"
        );
    }
    Ok(())
}

/// Writes the articles of `doc` and the outline they give, its text row and links untouched, in one
/// transaction: a text another source owns takes the articles of this one.
pub(crate) async fn load_articles(
    repo: &DecisionRepository<'_>,
    doc: &CorpusDoc,
    read_on: chrono::NaiveDate,
) -> Result<()> {
    repo.conn
        .batch_execute("BEGIN")
        .await
        .map_err(|e| anyhow!("BEGIN {}: {e}", doc.text_uid))?;
    match write_articles(repo, doc, read_on).await {
        Ok((n, deleted, toc_edges)) => {
            tracing::info!(
                text_uid = doc.text_uid,
                source = doc.source,
                articles = n,
                deleted,
                toc_edges,
                "articles loaded on a text another source owns"
            );
            repo.conn
                .batch_execute("COMMIT")
                .await
                .map_err(|e| anyhow!("COMMIT {}: {e}", doc.text_uid))
        }
        Err(e) => {
            let _ = repo.conn.batch_execute("ROLLBACK").await;
            Err(e)
        }
    }
}

/// The articles' rows and the outline: how many written, how many replaced, the outline's edges.
async fn write_articles(
    repo: &DecisionRepository<'_>,
    doc: &CorpusDoc,
    read_on: chrono::NaiveDate,
) -> Result<(usize, u64, u64)> {
    let (rows, toc_articles) = article_rows(doc, read_on)?;
    let mut sources: Vec<&str> = doc
        .articles
        .iter()
        .flat_map(|a| a.versions.iter().flatten())
        .filter_map(|v| v.source.as_deref())
        .chain([doc.source.as_str()])
        .collect();
    sources.sort_unstable();
    sources.dedup();
    let deleted = repo
        .delete_replaced_legal_articles(&doc.text_uid, &sources)
        .await
        .map_err(|e| anyhow!("purge {}: {e}", doc.text_uid))?;
    for (_, row) in &rows {
        upsert_row(repo, row).await?;
    }
    let toc_edges = write_outline(repo, &doc.text_uid, &toc_articles).await?;
    Ok((rows.len(), deleted, toc_edges))
}

/// Writes the first `n` articles of `doc` in front of the rows its text holds, in one transaction.
/// Those rows keep their ids, and so their passages, and move down `n` places; the outline is
/// rewritten whole. Returns the rows written.
pub(crate) async fn load_leading_articles(
    repo: &DecisionRepository<'_>,
    doc: &CorpusDoc,
    n: usize,
    read_on: chrono::NaiveDate,
) -> Result<usize> {
    let (rows, toc_articles) = article_rows(doc, read_on)?;
    repo.conn
        .batch_execute("BEGIN")
        .await
        .map_err(|e| anyhow!("BEGIN {}: {e}", doc.text_uid))?;
    let written = async {
        repo.shift_article_positions(&doc.text_uid, n as i32)
            .await
            .map_err(|e| anyhow!("shift_article_positions {}: {e}", doc.text_uid))?;
        let leading: Vec<&LegalArticleRow> = rows
            .iter()
            .filter(|(pos, _)| *pos < n)
            .map(|(_, row)| row)
            .collect();
        for row in &leading {
            upsert_row(repo, row).await?;
        }
        write_outline(repo, &doc.text_uid, &toc_articles).await?;
        anyhow::Ok(leading.len())
    }
    .await;
    match written {
        Ok(written) => {
            repo.conn
                .batch_execute("COMMIT")
                .await
                .map_err(|e| anyhow!("COMMIT {}: {e}", doc.text_uid))?;
            Ok(written)
        }
        Err(e) => {
            let _ = repo.conn.batch_execute("ROLLBACK").await;
            Err(e)
        }
    }
}

async fn upsert_row(repo: &DecisionRepository<'_>, row: &LegalArticleRow) -> Result<()> {
    repo.upsert_legal_article(row, lj_store::repository::Fraicheur::Autoritaire)
        .await
        .map_err(|e| anyhow!("upsert {}: {e}", row.source_uid))?;
    Ok(())
}

/// The outline, rewritten whole from the `title_path`s, empty for a flat text.
async fn write_outline(
    repo: &DecisionRepository<'_>,
    text_uid: &str,
    toc_articles: &[super::corpus_toc::TocArticle],
) -> Result<u64> {
    repo.delete_toc_edges_by_text(text_uid)
        .await
        .map_err(|e| anyhow!("delete_toc_edges_by_text {text_uid}: {e}"))?;
    let toc = super::corpus_toc::derive_corpus_toc(text_uid, toc_articles);
    repo.replace_toc_edges(&toc)
        .await
        .map_err(|e| anyhow!("replace_toc_edges {text_uid}: {e}"))
}

/// Rows of a text, each with the index of its article.
type IndexedRows = Vec<(usize, LegalArticleRow)>;

/// The rows of `doc` and the outline's entries.
fn article_rows(
    doc: &CorpusDoc,
    read_on: chrono::NaiveDate,
) -> Result<(IndexedRows, Vec<super::corpus_toc::TocArticle>)> {
    let effect_date = doc.effect_date.as_deref().map(parse_date).transpose()?;
    let replaced = lj_norm::text_successions::replaced_on(&doc.text_uid)
        .map(|d| parse_date(&d.to_string()))
        .transpose()?;
    let close = |num_key: &str, status: String, date_fin: Option<chrono::NaiveDate>| {
        let repealed = lj_norm::text_repeals::repealed_on(&doc.text_uid, num_key)
            .map(|d| parse_date(&d.to_string()))
            .transpose()?;
        anyhow::Ok(match (date_fin, replaced.or(repealed)) {
            (None, Some(on)) => ("ABROGE".to_string(), Some(on)),
            _ => (status, date_fin),
        })
    };
    let source_asof = Some(read_on);

    // One row per article (`texte`) or per dated version (`versions[]`).
    let mut rows = Vec::new();
    let mut toc_articles: Vec<super::corpus_toc::TocArticle> = Vec::new();
    for (pos, art) in doc.articles.iter().enumerate() {
        // Lossless and injective per text: « 164 » and « 164/1 » never collide.
        let num_key = art
            .num_key
            .clone()
            .unwrap_or_else(|| lj_norm::article_key::identity_key(&art.num));
        match (&art.texte, &art.versions) {
            (Some(_), Some(_)) | (None, None) => bail!(
                "dataset {} article {}: exactly one of `texte` and `versions`",
                doc.text_uid,
                art.num
            ),
            (None, Some(versions)) => {
                if versions.iter().filter(|v| v.date_debut.is_none()).count() > 1 {
                    bail!(
                        "dataset {} article {}: more than one version without a start day",
                        doc.text_uid,
                        art.num
                    );
                }
                let mut toc_versions = Vec::with_capacity(versions.len());
                for v in versions {
                    let v_asof = match v.source_asof.as_deref() {
                        Some(s) => Some(parse_date(s)?),
                        None => source_asof,
                    };
                    // No start day: the single form's `source_uid`, which an undated outline
                    // edge joins.
                    let source_uid = match v.date_debut.as_deref() {
                        Some(d) => format!("{}#{}@{}", doc.text_uid, num_key, d),
                        None => format!("{}#{}", doc.text_uid, num_key),
                    };
                    let date_debut = v.date_debut.as_deref().map(parse_date).transpose()?;
                    let (status, date_fin) = close(
                        &num_key,
                        v.status.clone(),
                        v.date_fin.as_deref().map(parse_date).transpose()?,
                    )?;
                    toc_versions.push(super::corpus_toc::TocVersion {
                        source_uid: source_uid.clone(),
                        status: status.clone(),
                        date_debut,
                        date_fin,
                    });
                    let row = LegalArticleRow {
                        text_uid: doc.text_uid.clone(),
                        num: art.num.clone(),
                        num_key: num_key.clone(),
                        position: Some(pos as i32),
                        title_path: art.title_path.clone(),
                        status,
                        date_debut,
                        date_fin,
                        texte: Some(v.texte.clone()),
                        texte_original: None,
                        lang_original: None,
                        translation: art
                            .translation
                            .clone()
                            .unwrap_or_else(|| doc.translation.clone()),
                        nota: art.nota.clone(),
                        content_checksum: xxhash_rust::xxh3::xxh3_64(v.texte.as_bytes()),
                        source: v.source.clone().unwrap_or_else(|| doc.source.clone()),
                        source_uid,
                        source_url: v.source_url.clone().or_else(|| doc.source_url.clone()),
                        source_asof: v_asof,
                        source_upstream_url: v
                            .source_upstream_url
                            .clone()
                            .or_else(|| doc.source_upstream_url.clone()),
                    };
                    rows.push((pos, row));
                }
                toc_articles.push(super::corpus_toc::TocArticle {
                    num: art.num.clone(),
                    num_key: num_key.clone(),
                    versions: toc_versions,
                    title_path: art.title_path.clone(),
                });
            }
            (Some(texte), None) => {
                let (status, date_fin) = close(
                    &num_key,
                    if doc.detect_abrogation {
                        article_status(texte).to_string()
                    } else {
                        "VIGUEUR".to_string()
                    },
                    None,
                )?;
                toc_articles.push(super::corpus_toc::TocArticle {
                    num: art.num.clone(),
                    num_key: num_key.clone(),
                    versions: vec![super::corpus_toc::TocVersion {
                        source_uid: format!("{}#{}", doc.text_uid, num_key),
                        status: status.clone(),
                        date_debut: None,
                        date_fin: None,
                    }],
                    title_path: art.title_path.clone(),
                });
                let row = LegalArticleRow {
                    text_uid: doc.text_uid.clone(),
                    num: art.num.clone(),
                    num_key: num_key.clone(),
                    position: Some(pos as i32),
                    title_path: art.title_path.clone(),
                    status,
                    date_debut: effect_date,
                    date_fin,
                    texte: Some(texte.clone()),
                    texte_original: art.texte_original.clone(),
                    lang_original: art.lang_original.clone(),
                    translation: art
                        .translation
                        .clone()
                        .unwrap_or_else(|| doc.translation.clone()),
                    nota: art.nota.clone(),
                    content_checksum: xxhash_rust::xxh3::xxh3_64(texte.as_bytes()),
                    source: doc.source.clone(),
                    source_uid: format!("{}#{}", doc.text_uid, num_key),
                    source_url: doc.source_url.clone(),
                    source_asof,
                    source_upstream_url: doc.source_upstream_url.clone(),
                };
                rows.push((pos, row));
            }
        }
    }
    Ok((rows, toc_articles))
}

/// Replaces the text-level links of `text_uid` with `links`.
pub(crate) async fn write_text_links(
    repo: &DecisionRepository<'_>,
    text_uid: &str,
    links: &[CorpusLink],
    publie_targets: &mut std::collections::HashSet<String>,
) -> Result<()> {
    let owner = LegalLinkOwner {
        text_uid: text_uid.to_string(),
        num_key: String::new(),
        date_debut: None,
    };
    let rows: Vec<LegalLinkRow> = links
        .iter()
        .map(|l| {
            Ok(LegalLinkRow {
                typelien: l.verb.to_uppercase(),
                verb: l.verb.clone(),
                direction: l.direction.clone(),
                target_kind: "texte".to_string(),
                target_uid: Some(l.target_text_uid.clone()),
                target_text_uid: Some(l.target_text_uid.clone()),
                target_num: None,
                target_num_key: None,
                target_nature: None,
                target_label: l.target_label.clone(),
                target_date: l.date.as_deref().map(parse_date).transpose()?,
                target_nor: None,
            })
        })
        .collect::<Result<_>>()?;
    for r in &rows {
        if r.verb == "publie" && r.direction == "incoming" {
            if let Some(target) = &r.target_text_uid {
                publie_targets.insert(target.clone());
            }
        }
    }
    repo.replace_legal_links(&[(owner, rows)])
        .await
        .map_err(|e| anyhow!("replace_legal_links {text_uid}: {e}"))?;
    Ok(())
}

/// Finisseurs de fin de chargement, dans l'ordre des dépendances
/// (`legal_article.searchable` dérive du slug ET du rôle) : slugs, rôles des
/// véhicules déclarés par les datasets, dénorm, puis rangs de lecture. Partagés
/// avec `sync-eu-law`.
pub(crate) async fn run_corpus_finishers(
    repo: &DecisionRepository<'_>,
    publie_targets: std::collections::HashSet<String>,
) -> Result<()> {
    let slugged = super::slugs::assign_text_slugs(repo).await?;
    let uids: Vec<String> = publie_targets.into_iter().collect();
    let (_, _, vehicule, _) = repo
        .classify_text_roles_scoped(&uids)
        .await
        .map_err(|e| anyhow!("classify_text_roles_scoped: {e}"))?;
    let dated = repo
        .date_instruments_from_vehicles(Some(&uids))
        .await
        .map_err(|e| anyhow!("date_instruments_from_vehicles: {e}"))?;
    // Ordre de lecture des textes touchés : l'écriture n'a fait qu'invalider les
    //     rangs, ce finisseur les recalcule.
    let (ranked_texts, ranked_rows) = repo
        .refresh_reading_ranks()
        .await
        .map_err(|e| anyhow!("refresh_reading_ranks: {e}"))?;
    tracing::info!(ranked_texts, ranked_rows, "reading ranks");
    tracing::info!(
        slugged,
        vehicule,
        dated = dated.len(),
        "legal corpus finishers"
    );
    Ok(())
}

/// Commande `reading-ranks` : recalcule l'ordre de lecture des textes sales.
/// Même appel que le finisseur de fin de pipeline.
pub async fn reading_ranks() -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let (texts, rows) = repo
        .refresh_reading_ranks()
        .await
        .map_err(|e| anyhow!("refresh_reading_ranks: {e}"))?;
    tracing::info!(texts, rows, "reading ranks");
    println!("reading-ranks: {texts} texts recomputed, {rows} rows written.");
    Ok(())
}

/// Re-confirme la fraîcheur « as-of » des sources *live* autoritaires
/// (legifrance/kali/jorf) à la date du jour dans `ingest_freshness` : à lancer
/// après chaque ingest LEGI/KALI/JORF. La fraîcheur effective d'un article live se
/// dérive ensuite de `COALESCE(legal_article.source_asof, ingest_freshness[source])`.
pub async fn stamp_freshness() -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);
    let today = chrono::Utc::now().date_naive();
    // Seules legifrance/kali sont re-synchronisées quotidiennement. jorf/treaty =
    //     bulk DILA → date de get stockée par ligne à l'ingest, pas ici.
    for source in ["legifrance", "kali"] {
        repo.upsert_ingest_freshness(source, today)
            .await
            .map_err(|e| anyhow!("upsert_ingest_freshness {source}: {e}"))?;
    }
    tracing::info!(asof = %today, "ingest_freshness refreshed (legifrance/kali)");
    Ok(())
}

/// Reclasse en bloc les `source` **catégorie/méthode** hérités (`treaty`,
/// `eu-law`, `official-fr`, `traduction-automatique`) en libellés de **diffuseur**
/// réels :
/// 1. lignes portant une URL → libellé dérivé de `source_url`
///    ([`lj_norm::source_authority::diffuseur_label_from_url`], source de vérité
///    partagée) ;
/// 2. traités du **bulk JORF** (sans URL, `source_uid=JORFARTI…`) → `jorf` ;
/// 3. reliquat sans URL hors bulk (chaînes curées de traités, vieux codes
///    traduits) : laissé au reload de curation, **compté et logué**, jamais
///    réécrit en aveugle.
///
/// Idempotent : un re-run ne trouve plus de catégorie à reclasser.
pub async fn relabel_sources() -> Result<()> {
    const CATEGORIES: &[&str] = &["treaty", "eu-law", "official-fr", "traduction-automatique"];

    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);

    // 1. Lignes avec URL : libellé canonique dérivé de l'URL.
    let pairs = repo
        .distinct_category_source_urls(CATEGORIES)
        .await
        .map_err(|e| anyhow!("distinct_category_source_urls: {e}"))?;
    let mut relabelled = 0u64;
    for (old, url) in &pairs {
        let new = lj_norm::source_authority::diffuseur_label_from_url(url)
            .ok_or_else(|| anyhow!("source_url sans hôte exploitable: {url:?}"))?;
        let n = repo
            .relabel_source_by_url(old, url, &new)
            .await
            .map_err(|e| anyhow!("relabel_source_by_url {old}→{new}: {e}"))?;
        tracing::info!(old = %old, new = %new, url = %url, rows = n, "relabel source (URL)");
        relabelled += n;
    }

    // 2. Traités du bulk JORF (sans URL) → diffuseur 'jorf'.
    let jorf_bulk = repo
        .relabel_treaty_jorf_bulk()
        .await
        .map_err(|e| anyhow!("relabel_treaty_jorf_bulk: {e}"))?;
    tracing::info!(rows = jorf_bulk, "relabel treaty bulk JORF → jorf");

    // Reclasse en bloc les `source` catégorie/méthode hérités en libellés de
    // **diffuseur** réels :
    // 1. lignes portant une URL → libellé dérivé de `source_url`
    //    ([`lj_norm::source_authority::diffuseur_label_from_url`]) ;
    // 2. traités du bulk JORF (sans URL, `source_uid=JORFARTI…`) → `jorf` ;
    // 3. reliquat sans URL hors bulk : laissé au reload de curation, compté et logué,
    //    jamais réécrit en aveugle.
    //
    // Idempotent.
    let leftovers = repo
        .count_category_source_leftovers(CATEGORIES)
        .await
        .map_err(|e| anyhow!("count_category_source_leftovers: {e}"))?;
    for (src, n) in &leftovers {
        tracing::warn!(
            source = %src,
            rows = n,
            "source category left over (empty URL), fix it with a curation reload"
        );
    }
    tracing::info!(
        relabelled,
        jorf_bulk,
        leftovers = leftovers.iter().map(|(_, n)| n).sum::<i64>(),
        "relabel-sources done"
    );
    Ok(())
}

/// Canonicalise les **variantes d'hôte** d'un même diffuseur vers son libellé
/// unique — la dérivation canonique vit dans
/// [`lj_norm::source_authority::diffuseur_label_from_url`], cette commande rabat
/// les lignes DÉJÀ stockées. Idempotent. À étendre si d'autres variantes d'hôte
/// apparaissent.
pub async fn canonicalize_source_labels() -> Result<()> {
    // Variante d'hôte → libellé canonique.
    const CANON: &[(&str, &str)] = &[("jafbase.fr", "jafbase")];

    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 2).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = DecisionRepository::new(&conn);

    let mut total = 0u64;
    for (from, to) in CANON {
        let n = repo
            .canonicalize_source_label(from, to)
            .await
            .map_err(|e| anyhow!("canonicalize_source_label {from}→{to}: {e}"))?;
        tracing::info!(from = %from, to = %to, rows = n, "canonicalising the publisher label");
        total += n;
    }
    println!("canonicalize-source-labels: {total} rows folded onto their canonical label.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::article_status;

    #[test]
    fn article_status_detecte_abrogation() {
        assert_eq!(article_status("Article abrogé"), "ABROGE");
        assert_eq!(article_status("  Article abrogé\n"), "ABROGE");
        assert_eq!(article_status("Abrogé"), "ABROGE");
        assert_eq!(
            article_status("(Abrogé par la loi du pays n° 2019-12)"),
            "ABROGE"
        );
        assert_eq!(article_status(""), "ABROGE");
        assert_eq!(article_status("[Abrogé, 2012, ch. 9, art. 2]"), "ABROGE");
        assert_eq!(article_status("Le recouvrement des impôts…"), "VIGUEUR");
    }

    #[test]
    fn article_status_saute_la_reference_d_acte_de_tete() {
        assert_eq!(article_status("Abrogé ( L. du 27 juin 2018 )"), "ABROGE");
        assert_eq!(
            article_status("( L. du 20 juillet 2018 ) Article abrogé."),
            "ABROGE"
        );
        assert_eq!(article_status("( L. du 27 juin 2018 )\nAbrogés"), "ABROGE");
        assert_eq!(article_status("(ancien article 30bis) (Abrogé)"), "ABROGE");
        assert_eq!(
            article_status("Implicitement abrogé ( L. 13 juin 1994 )."),
            "ABROGE"
        );
        assert_eq!(
            article_status("Implicitement abrogé (C. pén., art. 387)"),
            "ABROGE"
        );
    }

    #[test]
    fn article_status_ne_bascule_pas_sur_un_article_vivant() {
        assert_eq!(
            article_status("(supprimé par changement de numérotation)"),
            "VIGUEUR"
        );
        assert_eq!(
            article_status("Abroge l'article 5 de la loi du 3 juillet 1978."),
            "VIGUEUR"
        );
        assert_eq!(
            article_status(
                "( L. 12 août 2003 ) Les dispositions abrogées par la loi \
                            du 4 juillet 2014 restent applicables aux instances en cours."
            ),
            "VIGUEUR"
        );
        assert_eq!(
            article_status(
                "(Le présent article, dont la rédaction résulte d'une refonte complète \
                 opérée en 2018, régit la matière) Abrogé"
            ),
            "VIGUEUR"
        );
    }
}
