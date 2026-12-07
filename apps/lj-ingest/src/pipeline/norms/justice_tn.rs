//! Tunisia's codes as justice.gov.tn serves them, a French and an Arabic PDF each: a code one of
//! whose files differs from the copy the bucket keeps is cut again and loaded as a dataset.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use chrono::NaiveDate;
use lj_bucket::Bucket;
use lj_parse::{JusticeTnCode, JusticeTnCut};
use lj_sources::justice_tn::JusticeTnClient;
use lj_store::repository::DecisionRepository;
use serde::Serialize;
use serde_json::Value;

use super::super::legal_corpus::{load_dataset_file, run_corpus_finishers};
use super::refused;
use crate::config::Settings;
use crate::ocr::{self, Ocr};

const SOURCE: &str = "justice.gov.tn";
/// Where the bucket keeps a code's files, `<slug>.pdf` and `<slug>-ar.pdf`.
const KEPT: &str = "sources/tn/";

struct Code {
    slug: &'static str,
    file: &'static str,
    ar_file: &'static str,
    text_uid: &'static str,
    nature: &'static str,
    title: &'static str,
    title_key: &'static str,
    date_texte: &'static str,
    /// The day the French edition says it was revised and corrected.
    edition: &'static str,
    note: Option<&'static str>,
    cut: JusticeTnCut,
}

const CODES: [Code; 8] = [
    Code {
        slug: "code-procedure-penale-tunisie-tn",
        file: "ProcedurepenaleFr",
        ar_file: "ProcedurepenaleArabe",
        text_uid: "TN/CODE-PROCEDURE-PENALE",
        nature: "code_procedure_penale",
        title: "Code de procédure pénale (Tunisie)",
        title_key: "code de procédure pénale tunisien",
        date_texte: "1968-07-24",
        edition: "15 septembre 2013",
        note: Some("La mise à jour française relative au décret-loi n° 2011-106 du 22 octobre 2011 n'est pas publiée dans cette édition."),
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DE PROCEDURE PENALE \(1\)",
            drop: &[r"^\(\*\) L'emploi de procureur général.*?instituant l\x{2019}emploi de procureur général de la\nRépublique\."],
            ar_title: "مجلة الإجراءات الجزائية",
            ar_apart: None,
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-arbitrage-tunisie-tn",
        file: "ArbitrageFr",
        ar_file: "ArbitrageArabe",
        text_uid: "TN/CODE-ARBITRAGE",
        nature: "code_autre",
        title: "Code de l'arbitrage (Tunisie)",
        title_key: "code de l'arbitrage tunisien",
        date_texte: "1993-04-26",
        edition: "15 septembre 2013",
        note: None,
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DE L'ARBITRAGE\s*$",
            drop: &[],
            ar_title: "مجلة التحكيم",
            ar_apart: None,
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-commerce-tunisie-tn",
        file: "CommerceFr",
        ar_file: "CommerceArabe",
        text_uid: "TN/CODE-COMMERCE",
        nature: "code_commerce",
        title: "Code de commerce (Tunisie)",
        title_key: "code de commerce tunisien",
        date_texte: "1959-10-05",
        edition: "15 février 2014",
        note: None,
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DE COMMERCE\s*\(1\)",
            drop: &[],
            ar_title: "المجلة التجارية",
            // Book IV, which law 2016-36 replaced after the French edition: its numbers hold other articles.
            ar_apart: Some((413, 596)),
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-societes-commerciales-tunisie-tn",
        file: "societeFr",
        ar_file: "societeArabe",
        text_uid: "TN/CODE-SOCIETES-COMMERCIALES",
        nature: "code_autre",
        title: "Code des sociétés commerciales (Tunisie)",
        title_key: "code des sociétés commerciales tunisien",
        date_texte: "2000-11-03",
        edition: "2014",
        note: None,
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DES SOCIÉTÉS COMMERCIALES",
            drop: &[],
            ar_title: "مجلة الشركات التجارية",
            ar_apart: None,
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-procedure-civile-commerciale-tunisie-tn",
        file: "Procedurecivilecom",
        ar_file: "ProcedurecivilecomArabe",
        text_uid: "TN/CODE-PROCEDURE-CIVILE-COMMERCIALE",
        nature: "code_procedure_civile",
        title: "Code de procédure civile et commerciale (Tunisie)",
        title_key: "code de procédure civile et commerciale tunisien",
        date_texte: "1959-10-05",
        edition: "23 décembre 2015",
        note: None,
        cut: JusticeTnCut {
            after: Some(r"^Loi n° 59-130"),
            start_at: r"^CODE DE PROCEDURE CIVILE ET",
            drop: &[],
            ar_title: "مجلة المرافعات المدنية والتجارية",
            ar_apart: None,
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-droits-reels-tunisie-tn",
        file: "dtreelFr",
        ar_file: "dtreelArabe",
        text_uid: "TN/CODE-DROITS-REELS",
        nature: "code_autre",
        title: "Code des droits réels (Tunisie)",
        title_key: "code des droits réels tunisien",
        date_texte: "1965-02-12",
        edition: "16 janvier 2015",
        note: None,
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DES DROITS REELS",
            drop: &[],
            ar_title: "مجلة الحقوق العينية",
            ar_apart: None,
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-protection-enfant-tunisie-tn",
        file: "EnfantFr",
        ar_file: "EnfantArabe",
        text_uid: "TN/CODE-PROTECTION-ENFANT",
        nature: "code_autre",
        title: "Code de la protection de l'enfant (Tunisie)",
        title_key: "code de la protection de l'enfant tunisien",
        date_texte: "1995-11-09",
        edition: "9 décembre 2014",
        note: None,
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DE LA ?PROTECTION",
            drop: &[],
            ar_title: "مجلة حماية الطفل",
            ar_apart: None,
            ar_withhold: &[],
        },
    },
    Code {
        slug: "code-travail-tunisie-tn",
        file: "travailFr",
        ar_file: "travailArabe",
        text_uid: "TN/CODE-TRAVAIL",
        nature: "code_travail",
        title: "Code du travail (Tunisie)",
        title_key: "code du travail tunisien",
        date_texte: "1966-04-30",
        edition: "2015",
        note: None,
        cut: JusticeTnCut {
            after: None,
            start_at: r"^CODE DU TRAVAIL\s*$",
            drop: &[],
            ar_title: "مجلة الشغل",
            ar_apart: None,
            // Its last article's Arabic runs into the footnote listing the holidays.
            ar_withhold: &["446"],
        },
    },
];

