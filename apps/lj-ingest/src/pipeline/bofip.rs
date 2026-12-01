//! BOFiP-Impôts : sync du snapshot open data `bofip-vigueur` (doctrine fiscale
//! DGFiP opposable) → `legal_text` (nature=`BOFIP`, préambule en `body`) +
//! `legal_article` (**un § numéroté = une ligne**, l'unité citée par les
//! décisions : « paragraphe n° 130 du BOI-… ») + `legal_toc_edge` (plan du
//! document dérivé des intertitres `h1`–`h6`, via `corpus_toc`).
//!
//! Source **snapshot vivant** (publications en vigueur), pas un fond incrémental :
//! chaque sync re-télécharge l'export JSONL entier ; l'idempotence vit dans
//! l'upsert par `content_checksum` (xxh3-64 du texte parsé du §) et la purge des
//! versions ou § hors snapshot (`delete_legal_articles_versions_except`).

use std::path::Path;

use anyhow::{anyhow, Result};

use lj_sources::bofip::{BofipItem, BofipNews};
use lj_store::repository::{DecisionRepository, Edition, PublicationRow};

use crate::config::Settings;

const BULLETIN: Edition = Edition {
    language: "fr",
    status: "authentic",
};
const PUBLICATIONS_PER_WRITE: usize = 200;

/// Sync BOFiP : télécharge l'export `bofip-vigueur` puis l'ingère.
pub async fn sync_bofip() -> Result<()> {
    let settings = Settings::from_env()?;
    let dir = settings.cache_dir().join("bofip");
    let path = tokio::task::spawn_blocking(move || lj_sources::bofip::fetch_bofip_vigueur(&dir))
        .await
        .map_err(|e| anyhow!("tâche fetch bofip: {e}"))?
        .map_err(|e| anyhow!("fetch bofip-vigueur: {e}"))?;
    ingest_bofip(&path).await
}

/// Ingère un export JSONL `bofip-vigueur` local (bootstrap manuel ou suite du
/// sync). Parse + upsert en streaming, puis refresh `code_title` et slugs une fois
/// en fin de run.
pub async fn ingest_bofip(path: &Path) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    // Le refresh `code_title` final est un UPDATE-jointure pleine table : hors
    // statement_timeout.
    conn.batch_execute("SET statement_timeout = 0")
        .await
        .map_err(|e| anyhow!("set statement_timeout: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    let repo = DecisionRepository::new(&conn);

    let (docs, upserted, skipped, publications, errors) = ingest_bofip_file(&repo, path).await?;

    // Ordre de lecture des textes touchés : l'écriture n'a fait qu'invalider les
    // rangs, ce finisseur les recalcule.
    let (ranked_texts, ranked_rows) = repo
        .refresh_reading_ranks()
        .await
        .map_err(|e| anyhow!("refresh_reading_ranks: {e}"))?;
    tracing::info!(ranked_texts, ranked_rows, "reading ranks");
    let slugged = super::slugs::assign_text_slugs(&repo).await?;

    tracing::info!(
        source = %path.display(),
        docs,
        upserted,
        skipped,
        publications,
        errors,
        slugged,
        "ingest_bofip"
    );
    Ok(())
}

/// Boucle documents → upsert. Renvoie `(docs, §_upsertés, §_skippés, publications écrites,
/// erreurs)`.
///
/// La lecture/parse (fichier ~centaines de Mo) tourne en thread bloquant,
/// bornée par un canal ; le DB reste côté async (même mécanique que KALI).
async fn ingest_bofip_file(
    repo: &DecisionRepository<'_>,
    path: &Path,
) -> Result<(usize, usize, usize, usize, usize)> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<std::result::Result<BofipItem, ()>>(64);
    let jsonl = path.to_path_buf();
    let reader = tokio::task::spawn_blocking(move || -> Result<()> {
        use std::io::BufRead;
        let current = lj_sources::bofip::current_lines(&jsonl)
            .map_err(|e| anyhow!("lecture {}: {e}", jsonl.display()))?;
        let shadowed = current.iter().filter(|kept| !**kept).count();
        if shadowed > 0 {
            tracing::warn!(
                shadowed,
                "bofip: identifiers repeated, the latest record read"
            );
        }
        let file = std::fs::File::open(&jsonl)
            .map_err(|e| anyhow!("ouverture {}: {e}", jsonl.display()))?;
        for (line, kept) in std::io::BufReader::new(file).lines().zip(current) {
            let line = line.map_err(|e| anyhow!("lecture {}: {e}", jsonl.display()))?;
            if !kept || line.trim().is_empty() {
                continue;
            }
            let msg = match lj_sources::bofip::parse_bofip_record(&line) {
                Ok(item) => Ok(item),
                Err(e) => {
                    tracing::error!(error = %e, "bofip: record invalide");
                    Err(())
                }
            };
            tx.blocking_send(msg)
                .map_err(|_| anyhow!("canal BOFiP fermé (consumer arrêté)"))?;
        }
        Ok(())
    });

    let (mut docs, mut upserted, mut skipped, mut errors) = (0usize, 0usize, 0usize, 0usize);
    let mut publications = 0usize;
    let mut pending: Vec<PublicationRow> = Vec::with_capacity(PUBLICATIONS_PER_WRITE);
    let today = chrono::Utc::now().date_naive();
    while let Some(msg) = rx.recv().await {
        let item = match msg {
            Ok(v) => v,
            Err(()) => {
                errors += 1;
                continue;
            }
        };
        match item {
            BofipItem::Doc(doc) => {
                docs += 1;
                pending.push(doc_publication(&doc)?);
                let (u, s) = ingest_bofip_doc(repo, doc, today).await?;
                upserted += u;
                skipped += s;
            }
            BofipItem::News(news) => pending.push(news_publication(news)?),
        }
        if pending.len() >= PUBLICATIONS_PER_WRITE {
            publications += write_publications(repo, &mut pending).await?;
        }
    }
    publications += write_publications(repo, &mut pending).await?;
    reader
        .await
        .map_err(|e| anyhow!("tâche lecture BOFiP {}: {e}", path.display()))??;
    Ok((docs, upserted, skipped, publications, errors))
}