/// The dataset `load-legal-corpus` reads.
#[derive(Serialize)]
struct Dataset<'a> {
    text_uid: &'a str,
    source: &'a str,
    jurisdiction: &'a str,
    slug: &'a str,
    title: &'a str,
    title_key: &'a str,
    nature: &'a str,
    status_note: String,
    translation: &'a str,
    source_url: String,
    source_asof: String,
    date_texte: &'a str,
    detect_abrogation: bool,
    articles: Vec<Article>,
}

#[derive(Serialize)]
struct Article {
    num: String,
    texte: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    nota: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    texts: Vec<Text>,
}

#[derive(Serialize)]
struct Text {
    language: &'static str,
    text_status: &'static str,
    texte: String,
}

fn dataset(code: &Code, cut: JusticeTnCode, read_on: NaiveDate) -> Dataset<'_> {
    let mut note = format!(
        "Source : Ministère de la Justice (justice.gov.tn), édition de l'Imprimerie Officielle de la République Tunisienne revue et corrigée le {}",
        code.edition
    );
    if let Some(revised) = &cut.ar_revised {
        note.push_str(&format!(
            " ; le texte arabe, de son édition arabe revue le {revised}"
        ));
    }
    note.push_str(". Le texte arabe publié au Journal officiel fait seul foi.");
    if let Some(more) = code.note {
        note.push(' ');
        note.push_str(more);
    }
    Dataset {
        text_uid: code.text_uid,
        source: SOURCE,
        jurisdiction: "TN",
        slug: code.slug,
        title: code.title,
        title_key: code.title_key,
        nature: code.nature,
        status_note: note,
        translation: "officiel",
        source_url: JusticeTnClient::url(code.file),
        source_asof: read_on.to_string(),
        date_texte: code.date_texte,
        detect_abrogation: true,
        articles: cut
            .articles
            .into_iter()
            .map(|a| Article {
                num: a.num,
                texte: a.texte,
                nota: (!a.nota.is_empty()).then_some(a.nota),
                texts: a
                    .arabic
                    .map(|texte| Text {
                        language: "ar",
                        text_status: "official",
                        texte,
                    })
                    .into_iter()
                    .collect(),
            })
            .collect(),
    }
}