async fn write_publications(
    repo: &DecisionRepository<'_>,
    pending: &mut Vec<PublicationRow>,
) -> Result<usize> {
    let written = repo
        .upsert_publications(BULLETIN, pending)
        .await
        .map_err(|e| anyhow!("upsert_publications bofip: {e}"))?;
    pending.clear();
    Ok(written as usize)
}

pub(super) fn date(value: &str) -> Result<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|e| anyhow!("date BOFiP invalide {value:?}: {e}"))
}

fn doc_publication(doc: &lj_sources::bofip::BofipDoc) -> Result<PublicationRow> {
    Ok(PublicationRow {
        text_uid: doc.identifiant.clone(),
        journal_code: "BOFIP".to_string(),
        nature: Some("BOFIP".to_string()),
        nor: None,
        title: doc.titre.clone(),
        date_texte: None,
        date_publi: Some(date(&doc.debut_de_validite)?),
        url: doc
            .permalien
            .clone()
            .ok_or_else(|| anyhow!("bofip {}: permalien absent", doc.identifiant))?,
        body: (!doc.body.is_empty()).then(|| doc.body.clone()),
    })
}

fn news_publication(news: BofipNews) -> Result<PublicationRow> {
    Ok(PublicationRow {
        date_publi: Some(date(&news.date)?),
        url: news
            .permalien
            .ok_or_else(|| anyhow!("bofip {}: permalien absent", news.identifiant))?,
        text_uid: news.identifiant,
        journal_code: "BOFIP".to_string(),
        nature: Some("ACTUALITE".to_string()),
        nor: None,
        title: news.titre,
        date_texte: None,
        body: (!news.body.is_empty()).then_some(news.body),
    })
}

/// Upsert d'un document BOFiP : `legal_text` + ses § en `legal_article` +
/// plan en `legal_toc_edge` (intertitres), puis purge des versions/§ hors
/// snapshot. Renvoie `(§_upsertés, §_skippés)`.
async fn ingest_bofip_doc(
    repo: &DecisionRepository<'_>,
    doc: lj_sources::bofip::BofipDoc,
    today: chrono::NaiveDate,
) -> Result<(usize, usize)> {
    let debut = date(&doc.debut_de_validite)?;
    let title_key = lj_extract::extract::normalize_instrument(&doc.titre);
    repo.upsert_legal_text(&lj_store::repository::LegalTextRow {
        text_uid: doc.identifiant.clone(),
        jurisdiction: "FR".to_string(),
        title: doc.titre.clone(),
        title_key,
        nature: "BOFIP".to_string(),
        last_modified: Some(debut),
        date_texte: None,
        date_publi: Some(debut),
        // Identité = l'identifiant juridique BOI, pas la cascade ELI/NOR.
        eli: None,
        nor: None,
        instrument_key: None,
        // A document whose comments are all withdrawn stays in the export as the notice of it.
        status: Some(
            if lj_sources::bofip::withdrawn(&doc.body) {
                "ABROGE"
            } else {
                "VIGUEUR"
            }
            .to_string(),
        ),
    })
    .await
    .map_err(|e| anyhow!("upsert_legal_text {}: {e}", doc.identifiant))?;
    let mut keep_num_keys: Vec<String> = Vec::with_capacity(doc.paragraphs.len() + 1);
    if let Some(preambule) = doc.preambule {
        repo.write_text_bodies(
            "bofip",
            &[(doc.identifiant.clone(), preambule)],
            lj_store::repository::BodyWrite::Replace,
        )
        .await
        .map_err(|e| anyhow!("write_text_bodies {}: {e}", doc.identifiant))?;
        keep_num_keys.push("body".to_string());
    }

    let (mut upserted, mut skipped) = (0usize, 0usize);
    let mut toc_articles: Vec<super::corpus_toc::TocArticle> =
        Vec::with_capacity(doc.paragraphs.len());
    for (i, p) in doc.paragraphs.into_iter().enumerate() {
        let num_key = lj_norm::article_key::identity_key(&p.num);
        keep_num_keys.push(num_key.clone());
        toc_articles.push(super::corpus_toc::TocArticle {
            num: p.num.clone(),
            num_key: num_key.clone(),
            versions: vec![super::corpus_toc::TocVersion {
                source_uid: format!("{}#{}", doc.identifiant, p.num),
                status: "VIGUEUR".to_string(),
                date_debut: None,
                date_fin: None,
            }],
            title_path: (!p.section_path.is_empty()).then(|| p.section_path.join(" > ")),
        });
        let checksum = xxhash_rust::xxh3::xxh3_64(p.texte.as_bytes());
        let row = lj_store::repository::LegalArticleRow {
            text_uid: doc.identifiant.clone(),
            num: p.num.clone(),
            num_key,
            // Ordre de lecture réel = ordre des § dans le document.
            position: Some(i as i32),
            title_path: Some(doc.titre.clone()),
            status: "VIGUEUR".to_string(),
            date_debut: Some(debut),
            date_fin: None,
            // § porte-numéro d'un intertitre : ancre citable sans corps.
            texte: (!p.texte.is_empty()).then_some(p.texte),
            // Fond doctrinal FR officiel, monolingue.
            texte_original: None,
            lang_original: None,
            translation: "officiel".to_string(),
            nota: None,
            content_checksum: checksum,
            source: "bofip".to_string(),
            source_uid: format!("{}#{}", doc.identifiant, p.num),
            // Permalien officiel versionné (numéro PGP opaque, non dérivable).
            source_url: doc.permalien.clone(),
            // Snapshot re-téléchargé à chaque sync → fraîcheur = date de get.
            source_asof: Some(today),
            source_upstream_url: None,
        };
        if repo
            .upsert_legal_article(&row, lj_store::repository::Fraicheur::Autoritaire)
            .await
            .map_err(|e| anyhow!("upsert_legal_article {}: {e}", row.source_uid))?
        {
            upserted += 1;
        } else {
            skipped += 1;
        }
    }
    // Versions remplacées et § disparus du snapshot → purge (rejouable).
    repo.delete_legal_articles_versions_except("bofip", &doc.identifiant, debut, &keep_num_keys)
        .await
        .map_err(|e| anyhow!("purge versions {}: {e}", doc.identifiant))?;
    // Plan du document : purge autoritaire puis réécriture de l'arbre dérivé des
    // intertitres (vide = document à plat).
    repo.delete_toc_edges_by_text(&doc.identifiant)
        .await
        .map_err(|e| anyhow!("delete_toc_edges_by_text {}: {e}", doc.identifiant))?;
    let toc = super::corpus_toc::derive_corpus_toc(&doc.identifiant, &toc_articles);
    repo.replace_toc_edges(&toc)
        .await
        .map_err(|e| anyhow!("replace_toc_edges {}: {e}", doc.identifiant))?;
    Ok((upserted, skipped))
}