fn write_dataset(path: &Path, dataset: &Dataset) -> Result<()> {
    let mut json = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b" ");
    dataset.serialize(&mut serde_json::Serializer::with_formatter(
        &mut json, formatter,
    ))?;
    let partial = path.with_extension("partial");
    std::fs::write(&partial, json)?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

/// What a run shares between the codes it follows.
struct Follow<'a> {
    client: JusticeTnClient,
    bucket: Bucket,
    pool: &'a lj_pg::db::Pool,
    fresh: bool,
    dry_run: bool,
    ocr_tenant: Option<&'a str>,
    read_on: NaiveDate,
    out: PathBuf,
    publie_targets: HashSet<String>,
}

impl Follow<'_> {
    /// The Arabic edition's text, from the OCR answer kept at `answer`, else read by the OCR and
    /// kept there.
    async fn arabic(&self, answer: &str, pdf: &[u8], label: &str) -> Result<String> {
        if let Some(pages) = ocr::kept::<Vec<Value>>(&self.bucket, answer).await? {
            return Ok(ocr::text(&pages));
        }
        let Some(tenant) = self.ocr_tenant else {
            bail!("{label}: its Arabic edition is read by the OCR, whose keys --ocr-tenant names");
        };
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        let repo = DecisionRepository::new(&conn);
        let Some(reader) = Ocr::tenants(&repo, tenant).await? else {
            bail!("no OCR key in the pool for the tenants {tenant:?}");
        };
        let reading = reader.document_kept(&self.bucket, answer, pdf, label).await;
        reader.park_spent(&repo).await?;
        let reading = reading?;
        if !reading.refused.is_empty() {
            bail!(
                "{label}: pages {:?} invented on twice, run again",
                reading.refused
            );
        }
        Ok(reading.text())
    }

    /// Whether the code was cut and written. The bucket takes a changed file after the load, and
    /// a changed Arabic file's OCR answer waits apart till then, so a failed load is read again.
    async fn code(&mut self, code: &Code) -> Result<bool> {
        let fr_key = format!("{KEPT}{}.pdf", code.slug);
        let ar_stem = format!("{KEPT}{}-ar", code.slug);
        let ar_key = format!("{ar_stem}.pdf");
        let fr = self.client.pdf(code.file).await?;
        let ar = self.client.pdf(code.ar_file).await?;
        let fr_moved = self
            .bucket
            .get(&fr_key)
            .await?
            .is_none_or(|k| k[..] != fr[..]);
        let ar_moved = self
            .bucket
            .get(&ar_key)
            .await?
            .is_none_or(|k| k[..] != ar[..]);
        tracing::info!(
            publisher = SOURCE,
            code = code.slug,
            fr_moved,
            ar_moved,
            "code compared with the bucket's copies"
        );
        if !fr_moved && !ar_moved && !self.fresh {
            return Ok(false);
        }
        let kept_answer = lj_bucket::key::ocr(&ar_stem);
        let answer = match ar_moved {
            true => lj_bucket::key::ocr(&format!(
                "{ar_stem}-{:016x}",
                xxhash_rust::xxh3::xxh3_64(&ar)
            )),
            false => kept_answer.clone(),
        };
        let md = self.arabic(&answer, &ar, code.slug).await?;
        let pdf = fr.clone();
        let raw = tokio::task::spawn_blocking(move || lj_sources::pdf::pdftotext_raw_extract(&pdf))
            .await
            .map_err(|e| anyhow!("{}: pdftotext: {e}", code.slug))??;
        let cut = lj_parse::justice_tn_code(&raw, &md, &code.cut)
            .map_err(|e| anyhow!("{}: {e}", code.slug))?;
        tracing::info!(
            publisher = SOURCE,
            code = code.slug,
            articles = cut.articles.len(),
            arabic = cut.articles.iter().filter(|a| a.arabic.is_some()).count(),
            lacking = ?cut.lacking,
            withheld = ?cut.withheld,
            alone = ?cut.alone,
            "code cut"
        );
        let path = self.out.join(format!("{}.json", code.slug));
        write_dataset(&path, &dataset(code, cut, self.read_on))?;
        if self.dry_run {
            return Ok(true);
        }
        let conn = self
            .pool
            .get()
            .await
            .map_err(|e| anyhow!("pool.get: {e}"))?;
        load_dataset_file(
            &DecisionRepository::new(&conn),
            &path,
            &mut self.publie_targets,
        )
        .await?;
        if fr_moved {
            self.bucket.put(&fr_key, fr).await?;
        }
        if ar_moved {
            let packed = self
                .bucket
                .get(&answer)
                .await?
                .ok_or_else(|| anyhow!("{answer}: gone from the bucket"))?;
            self.bucket.put(&ar_key, ar).await?;
            self.bucket.put(&kept_answer, packed).await?;
            self.bucket.delete(&answer).await?;
        }
        Ok(true)
    }
}

pub(super) async fn sync(
    only: Option<&str>,
    limit: Option<usize>,
    fresh: bool,
    dry_run: bool,
    ocr_tenant: Option<&str>,
) -> Result<()> {
    let settings = Settings::from_env()?;
    let mut codes: Vec<&Code> = CODES
        .iter()
        .filter(|c| only.is_none_or(|o| o.split(',').any(|o| o == c.slug)))
        .collect();
    if codes.is_empty() {
        bail!("no Tunisian code is keyed {only:?}");
    }
    if let Some(limit) = limit {
        codes.truncate(limit);
    }
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 1).map_err(|e| anyhow!("build_pool: {e}"))?;
    if !dry_run {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
            .await
            .map_err(|e| anyhow!("migrations: {e}"))?;
    }
    let out = match dry_run {
        true => settings.cache_dir().join("justice-tn"),
        false => settings.legal_corpus_dir(),
    };
    std::fs::create_dir_all(&out)?;
    let mut follow = Follow {
        client: JusticeTnClient::new(&settings.egress_proxy)?,
        bucket: settings.archive()?,
        pool: &pool,
        fresh,
        dry_run,
        ocr_tenant,
        read_on: chrono::Utc::now().date_naive(),
        out,
        publie_targets: HashSet::new(),
    };
    let (mut unchanged, mut written, mut failed) = (0usize, 0usize, Vec::new());
    for code in codes {
        match follow.code(code).await {
            Ok(true) => written += 1,
            Ok(false) => unchanged += 1,
            Err(e) => {
                tracing::error!(publisher = SOURCE, code = code.slug, error = %e, "followed text failed");
                failed.push(code.slug);
                if refused(&e) {
                    break;
                }
            }
        }
    }
    tracing::info!(
        publisher = SOURCE,
        unchanged,
        written,
        failed = failed.len(),
        dry_run,
        out = %follow.out.display(),
        "sync-norms finished"
    );
    if written > 0 && !dry_run {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        run_corpus_finishers(&DecisionRepository::new(&conn), follow.publie_targets).await?;
    }
    if !failed.is_empty() {
        bail!("{} codes failed: {}", failed.len(), failed.join(", "));
    }
    Ok(())
}
