//! Binaire `lj-ingest` : CLI d'ingest (clap).

mod alias_candidats;
mod analyze;
mod case_names;
mod chain;
mod citations_maintenance;
mod config;
mod credential;
mod disposable_domains;
mod drawn_pages;
mod indexnow;
mod indexnow_former;
mod invariants;
mod judilibre_reconcile;
mod logging;
mod ocr;
mod pipeline;
mod renvois;
mod reverses;
mod sitemap;
mod summary;
mod summary_batch;
mod tombstones;
mod usage_terms;

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use lj_store::repository::Courts;
use lj_telemetry::{InitOpts, OtlpCreds, TelemetryGuard};
use pipeline::Worklist;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::EnvFilter;

use crate::config::Settings;

/// URL de prod de l'API PISTE Judilibre.
const JUDILIBRE_BASE_URL: &str = "https://api.piste.gouv.fr/cassation/judilibre/v1.0";

/// Construit un client Judilibre depuis les identifiants OAuth2 PISTE partagés
/// (`LIBREJUSTICE_PISTE_CLIENT_ID`/`_SECRET`, mêmes que Légifrance).
fn judilibre_client(settings: &Settings) -> Result<lj_sources::judilibre::JudilibreClient> {
    let client_id = settings
        .piste_client_id
        .clone()
        .ok_or_else(|| anyhow!("LIBREJUSTICE_PISTE_CLIENT_ID requis pour la source judilibre."))?;
    let client_secret = settings.piste_client_secret.clone().ok_or_else(|| {
        anyhow!("LIBREJUSTICE_PISTE_CLIENT_SECRET requis pour la source judilibre.")
    })?;
    Ok(lj_sources::judilibre::JudilibreClient::new(
        JUDILIBRE_BASE_URL,
        client_id,
        client_secret,
    ))
}

#[derive(Parser)]
#[command(
    name = "librejustice",
    about = "CLI ingest LibreJustice (pipelines offline)."
)]
struct Cli {
    /// Niveau de log global (trace/debug/info/warning/error ou entier).
    #[arg(
        long,
        global = true,
        env = "LIBREJUSTICE_LOG_LEVEL",
        default_value = "INFO"
    )]
    log_level: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum NamesAction {
    /// Names a live decision, by its public id.
    Add {
        public_id: String,
        name: String,
        /// Who writes the name: a handle, never an email.
        #[arg(long)]
        by: String,
        /// What the name rests on: a work and its page, or a URL.
        #[arg(long)]
        reference: String,
    },
    /// Takes a name written by hand off a decision.
    Drop { public_id: String, name: String },
    /// Poses every name written by hand again: the weekly pass.
    Repose,
}

#[derive(Subcommand)]
enum SubmissionsAction {
    /// The pending submissions: id, arrival, size, account.
    List,
    /// A submission's text, then what the anonymisation detector finds in it.
    Show { id: i64 },
    /// Writes the decision under the source `contribution` and deletes the submission.
    Approve {
        id: i64,
        /// Court type, as `jurisdiction_type`: CNDA, TA, CAA, CE, CA, TJ, CC…
        #[arg(long)]
        court: String,
        #[arg(long)]
        number: String,
        /// Reading date, YYYY-MM-DD. A CNDA decision reads it from its text.
        #[arg(long)]
        date: Option<String>,
        /// Court name, as the decision writes it.
        #[arg(long)]
        name: Option<String>,
        /// Registry code of an administrative court (TA75), Judilibre location of a judicial one (ca_paris).
        #[arg(long)]
        code: Option<String>,
    },
    /// Deletes the submission.
    Reject { id: i64 },
    /// Writes a folder of anonymised decisions under the source `contribution`:
    /// `decisions.jsonl` with each court code, date and numbers, `texte/<uid>.txt`.
    Load {
        dir: std::path::PathBuf,
        /// Builds every decision and counts them, writes nothing.
        #[arg(long)]
        dry_run: bool,
        /// `all` rewrites a decision already written, keeping its public id.
        #[arg(long, value_enum, default_value_t = pipeline::IngestMode::MissingHash)]
        mode: pipeline::IngestMode,
    },
}

#[derive(Subcommand)]
enum CredentialAction {
    #[command(about = "Pours into a pool the keys a variable carries")]
    Import {
        provider: String,
        #[arg(help = "Name of the variable carrying the keys, comma-separated")]
        from: String,
        #[arg(
            long,
            help = "CSV variable naming the tenant of each key, in the same order"
        )]
        tenants: Option<String>,
        #[arg(long, help = "Account label stored with those keys")]
        account: Option<String>,
        #[arg(
            long,
            help = "Where the keys are spent, when not at the provider's own endpoint"
        )]
        url: Option<String>,
        #[arg(long, help = "Calls each key holds at once")]
        in_flight: Option<usize>,
    },
    #[command(about = "Fills the empty pools from the seed variables, leaves the others")]
    Seed,
    #[command(about = "Prints the pool as the base holds it, never the secret")]
    List,
    #[command(about = "Labels a key with its tenant and account")]
    Name {
        fingerprint: String,
        #[arg(long)]
        tenant: Option<String>,
        #[arg(long)]
        account: Option<String>,
    },
    #[command(about = "Removes a key from the pool")]
    Forget { fingerprint: String },
    #[command(about = "Moves every key of a pool under another name")]
    RenamePool { from: String, to: String },
    #[command(about = "Parks a key until the next monthly reset, or until `enable`")]
    Disable {
        fingerprint: String,
        #[arg(long, default_value_t = 402, help = "HTTP status seen at the refusal")]
        status: i16,
        #[arg(long, help = "Parked until `credential enable`")]
        until_enabled: bool,
    },
    #[command(about = "Brings a parked key back into its pool")]
    Enable { fingerprint: String },
    #[command(about = "Probes a tenant's key on its pool's route; a 402 parks it")]
    Probe { provider: String, tenant: String },
}

#[derive(Subcommand)]
enum Command {
    /// Déroule une chaîne planifiée (cron). Chaque étape a son propre délai de
    /// watchdog et un échec n'interrompt pas les suivantes ; la chaîne sort
    /// non-zéro après un `error!` récapitulatif.
    Chain {
        #[arg(value_enum)]
        kind: chain::ChainKind,
        /// Walks the plan without running a step: the branches on their threads, in their order,
        /// after the schema check. Takes no lock and writes nothing.
        #[arg(long)]
        plan: bool,
    },
    /// Sync incrémental des sources (opendata ZIP + Judilibre).
    Sync,
    /// Calcule les plages de dates Judilibre à synchroniser.
    JudilibreRanges,
    /// Analyse statistique d'un corpus local.
    Analyze,
    /// Applique les migrations Postgres.
    Migrate,
    #[command(about = "LLM credential pool: pour, name, read back what the base holds")]
    Credential {
        #[command(subcommand)]
        action: CredentialAction,
    },
    /// The decisions accounts submit at `/decision/contribute`, reviewed one by one.
    Submissions {
        #[command(subcommand)]
        action: SubmissionsAction,
    },
    /// Usage names written by hand, each with who wrote it and its reference, posed as
    /// `case_name_source = 'manual'`.
    Names {
        #[command(subcommand)]
        action: NamesAction,
    },
    /// Projette les renvois des analyses du Conseil d'État en relation de
    /// citation (`decision_renvoi`) et résout les cibles.
    Renvois,
    /// Remplit `alias_candidate` : surnoms d'arrêts et de lois minés depuis les
    /// renvois du Conseil d'État et la locution « dite loi ». N'active rien.
    AliasCandidats {
        /// N'extrait rien : relit les N candidats de tête, par exclusivité.
        #[arg(long, num_args = 0..=1, default_missing_value = "60")]
        revue: Option<i64>,
    },
    /// Matérialise le champ `legal_article.usage_terms` (sacs de n-grammes
    /// des contextes de citation + seeds curatés).
    UsageTerms {
        /// Nombre de chunks du pool (grain de progression et de répartition).
        #[arg(long, default_value_t = 32)]
        chunks: usize,
        /// Seuil de citations pour matérialiser un sac.
        #[arg(long, default_value_t = 10)]
        min_citations: i64,
        /// Connexions parallèles (le coût est I/O-bound : lecture TOAST des
        /// full_text échantillonnés).
        #[arg(long, default_value_t = 6)]
        workers: usize,
    },
    /// Writes the local archives into the base, `embed-missing` cutting the
    /// passages of what it writes.
    Ingest {
        /// Triage. `missing-hash` (default): skip an unchanged hash, and a file
        /// the manifest says is ingested. `all`: rereads everything and rewrites
        /// every decision, after a change of the pure pipeline.
        #[arg(long, value_enum, default_value_t = pipeline::IngestMode::MissingHash)]
        mode: pipeline::IngestMode,
    },
    /// Re-fetch ciblé de décisions Judilibre par id (`/decision`) puis ingest.
    /// Répare quelques décisions désynchronisées (ex. résurrection) sans reculer
    /// le watermark global.
    Refetch {
        /// Ids Judilibre à re-fetch (ex. `6a28fc8ecdc6046d47cb0167`).
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// The tribunaux administratifs' decisions and orders read in a month that no archive gives the base, from opendata.justice-administrative.fr's search API, each loaded under the uid its monthly archive's member would carry. Run by hand.
    OpendataByDecision {
        /// `YYYY-MM`.
        #[arg(long)]
        month: String,
        /// Lists each court and diffs against the base, without fetching a text.
        #[arg(long)]
        dry_run: bool,
    },
    /// Compares every id Judilibre serves with the base: fetches into the cache
    /// what the base lacks, tombstones what Judilibre answers 404 for, both
    /// for the next `ingest`.
    JudilibreReconcile {
        /// Without it, counts and writes nothing.
        #[arg(long)]
        apply: bool,
    },
    /// Ré-extrait les champs structurés depuis les payloads stockés.
    ReextractFields {
        /// Sonde : n'écrit RIEN, compte les lignes que la passe réécrirait
        /// (même comparaison NULL-safe que le skip-tuple de l'UPDATE) et les
        /// couches satellites qu'elle purgerait.
        #[arg(long)]
        dry_run: bool,
        /// Passe intégrale : TOUT le fonds `extract_version < 1000`, même déjà à
        /// la version courante — c'est le relink hebdomadaire (un texte nouveau au
        /// catalogue attire ses citations anciennes ; le skip des sets de citations
        /// inchangés borne les écritures au delta).
        #[arg(long, conflicts_with_all = ["jurisdiction_type", "jurisdiction_code", "citing_ref_uid"])]
        full: bool,
        /// Cible des `jurisdiction_type` (CSV, ex. `CNDA,CEDH,CJUE,CONSTIT,TC`) à
        /// re-extraire **quelle que soit la `extract_version`** (sans bump global).
        /// Pour activer un comportement d'extraction nouveau sur un sous-ensemble.
        /// Vide = comportement par défaut (toutes les versions divergentes).
        #[arg(long, value_delimiter = ',')]
        jurisdiction_type: Vec<String>,
        /// Courts (`decisions.jurisdiction_code`, CSV, e.g. `tj_papeete,ca_papeete`)
        /// to re-extract whatever their `extract_version`, as `--jurisdiction-type`
        /// does for a whole order of courts.
        #[arg(long, value_delimiter = ',', conflicts_with = "jurisdiction_type")]
        jurisdiction_code: Vec<String>,
        /// Champs à re-extraire (CSV, ex. `legal_references`). Vide = tous les
        /// champs ré-extractibles. Restreindre à `legal_references` ne ré-écrit
        /// que les citations (via `replace_citations`), sans toucher les colonnes.
        #[arg(long, value_delimiter = ',')]
        field: Vec<String>,
        /// Cible les décisions **citant** ce texte (`ref_text_uid`), quelle que
        /// soit la `extract_version`. Pour rejouer extract+link sur le seul gisement
        /// d'un instrument, sans bump global.
        #[arg(long)]
        citing_ref_uid: Option<String>,
        /// Expression BM25 sur le texte (`parse_with_field`, termes pliés sans
        /// accent : `pourvoi`, `"decision deferee"`), avec
        /// `--jurisdiction-type` : ne repasse que le gisement du littéral.
        #[arg(long, requires = "jurisdiction_type")]
        text_query: Option<String>,
        /// The decisions whose fields come from several provenances, whatever
        /// their `extract_version`.
        #[arg(long, conflicts_with_all = ["full", "jurisdiction_type", "jurisdiction_code", "citing_ref_uid"])]
        several_provenances: bool,
        /// Concurrent workers = simultaneous DB connections (each one runs
        /// fetch, extract and write in parallel). This is the pressure lever on the
        /// database: empty = 3, gentle on a prod that serves traffic; the nightly
        /// chain asks for 8, and a pass in a hurry can go as high.
        #[arg(long)]
        workers: Option<usize>,
    },
    /// Replays the room resolution on the stored seat, without parsing:
    /// rewrites `seat_paths` where the court vocabulary moved.
    ResolveSeats {
        /// Counts the rows that would change, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Derives `formation_paths` from the stored seat paths and bench axes,
    /// without parsing.
    ResolveFormations {
        /// Counts the rows that would change and prints each path's decisions,
        /// writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Re-chunks and re-embeds from the stored text and its summary, on the
    /// local embedder, the decisions whose passages lack an embedding, were
    /// never cut, or were embedded before their summary.
    EmbedMissing {
        /// Bounds the decisions visited (default: all).
        #[arg(long)]
        limit: Option<usize>,
        /// Also every decision below `EMBED_VERSION` or embedded behind another
        /// summary than its text's.
        #[arg(long)]
        stock: bool,
        /// `k/n`: only the decisions with `id % n == k`, one machine each.
        #[arg(long, value_parser = pipeline::parse_shard, default_value = "0/1")]
        shard: (i64, i64),
        /// Only the decisions the site shows each of whose texts the passages read
        /// carries a summary at its generation, a collage or the court's own.
        #[arg(long)]
        summarised: bool,
        /// The French courts first, then the CEDH, then the rest, each newest
        /// first, where the queue otherwise runs by id.
        #[arg(long)]
        by_jurisdiction: bool,
        /// Only the decisions whose passages read more than one text.
        #[arg(long)]
        multilingual: bool,
        /// With `--summarised`, a summary of any generation passes.
        #[arg(long, requires_all = ["stock", "summarised"])]
        any_generation: bool,
        /// Only the decisions whose seat paths hold this one, `CA` for Canada's courts.
        #[arg(long)]
        seat: Option<String>,
        /// Starts no batch after this many seconds, writes those in flight and
        /// ends with success.
        #[arg(long = "stop-after", value_name = "SECS")]
        stop_after: Option<u64>,
    },
    /// Cuts and embeds the parliamentary passages with a text and no vector, the newest documents' first.
    EmbedParliament {
        /// Bounds the passages visited (default: all).
        #[arg(long)]
        limit: Option<usize>,
        /// On the local hosts alone.
        #[arg(long)]
        stock: bool,
        /// Starts no batch after this many seconds, writes those in flight and ends with success.
        #[arg(long = "stop-after", value_name = "SECS")]
        stop_after: Option<u64>,
    },
    /// Cuts and embeds the article versions the norms search reads whose
    /// passages are missing or were cut from another version of their text.
    EmbedNorms {
        /// Bounds the versions visited (default: all).
        #[arg(long)]
        limit: Option<usize>,
        /// On the local hosts alone.
        #[arg(long)]
        stock: bool,
        /// The texts of 4 MiB or more too, whose cut can outlast a daily step.
        #[arg(long)]
        whole: bool,
        /// The parliamentary questions, into their own table, instead of the norms.
        #[arg(long)]
        questions: bool,
        /// Starts no batch after this many seconds, writes those in flight and
        /// ends with success.
        #[arg(long = "stop-after", value_name = "SECS")]
        stop_after: Option<u64>,
    },
    /// Cuts and embeds the JORF issues whose acts changed since their
    /// passages were cut.
    EmbedPublications {
        /// Bounds the issues visited (default: all).
        #[arg(long)]
        limit: Option<usize>,
        /// On the local hosts alone, never on Cloudflare.
        #[arg(long)]
        stock: bool,
        /// Starts no issue after this many seconds, writes those in flight and
        /// ends with success.
        #[arg(long = "stop-after", value_name = "SECS")]
        stop_after: Option<u64>,
    },
    /// Purge les liens de réversion (reverses).
    PurgeReverses,
    /// Withdraws a decision at its address: no ingest writes it back until the
    /// withdrawal is lifted.
    Withdraw {
        /// The `public_id`, last segment of the decision's URL.
        public_id: String,
        /// Why, kept with the address.
        #[arg(long, required_unless_present = "lift")]
        reason: Option<String>,
        /// Lifts the withdrawal instead.
        #[arg(long, conflicts_with = "reason")]
        lift: bool,
    },
    /// Génère les résumés LLM manquants.
    GenerateSummaries {
        #[arg(long)]
        limit: Option<usize>,
        /// Also rewrites the summaries of French texts below their generation. A text
        /// in another language keeps the summary it has, which may be French.
        #[arg(long)]
        refresh_stale: bool,
        #[arg(
            long,
            help = "Sert d'abord les décisions les plus citées dans le fonds, à partir de ce nombre de citations"
        )]
        cited_min: Option<i32>,
        /// Serves supreme courts first, then appeal, then first instance, most recent first in each.
        #[arg(long, conflicts_with = "cited_min")]
        by_jurisdiction: bool,
        /// The same order backwards, first instance and oldest first: a second
        /// run that never meets the first.
        #[arg(long, requires = "by_jurisdiction")]
        reverse: bool,
        /// Models this run spends; the chain's when absent.
        #[arg(long = "model", value_enum)]
        models: Vec<summary::Model>,
        /// Credentials this run may spend, by tenant or fingerprint; every live one when absent.
        #[arg(long = "account")]
        accounts: Vec<String>,
        /// Jurisdiction types the cited or tiered order takes, `CC` and `CE` for the
        /// supreme courts; every one when absent.
        #[arg(long = "jurisdiction")]
        jurisdictions: Vec<String>,
        /// Only the decisions with a usage name (`decisions.case_name`), on the cited
        /// or tiered order.
        #[arg(long)]
        named: bool,
        /// Only the texts in these languages, `de,it`; every language a summary is
        /// written in when absent.
        #[arg(long, value_delimiter = ',', value_parser = parse_summary_lang)]
        langs: Vec<String>,
        /// Then writes, in this language, the reader summary of each read text in
        /// another language that has none.
        #[arg(long, value_parser = parse_summary_lang)]
        reader: Option<String>,
        /// Takes no new decision after this many seconds, writes the calls in flight
        /// and ends with success.
        #[arg(long = "stop-after", value_name = "SECS")]
        stop_after: Option<u64>,
        /// Calls each model's pool holds in flight at most.
        #[arg(long = "max-in-flight", value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
        max_in_flight: Option<u16>,
    },
    /// Moves the French summaries of the texts in another language than French to
    /// their French reader summary, and requeues the decisions embedded behind them.
    MoveReaderSummaries {
        #[arg(long, default_value_t = 5_000)]
        batch: i64,
    },
    /// Overwrites the summary of the decisions whose court has since published its
    /// own commentary, pasted rather than generated.
    /// The CJUE's and the CEDH's own summaries come with it, every year swept.
    UpgradeSummariesCommentaries {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Passes back through the current engines what a retired engine wrote, collage or
    /// rewrite, one jurisdiction at a time. Selects on `decisions.summary_engine`, the
    /// text having changed without its generation moving: `--refresh-stale` would
    /// take the whole stale corpus along.
    RecollageSummaries {
        /// Engine whose summaries are taken back, 27 for a
        /// court's summary pasted whole.
        #[arg(long)]
        from_engine: i16,
        /// Jurisdiction type, `CE` for the Conseil d'État. All of them by default.
        #[arg(long)]
        jurisdiction: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
        /// Models this run spends; the chain's when absent.
        #[arg(long = "model", value_enum)]
        models: Vec<summary::Model>,
    },
    /// Haiku through the Message Batches API: collects the batches that have ended,
    /// then submits up to `--limit` stale decisions in jurisdiction order.
    SummaryBatch {
        #[arg(long)]
        limit: Option<usize>,
        /// First instance and oldest first.
        #[arg(long)]
        reverse: bool,
        /// Polls until no batch is left open.
        #[arg(long)]
        wait: bool,
        /// Only the decisions of this jurisdiction type, `COUR_APPEL`, repeatable.
        #[arg(long = "jurisdiction")]
        jurisdictions: Vec<String>,
        /// A file of decision ids, one per line, this run never submits.
        #[arg(long)]
        skip: Option<std::path::PathBuf>,
    },
    /// Replays the deterministic cleaning of `lj-core` over the stored summaries.
    /// Idempotent, a no-op in steady state; to be run after that cleaning gains a
    /// rule, which leaves the stock carrying what it now refuses.
    RecleanSummaries,
    /// Writes what a summary run would send for the decisions of a bench file.
    SummaryInputs {
        bench: std::path::PathBuf,
        out: std::path::PathBuf,
    },
    /// Turns a bench's raw answers into what the store would hold.
    SummaryFinish {
        #[arg(value_enum)]
        answer: summary::Answer,
        inputs: std::path::PathBuf,
        answers: std::path::PathBuf,
        out: std::path::PathBuf,
    },
    /// Recompute des arrays légaux dénormalisés depuis `legal_citation`
    /// (réparation). Idempotent, lots autocommit ; en régime normal l'écrivain
    /// de citations tient les arrays à jour.
    ResyncLegalArrays,
    /// Instantané unique du fonds : enchaîne les trois recomptes que rien ne
    /// tient à l'écriture, compteurs par juridiction, référentiel `chamber` et
    /// `corpus_counts`. Idempotent ; planifié dans la chaîne quotidienne.
    Precompute,
    /// Recompte `jurisdiction_year_counts` depuis `decisions` : les compteurs
    /// que lisent les hubs juridiction et les nombres de pages du sitemap.
    /// Idempotent.
    ResyncJurisdictionCounts,
    /// Recompte `corpus_counts` : total et facettes du fonds entier que sert le
    /// mode parcours, et les trois totaux de la page d'accueil. Idempotent.
    ResyncCorpusCounts,
    /// Re-key one-shot du namespace cnb: vers l'identité CNBF : ponte les uids
    /// legacy {barreau}:{nom}-{prenom} vers cnb:{avCnbfCode} (snapshot courant),
    /// purge les entités pieds de fichier, réhydrate les liens danglants.
    /// Dry-run par défaut ; préalable au premier reload upsert de
    /// `registries avocats`.
    RekeyCnb {
        /// Écrit réellement (sans ce flag : plan + compteurs, aucune écriture).
        #[arg(long)]
        apply: bool,
    },
    /// Rejeu des snapshots CNB publiés depuis 2022 : plie la présence observée
    /// en spans d'activité (come and go) et le siren de structure en arêtes
    /// d'affiliation datées, sous la provenance `cnb-hist`. Recalcule ses
    /// évidences en entier à chaque run et remplace les précédentes. Dry-run par
    /// défaut.
    CnbHistory {
        /// Écrit réellement (sans ce flag : plan + compteurs, aucune écriture).
        #[arg(long)]
        apply: bool,
    },
    /// Affiliations avocat ↔ cabinet dérivées des appositions des décisions,
    /// sous la provenance `decision` : couples `firm_ord` dont les deux bouts
    /// sont résolus, attestés par ≥ 2 décisions distinctes. Fonction du corpus —
    /// recalcule en entier à chaque run. Dry-run par défaut.
    DeriveAffiliations {
        /// Écrit réellement (sans ce flag : compteurs, aucune écriture).
        #[arg(long)]
        apply: bool,
    },
    /// A journal-only country's article states derived from its amending
    /// acts, replacing the jurisdiction's in `legal_article_derived`.
    DeriveArticleStates {
        /// `legal_text.jurisdiction` of the country (MG, DJ).
        jurisdiction: String,
        /// Write; without it, the counts alone.
        #[arg(long)]
        apply: bool,
    },
    /// Filet unique de dérive : enchaîne tous les filets du régime « dérivé à
    /// l'écriture » — rôles de textes + dénorm articles, arrays légaux,
    /// liens/citations pendants. Idempotent, ~no-op en régime ; planifié en fin
    /// de chaîne dominicale. Le volet parties vit dans `parties-relink`.
    Reconcile,
    /// Génère les sitemaps et les publie en base (servis par lj-server).
    Sitemap {
        /// Construit les sitemaps sans les écrire en base (vérification locale).
        #[arg(long)]
        dry_run: bool,
    },
    /// Pousse les URLs modifiées via IndexNow.
    Indexnow {
        /// Pousse les décisions dont updated_at est plus récent que N heures.
        #[arg(long, default_value_t = 24.0)]
        since_hours: f64,
        /// Borne dure sur le nombre d'URLs soumises (évite de flooder IndexNow).
        #[arg(long, default_value_t = 10_000)]
        max_urls: usize,
    },
    /// Pings IndexNow with the former host's addresses, a day's share at a time: the pages
    /// Bing reports traffic for, then the decision indexes, the norm indexes and the norm
    /// pages. The first run reads Bing's pages, so it runs on the host.
    IndexnowFormer {
        /// Addresses pinged by this run.
        #[arg(long, default_value_t = 10_000)]
        limit: usize,
        /// Prints what would be pinged, pings nothing and records nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Refreshes the disposable mail domains no account opens on.
    DisposableDomains,
    /// Ingère un stock ou un incrément LEGI (référentiel versionné) depuis un
    /// `tar.gz` bulk DILA local (`Freemium_legi_global_*.tar.gz` ou incrément
    /// `LEGI_*.tar.gz`, téléchargé hors-bande).
    Legi {
        /// Chemins locaux des archives `tar.gz` LEGI, dans l'ordre chronologique.
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
        /// Restricts the pass to these text cids, repeatable. A named pass reads each
        /// archive whole and applies no suppression list.
        #[arg(long = "text")]
        textes: Vec<String>,
        /// The archives predate what the base holds, so differing bytes never win:
        /// set it to replay an old global stock, never to feed increments.
        #[arg(long = "stock-ancien")]
        stock_ancien: bool,
    },
    /// Audits a text's chronicles: compares the versions the `VERSIONS` block of
    /// the LEGI files declares to the ones we hold, and qualifies each missing one
    /// (file present, named by a suppression list, or never delivered). Read only.
    AuditLegiVersions {
        /// Cid of the audited text (`LEGITEXT000006073189` = code de la sécurité sociale).
        #[arg(long, required = true)]
        text: String,
        /// LEGI `tar.gz` archives to read (global stock, then increments).
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
    },
    /// Re-applies, from its latest delivered file in the DILA cache, every LEGI and
    /// KALI version the base holds at more than one start date (entry into force
    /// postponed, unknown date fixed later): the delivered date stays, the others
    /// go, the ends they capped reopen. Counts only, unless `--apply`.
    RedateDilaVersions {
        /// Writes (without it: counters, no write).
        #[arg(long)]
        apply: bool,
    },
    /// Deletes the LEGI versions whose text reads « en cours de traitement », and
    /// reopens the JO rows they closed. Counts only, unless `--apply`.
    LegiDropPlaceholders {
        /// Writes (without it: counters, no write).
        #[arg(long)]
        apply: bool,
    },
    /// Sync incrémental LEGI : télécharge les incréments `LEGI_*.tar.gz`
    /// postérieurs au watermark puis les ingère (le stock global se bootstrape
    /// hors-bande via `legi <path>`). Idempotent.
    SyncLegi,
    /// Backfill du graphe `legal_link` : streame des tarballs DILA locaux
    /// (stock global puis incréments, LEGI et/ou KALI, dans l'ordre
    /// chronologique) et remplace les arêtes `<LIENS>` par propriétaire, sans
    /// upsert d'articles (hors gate `content_checksum`). Rejouable ; purge les
    /// arêtes orphelines en fin de run.
    BackfillLinks {
        /// Archives `tar.gz` DILA, dans l'ordre chronologique.
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
    },
    /// Backfill de l'arbre structurel `legal_toc_edge` : streame des tarballs
    /// LEGI locaux (stock global puis incréments, ordre chronologique) et
    /// remplace les arêtes `TEXTELR`/`SECTION_TA` par propriétaire, hors gate
    /// `content_checksum`. Rejouable ; purge les arbres orphelins en fin de run.
    BackfillToc {
        /// Archives `tar.gz` LEGI, dans l'ordre chronologique.
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
    },
    /// Backfill des métadonnées de textes : rejoue l'upsert `legal_text` +
    /// `upcoming_versions` depuis les `TEXTE_VERSION` des tarballs LEGI locaux.
    /// Rejouable.
    BackfillTextes {
        /// Archives `tar.gz` LEGI, dans l'ordre chronologique.
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
    },
    /// Names the language of the Flemish, Dutch and cantonal texts written before their loaders
    /// named it; counts without `--apply`. Idempotent.
    BackfillTextLanguages {
        #[arg(long)]
        apply: bool,
    },
    /// Ingère un stock ou un incrément KALI (conventions collectives
    /// nationales, bulk DILA) depuis un `tar.gz` local
    /// (`Freemium_kali_global_*.tar.gz` ou incrément `KALI_*.tar.gz`).
    /// KALICONT → `legal_text`, KALIARTI → `legal_article` (ancrés sur la
    /// convention). Idempotent.
    Kali {
        /// Chemins locaux des archives `tar.gz` KALI, dans l'ordre chronologique.
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
        /// Restricts the pass to these container cids, repeatable. A named pass reads
        /// each archive whole and applies no suppression list.
        #[arg(long = "text")]
        textes: Vec<String>,
        /// The archives predate what the base holds, so differing bytes never win:
        /// set it to replay an old global stock, never to feed increments.
        #[arg(long = "stock-ancien")]
        stock_ancien: bool,
    },
    /// Sync incrémental KALI : cold start télécharge le stock global puis les
    /// incréments `KALI_*.tar.gz` postérieurs au watermark, chacun ingéré.
    /// Idempotent.
    SyncKali,
    /// Fait passer les conventions collectives à la clé qualifiée par la pièce :
    /// requalification sur place puis entrée des articles que l'ancienne clé
    /// refusait, un lot de recueils par passage. Reprenable et idempotent.
    RequalifierKali {
        /// Recueils traités par passage. Borne la mémoire du parcours du cache.
        #[arg(long, default_value_t = 200)]
        lot: i64,
    },
    /// Daily harvest of the procurement fond of the notices pot: the 14 channels (BOAMP
    /// Opendatasoft, TED, 11 buyer-profile engines, and the press file when there is one) listed
    /// whole, reconciled into canonical rows, upserted. Nothing stamped or deleted: the harvest
    /// writes only what it sees, and the live window is computed at read time. Idempotent.
    Annonces {
        #[arg(
            long,
            default_value_t = lj_sources_annonces::centraledesmarches::FENETRE_JOURS,
            help = "Jours de publication parcourus chez la Centrale des marchés. Le défaut borne la quotidienne à ce qui a paru depuis la veille ; un rattrapage manuel l'élargit, à 14 pages par jour demandé."
        )]
        centrale_jours: i32,
        #[arg(
            long,
            help = "Reprend les tenants silencieux depuis sept nuits, que la quotidienne écarte. Réservé à l'hebdomadaire : une plateforme rendue est ainsi retrouvée en sept jours au pire, sans que la quotidienne paie ses sondes tous les soirs."
        )]
        relancer_muets: bool,
    },
    /// Mesure la complétude de la moisson des plateformes : les consultations
    /// ouvertes que seuls les canaux de publication portent (BOAMP, TED,
    /// presse), classées par tenant et par cause — tenant non recensé, moteur
    /// non connecté, ou faux négatif d'un connecteur. Rapport pur, n'écrit rien.
    AnnoncesCouverture {
        /// Tenants détaillés dans le rapport, les plus gros d'abord.
        #[arg(long, default_value_t = 40)]
        limite: usize,
    },
    /// Backfill de l'historique BOAMP dans le fond `marche` : mois par mois,
    /// les avis de marché puis les résultats de la même fenêtre, depuis 2010.
    /// Manuel, jamais planifié. Idempotent et reprenable : relancer sur une
    /// fenêtre déjà passée ne réécrit rien.
    AnnoncesBackfill {
        /// Premier mois inclus (`YYYY-MM-DD`, ramené au 1er du mois). Défaut :
        /// 2010-01-01, le plancher du dataset. Après une coupure, reprendre au
        /// dernier `mois` du journal.
        #[arg(long)]
        depuis: Option<String>,
        /// Borne de fin exclue (`YYYY-MM-DD`).
        #[arg(long)]
        jusqu: String,
    },
    /// Fills the description, the lots, the award criteria and the estimated
    /// value on rows already written, by re-reading the BOAMP export month by
    /// month. Touches neither identity nor channels. Manual, never scheduled.
    AnnoncesContenu {
        /// First month included (`YYYY-MM-DD`, pulled back to the 1st). Defaults
        /// to 2010-01-01, the floor of the dataset.
        #[arg(long)]
        depuis: Option<String>,
        /// Excluded end bound (`YYYY-MM-DD`).
        #[arg(long)]
        jusqu: String,
    },
    /// Enriches the open notices from their detail page: the CPV code and the procedure, which the
    /// 11 buyer-profile engines do not carry in their listing. A derived queue (open, without a
    /// `detail` block, outside the BOAMP channel), one page per notice, once in its life. Daily.
    /// Idempotent.
    AnnoncesEnrichir {
        /// Pages tirées au plus par run.
        #[arg(long, default_value_t = 2_000)]
        limite: i64,
        /// Minutes accordées à chaque moteur. Le défaut borne la quotidienne ; un
        /// rattrapage manuel monte le plafond pour vider une file rationnée d'une
        /// traite, à la cadence de son hôte.
        #[arg(long, default_value_t = 15)]
        budget_min: u64,
        /// Rattrapage : tire les annonces sans libellé d'acheteur au lieu des
        /// non visitées. Rouvre les fiches lues avant que leur extracteur ne
        /// sache lire l'acheteur (Atexo). Manuel, jamais planifié.
        #[arg(long, default_value_t = false)]
        sans_acheteur: bool,
        #[arg(
            long,
            default_value_t = false,
            help = "Rattrapage : tire les annonces sans zone au lieu des non visitées. Rouvre les fiches lues avant que leur extracteur ne sache lire le lieu d'exécution. Manuel, jamais planifié."
        )]
        sans_zone: bool,
        #[arg(
            long,
            default_value_t = false,
            help = "Rattrapage : tire les annonces sans description ni lots ni critères ni montant au lieu des non visitées. Rouvre les fiches lues avant que leur extracteur ne sache lire le contenu de l'avis. Manuel, jamais planifié."
        )]
        sans_contenu: bool,
    },
    #[command(
        about = "Pose les attributions que déclarent les données essentielles de la commande publique",
        long_about = "Pose les attributions que déclarent les données essentielles de la commande publique. Quotidien. Sort sans rien télécharger quand le catalogue sert les trois dates de publication de la dernière passe écrite et qu'aucune fenêtre plus large n'est demandée. Idempotent."
    )]
    AnnoncesDecp {
        #[arg(
            long,
            help = "Début de la fenêtre de notification (`YYYY-MM-DD`). Le défaut couvre les 180 derniers jours, ce qu'une passe quotidienne rattrape du retard que les acheteurs prennent à déclarer ; un rattrapage manuel remonte à 2018, où commence l'obligation."
        )]
        depuis: Option<String>,
        #[arg(
            long,
            default_value_t = false,
            help = "Écrit les attributions. Sans ce drapeau, la commande compte et montre ce qu'elle poserait."
        )]
        applique: bool,
    },
    /// Recense les profils d'acheteurs cités par les avis BOAMP actifs et les
    /// classe par moteur (`profil_acheteur`) — les moteurs multi-tenants
    /// (Atexo, Safetender, Modula) en dépendent pour savoir quels hôtes énumérer.
    /// Hebdomadaire. Idempotent.
    AnnoncesDiscover,
    #[command(
        about = "Sonde les liens que les listes affichent et classe ce que la porte sert",
        long_about = "Tire un échantillon des liens que les listes affichent, ouvre chacun et classe ce que la porte sert : le fichier, le formulaire de retrait, la fiche, l'accueil de la plateforme, un rationnement de l'appelant, un lien mort. Verdict du jour dans `annonce_lien_sonde`. Quotidien. Idempotent."
    )]
    AnnoncesSonderLiens {
        #[arg(
            long,
            default_value_t = 8,
            help = "Liens tirés par moteur et par nature de lien"
        )]
        par_moteur: i64,
    },
    /// Tient le stock `marche` en conformité : chaque ligne orpheline (uid
    /// abandonné par un re-groupage, plus aucun canal) est résolue par ses
    /// `details.liens` vers la ligne qui porte aujourd'hui ses canaux, puis
    /// absorbée (redirection 301 + suppression). Étape quotidienne de la chaîne.
    /// Idempotent.
    AnnoncesRegulariser {
        /// Réapplique aussi les règles de forme (titres, acheteurs, lots
        /// d'attribution) à tout le stock — le filet hebdomadaire qui porte
        /// une règle nouvelle au stock clos, que la moisson ne revisite pas.
        #[arg(long)]
        formes: bool,
    },
    /// Va chercher sur la plateforme, par la référence de marché que l'avis
    /// publie, les consultations des lignes `marche` ouvertes qui n'ont que la
    /// racine d'un hôte. L'énumération d'une instance et son index de recherche
    /// ne couvrent pas le même ensemble : une consultation absente de
    /// la liste sort de la recherche. Les lignes trouvées entrent par le chemin
    /// d'écriture de la moisson ; c'est `annonces-jumeler` qui les rattache.
    /// **Dry-run par défaut**. Idempotent.
    AnnoncesResoudre {
        /// Écrit réellement les lignes trouvées. Sans ce flag : dry-run.
        #[arg(long)]
        applique: bool,
        /// Plafond de références interrogées (0 = pas de plafond).
        #[arg(long, default_value_t = 0)]
        limite: i64,
    },
    /// Fusionne par leur jumelle les lignes `marche` ouvertes que seul le
    /// BOAMP publie et dont l'avis déclare une plateforme de dépôt **sans
    /// identifiant de dossier** : sans clé de jointure, la seule attache est
    /// l'annonce que cette plateforme publie sous les mêmes titre et acheteur.
    /// La ligne plateforme est l'élue, la ligne BOAMP est absorbée (redirection
    /// 301 + suppression). **Dry-run par défaut** : sans `--applique`, la passe
    /// journalise les paires et n'écrit rien. Idempotent.
    AnnoncesJumeler {
        /// Applique réellement les fusions (write). Sans ce flag : dry-run.
        #[arg(long)]
        applique: bool,
    },
    /// Ingère un export JSONL `bofip-vigueur` local (doctrine fiscale DGFiP) :
    /// document BOI → `legal_text` (nature=BOFIP, préambule en `body`), §
    /// numérotés → `legal_article`. Idempotent (snapshot : purge des versions/§
    /// hors export).
    Bofip {
        /// Chemin local de l'export `bofip-vigueur.jsonl`.
        #[arg(required = true)]
        path: std::path::PathBuf,
    },
    /// Sync BOFiP : re-télécharge l'export open data `bofip-vigueur`
    /// (data.economie.gouv.fr, snapshot des publications en vigueur) puis
    /// l'ingère. Idempotent.
    SyncBofip,
    /// The BOFiP documents of the last export whose comments are withdrawn, at most `limit` of them: each one's last version before the withdrawal read from the site, its paragraphs closed the day before.
    SyncBofipRetired {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// The Bulletin officiel de la sécurité sociale: every rubric a text of the norms, each numbered paragraph an article, every version the site's history offers kept.
    SyncBoss {
        /// Reads and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Sync du fond DILA CIRCULAIRES : stocks 2009-2014 + abrogations
    /// historiques + flux chronologiques (last-write-wins par ID) →
    /// `legal_text` nature=CIRCULAIRE (métadonnées + résumé ; corps = passe
    /// séparée sync-circulaires-bodies). Reprend au dernier fichier ingéré
    /// (manifest). Idempotent.
    SyncCirculaires,
    /// The circulaires' bodies: the PDF stocks and the feeds' companion PDFs
    /// (last write wins per id) → the `body` piece, native `pdftotext`, cache-first
    /// Mistral OCR for a scan. Resumes at the last tarball replayed (PDF manifest).
    /// Idempotent.
    SyncCirculairesBodies {
        /// Reads the scans on the OCR keys whose tenant starts with this, every key otherwise.
        #[arg(long)]
        ocr_tenant: Option<String>,
    },
    /// The pages and PDFs curated texts were cut from, fetched again: one that changed since the last probe is warned, its texts to curate again.
    ProbeCurated,
    /// Morocco's Bulletin officiel scans: each issue of an edition dated within the years read by the OCR, its PDF and Mistral's answer kept in the bucket, oldest first. An issue already read whose PDF the bucket lacks has it fetched alone.
    SyncBoMa {
        #[arg(long, value_parser = lj_sources::sgg::BoEdition::parse)]
        edition: lj_sources::sgg::BoEdition,
        #[arg(long)]
        from: i32,
        #[arg(long)]
        to: i32,
        /// Stops once this many pages are read.
        #[arg(long, default_value_t = 8000)]
        pages: usize,
        /// The pages read a minute, on average over the run.
        #[arg(long, default_value_t = 10)]
        per_minute: u64,
        /// Reads on the OCR keys whose tenant starts with this, every key otherwise.
        #[arg(long)]
        ocr_tenant: Option<String>,
    },
    /// Morocco's Bulletin officiel, French edition: each issue of the years the base lacks, its PDF kept in the bucket, read from its text layer or from the answer `sync-bo-ma` kept, then cut into its acts, each a publication of its issue and, when the base lacks it, a text.
    SyncBoMaActs {
        #[arg(long)]
        from: i32,
        #[arg(long)]
        to: i32,
        /// The issues to read alone, by their numbers, `7558,7554-bis`, written or not.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Cuts and reports, writes nothing to the base.
        #[arg(long)]
        dry_run: bool,
        /// Writes one tab-separated line per act to this file.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
    },
    /// Algeria's Journal officiel from joradp.dz: each issue of the years the base lacks kept in the bucket; in French read from its text layer or by the OCR and cut into its acts, each a publication of its issue and, when the base lacks it, a text; in Arabic read by the OCR, each act paired with the French one and a text's articles given their Arabic.
    SyncJoradp {
        /// The edition read: `fr`, or `ar`, the authentic one, read by the OCR and hung on the French edition's acts.
        #[arg(long, default_value = "fr", value_parser = ["fr", "ar"])]
        edition: String,
        #[arg(long)]
        from: i32,
        #[arg(long)]
        to: i32,
        /// The issues to read alone, `<year>/<number>`, comma-separated, written or not.
        #[arg(long, value_delimiter = ',', value_parser = pipeline::joradp_issue)]
        only: Vec<(i32, u32)>,
        /// Stops reading scans once the OCR has read this many pages; 0 reads only the text layers and the answers the bucket holds.
        #[arg(long, default_value_t = 0)]
        pages: usize,
        /// Reads on the OCR keys whose tenant starts with this, every key otherwise.
        #[arg(long)]
        ocr_tenant: Option<String>,
        /// Cuts and reports, writes nothing to the base.
        #[arg(long)]
        dry_run: bool,
        /// Writes one tab-separated line per act to this file.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
    },
    /// Senegal's Journal officiel from Vie-Publique.sn: each issue of the years read by the OCR, Mistral's answer kept in the bucket, oldest first, then cut into its acts, each a publication of its issue and, when the base lacks it, a text.
    SyncJors {
        #[arg(long)]
        from: i32,
        #[arg(long)]
        to: i32,
        /// The site's document ids to read alone, comma-separated.
        #[arg(long, value_delimiter = ',')]
        only: Vec<u64>,
        /// Cuts again the issues the base holds.
        #[arg(long)]
        recut: bool,
        /// Stops reading once this many pages are read; 0 cuts only the issues the bucket holds.
        #[arg(long, default_value_t = 8000)]
        pages: usize,
        /// The pages read a minute, on average over the run.
        #[arg(long, default_value_t = 10)]
        per_minute: u64,
        /// Reads on the OCR keys whose tenant starts with this, every key otherwise.
        #[arg(long)]
        ocr_tenant: Option<String>,
        /// Cuts and reports, writes nothing to the base.
        #[arg(long)]
        dry_run: bool,
        /// Writes one tab-separated line per act to this file.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
    },
    /// The Journal officiel of Mali's or Mauritania's Secrétariat général du gouvernement: the issues the base lacks, newest first, each file kept in the bucket and read from its text layer or, for a scan, by the OCR, then cut into its acts, each a publication of its issue and, when the base lacks it, a text.
    SyncJoSgg {
        #[arg(value_enum)]
        country: pipeline::JoSggCountry,
        /// Every listing page rather than the first one.
        #[arg(long)]
        stock: bool,
        #[arg(long)]
        from: Option<i32>,
        #[arg(long)]
        to: Option<i32>,
        /// The issues to read alone, by key, comma-separated: `2016-42,2016-10-SP`.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Cuts again the issues the base holds, from the files and answers the bucket keeps.
        #[arg(long)]
        recut: bool,
        /// Issues cut at most.
        #[arg(long)]
        limit: Option<usize>,
        /// Stops reading scans once the OCR has read this many pages; 0 reads none.
        #[arg(long, default_value_t = 8000)]
        pages: usize,
        /// Reads on the OCR keys whose tenant starts with this.
        #[arg(long, default_value = "Ocr")]
        ocr_tenant: String,
        /// Cuts and reports, writes nothing to the base.
        #[arg(long)]
        dry_run: bool,
        /// Writes one tab-separated line per act to this file.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
    },
    /// Togo's Journal officiel from jo.gouv.tg: each issue of the years, oldest first, its file kept in the bucket, its text the site's OCR or, for an issue the site has not read, ours, cut into the acts the site's index names, each a publication of its issue and, when it lays down rules the base lacks, a text.
    SyncJoTg {
        #[arg(long)]
        from: i32,
        #[arg(long)]
        to: i32,
        /// The site's issue ids to read alone, comma-separated.
        #[arg(long, value_delimiter = ',')]
        only: Vec<u64>,
        /// Cuts again the issues the base holds.
        #[arg(long)]
        recut: bool,
        /// Stops reading the issues the site has not read once our OCR has read this many pages; 0 reads none.
        #[arg(long, default_value_t = 2000)]
        pages: usize,
        /// Reads on the OCR keys whose tenant starts with this.
        #[arg(long, default_value = "Ocr")]
        ocr_tenant: String,
        /// Cuts and reports, writes nothing to the base.
        #[arg(long)]
        dry_run: bool,
        /// Writes one tab-separated line per act to this file.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
    },
    /// Tunisia's Journal officiel from jort.tn: each issue of the years the base does not hold in the edition, its PDF kept in the bucket, cut into its acts, each a publication of its issue and, when the base lacks it, a text. The French edition is read from jort.tn's OCR markdown; the Arabic, for the issues jort.tn serves no French of, by the OCR.
    SyncJort {
        #[arg(long, value_enum, default_value = "fr")]
        language: pipeline::JortLanguage,
        #[arg(long)]
        from: i32,
        #[arg(long)]
        to: i32,
        /// The issues to cut alone, `<year>-<number>` comma-separated, held or not.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Stops before an issue once the run has lasted this many minutes.
        #[arg(long)]
        minutes: Option<u64>,
        /// Cuts and reports, writes nothing to the base.
        #[arg(long)]
        dry_run: bool,
        /// Writes one tab-separated line per act to this file.
        #[arg(long)]
        report: Option<std::path::PathBuf>,
        /// The Arabic edition reads on the OCR keys whose tenant starts with this.
        #[arg(long, default_value = "Ocr")]
        ocr_tenant: String,
    },
    /// Ministerial bulletins: every act each ministry published on its own site, a publication of its bulletin and, when it applies, a norm, its PDF kept in the bucket. Lists the current and previous year.
    SyncBulletins {
        /// One site only.
        #[arg(long, value_parser = lj_sources::bulletins::BulletinSite::parse)]
        site: Option<lj_sources::bulletins::BulletinSite>,
        /// Every year the site serves, and the files of the texts written before they were kept.
        #[arg(long)]
        full: bool,
        /// Lists and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Every object of the bucket compressed: each one neither zstd nor a format that compresses itself is put again by zstd at `<key>.zst`, read back, renamed in the rows naming it, then deleted; a page a source served in place of a PDF is deleted.
    BucketCompress {
        /// Without it, counts them and writes nothing.
        #[arg(long)]
        apply: bool,
    },
    /// A curated text's PDF in the bucket read by the OCR, its answer kept beside it, its markdown written beside it.
    OcrPdf {
        /// The PDF's bucket key, `sources/tn/code-travail-tunisie-tn-ar.pdf`.
        #[arg(long)]
        key: String,
        #[arg(long)]
        out: std::path::PathBuf,
        /// Reads on the OCR keys whose tenant starts with this.
        #[arg(long, default_value = "Ocr")]
        ocr_tenant: String,
    },
    /// Rewrites the text a fonds read by OCR from Mistral's answers the bucket keeps, Mistral left uncalled: the circulaires' and the bulletins' bodies, the recueils' pages.
    OcrRebuild {
        #[arg(value_enum)]
        fonds: OcrFonds,
    },
    /// Sets pages of a fonds' kept OCR answers and rewrites the fonds' text: the bulletins' and the recueils' pages their scan leaves blank are emptied, only those whose answer looks invented drawn again; the circulaires' pages, whose PDFs stay at DILA, come from `--pages`, each emptied or given a text.
    OcrPages {
        #[arg(value_enum)]
        fonds: OcrFonds,
        /// The circulaires' pages, `<id> <page>` a line to empty the page, `<id> <page> <file>` to set its text from the file.
        #[arg(long)]
        pages: Option<std::path::PathBuf>,
        /// The engine that read the texts `--pages` gives, stamped on each page written.
        #[arg(long)]
        model: Option<String>,
        /// The pages `--pages` gives complete their circulaires: each answer kept in pages is then kept whole.
        #[arg(long)]
        whole: bool,
        /// Counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The parliamentary questions with their answers, each a text of the norms: the Assemblée's current legislature and the Sénat's dump; `--full` adds the Assemblée's 14th to 16th and the JO pages DILA prints.
    SyncQuestions {
        #[arg(long, value_enum)]
        source: Option<pipeline::QuestionSource>,
        #[arg(long)]
        full: bool,
        /// Reads and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The parliamentary dossiers of both chambers with the law each gave, and their documents' metadata: the Assemblée's 15th to 17th legislatures and the Sénat's base.
    SyncParliament {
        /// Reads and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The amendments of both chambers, a document and its passage each: the Sénat's from 2001 and the Assemblée's current legislature, or with `--full` every one since the 15th.
    SyncParliamentAmendments {
        #[arg(long)]
        full: bool,
        /// Reads and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The floor debates cut into passages, each with its dossier: the Sénat's days from 2004 and the Assemblée's current legislature, or with `--full` every one since the 15th.
    SyncParliamentDebates {
        #[arg(long)]
        full: bool,
        /// Reads and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The parliamentary documents' texts cut into passages, those no visit has read, newest first.
    SyncParliamentTexts {
        #[arg(long, value_enum)]
        kind: pipeline::TextKind,
        /// Cuts again, from the bucket alone, the pages a visit read before this time (`2026-12-03T21:00:00Z`).
        #[arg(long)]
        recut_before: Option<chrono::DateTime<chrono::Utc>>,
        /// Documents read at most.
        #[arg(long, default_value_t = 100_000)]
        limit: usize,
        /// Reads, keeps the pages in the bucket and counts, writes no passage.
        #[arg(long)]
        dry_run: bool,
    },
    /// Sync of the Service-Public.fr « vos droits » sheets: both feeds
    /// re-downloaded, every sheet upserted with its Légifrance edges, the ones
    /// gone from the feeds turned `ABROGE`. Idempotent.
    SyncServicePublic,
    /// The bodies of treaties (TRAITE) and interprofessional agreements (TI) from
    /// the unnumbered blocks of the cached JORF and KALI stocks, joined in document
    /// order → the `body` piece of each text with no article, a body still in the
    /// column written again. Downloads nothing. Idempotent.
    BackfillTreatyBodies,
    /// Sync ArianeWeb, les trois fonds en un job : le recensement (une requête
    /// par fond, facette d'année comptée serveur) désigne les décisions CE que le
    /// fonds n'a pas et les années dont les commentaires ont bougé, et rien
    /// d'autre n'est visité. Cache HTML sous state_dir. Idempotent.
    SyncAriane {
        /// Années à traiter (défaut : celles que le recensement désigne).
        #[arg(long, value_delimiter = ',')]
        years: Vec<u16>,
        /// S'arrêter au tableau du recensement, sans rien télécharger.
        #[arg(long)]
        census_only: bool,
        /// Plafond de documents AJCE téléchargés (sonde) : le run s'arrête
        /// proprement sans marquer d'année au manifeste.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Sync des grandes décisions que le Conseil d'État publie : le titre de
    /// l'entrée nomme la décision, le lien ArianeWeb de sa fiche l'ancre
    /// → `decisions.case_name` en `case_name_source = 'ce-list'`. Cache des
    /// fiches sous state_dir. Idempotent.
    SyncCeList,
    /// Sync of the usage names French Wikipedia and Wikidata give: decision
    /// pages, the list of the major administrative decisions, the Wikidata items
    /// carrying an ECLI → `decisions.case_name` as `case_name_source =
    /// 'wikimedia'`, and `decisions.wikidata_id`. Idempotent.
    SyncWikiNames,
    /// Sync of the usage names HAL's French law deposits write beside a reference given by
    /// number and day → `decisions.case_name` as `case_name_source = 'doctrine'`.
    SyncDoctrineNames {
        /// The last 30 days, or every deposit not read yet.
        #[arg(long, value_enum, default_value_t = pipeline::DoctrineNamesScan::Weekly)]
        scan: pipeline::DoctrineNamesScan,
        /// Deposits read at most.
        #[arg(long)]
        limit: Option<usize>,
        /// Read and elect without writing, what would change on stdout.
        #[arg(long)]
        dry_run: bool,
    },
    /// Sync HAL: reads the open archive's recent law deposits and attaches
    /// those citing a docket number as `kind:"note"` commentaries (outbound
    /// links). Idempotent, not searchable.
    SyncHal {
        /// Scan depth: 30 days, 180 days, or the whole fonds.
        #[arg(long, value_enum, default_value_t = pipeline::HalScan::Daily)]
        scan: pipeline::HalScan,
    },
    /// Sync of the law journals and blogs harvested over OAI-PMH: a note writing
    /// a cassation docket becomes a `kind:"note"` link. Idempotent.
    SyncDoctrineOai {
        /// Datestamp depth: 30 days, 180 days, or every record.
        #[arg(long, value_enum, default_value_t = pipeline::DoctrineScan::Daily)]
        scan: pipeline::DoctrineScan,
        /// Writes nothing and logs every link it would write.
        #[arg(long)]
        dry_run: bool,
    },
    /// Charge les commentaires de norme curés depuis
    /// `<state_dir>/ingest/article-commentaires.json` → `article_commentaire`
    /// (liens `kind:"note"` sur des articles de loi/traité). Entrées ancrées par
    /// `slug` d'URL, résolues et vérifiées à chaque passage ; les entrées
    /// absentes du dataset sont tombstonées. Idempotent, réconciliant.
    SeedArticleCommentaires,
    /// Extrait les renvois norme→article (text_legal_citation) et les
    /// citations de jurisprudence (text_case_citation) de TOUS les corps du
    /// référentiel — versions d'articles + corps monolithiques — en une passe
    /// doc_extract. Idempotent.
    ExtractTextRefs,
    /// Ingère un stock ou un incrément JORF (Journal officiel, bulk DILA)
    /// depuis un `tar.gz` local (`Freemium_jorf_global_*.tar.gz` ou incrément
    /// `JORF_*.tar.gz`). Deux passes : textes (`referential_texts`, tag
    /// `treaty`/`jorf`) puis articles numérotés (`referential_articles`).
    /// Idempotent.
    Jorf {
        /// Chemins locaux d'archives `tar.gz` JORF (traitées dans l'ordre,
        /// finisseurs une fois en fin de lot).
        #[arg(required = true)]
        paths: Vec<std::path::PathBuf>,
    },
    /// Sync du fond JORF complet (fiches + rôles + liens) : télécharge
    /// stock/incréments DILA postérieurs au watermark puis les ingère (mécanique
    /// `sync-legi`). Idempotent, reprenable.
    SyncJorf,
    /// Writes what every French JO publication prints beside its numbered
    /// articles, its unnumbered articles, notice, visas, signatures and
    /// preparatory works, as pieces of its text. Replayable.
    JorfUnnumbered,
    /// Replays every cached JORF archive into the JO issues and the publication
    /// of each text. Replayable.
    JorfPublications,
    /// Cuts the articles of every empty treaty record out of the decree that
    /// publishes it. Replayable.
    TreatyArticles {
        /// Prints what each treaty would get, writes nothing.
        #[arg(long)]
        dry_run: bool,
        /// With `--dry-run`, the records already cut from the JO too, each with the keys it lacks.
        #[arg(long)]
        held: bool,
    },
    /// Lists the states every treaty binds; writes only the lists that change.
    TreatyParties,
    /// Rewrites the article texte and nota, and the JORF bodies, that an unchanged
    /// cached DILA member reads differently, with their citation spans. Replayable.
    BackfillArticleText {
        /// One fond; the three when absent.
        #[arg(long, value_enum)]
        fond: Option<pipeline::ArticleFond>,
        /// Counts what would change and writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Assigne les slugs manquants de `legal_text` : backfill puis no-op (la
    /// passe tourne aussi en fin de chaque ingest référentiel).
    AssignSlugs,
    #[command(
        about = "Retire des slugs étrangers le suffixe pays alpha-3 que le premier segment d'URL porte désormais, et lègue chaque ancienne adresse en redirection. Rejouable : un slug déjà nu est laissé tel quel"
    )]
    DropCountrySuffix,
    #[command(
        about = "Renames every text slug the cascade no longer mints from its text, each old address kept as a redirect. Dry-run without --applique; replays as a no-op"
    )]
    RemintTextSlugs {
        #[arg(long)]
        applique: bool,
        /// Renames only the texts whose uid starts with this prefix (`BE-CFR/G`).
        #[arg(long)]
        only: Option<String>,
    },
    #[command(
        about = "Audits the section paths of every text at today's date: sections addressed, merged, and those that still needed an ordinal. Reads only"
    )]
    AuditTocPaths,
    #[command(
        about = "Range sous EU les textes de la pile internationale que l'Union édicte : son droit primaire et ce qui le modifie, et ce que ses États membres signent entre eux sur la base de ses traités. Rejouable"
    )]
    RefileUnionTexts,
    /// Recalcule `legal_text.role` (classification v1 conservatrice) et aligne
    /// `legal_link.verb` sur le repli verbe/nom courant. Idempotent.
    BackfillTextRoles,
    /// Restamps every text's date and jurisdiction paths, then its articles'.
    /// Idempotent; whatever it rewrites is reported.
    StampTexts,
    /// Déménage la chronique LEGI d'un instrument consolidée par DILA sous le
    /// cid du véhicule : lignes LEGIARTI + arêtes TOC vers la fiche instrument
    /// (arête publie). Liste fermée vérifiée à la main ; re-runnable après une
    /// retouche DILA du dossier.
    MoveChronicle {
        /// Uid JORFTEXT du véhicule dont le dossier LEGI porte la chronique.
        #[arg(long)]
        vehicle: String,
        /// Couples `<num_key>@<YYYY-MM-DD>` qui restent au véhicule (jumeaux
        /// LEGI du dispositif dans un dossier mixte). Répétable.
        #[arg(long)]
        exclude: Vec<String>,
    },
    /// Text identities curated from a JSONL dataset
    /// `{from, to?, jurisdiction?, collapse?, version?, delete?, redirect?}`: a uid renamed
    /// through its rows, a twin collapsed, a curated reading merged into the official text as
    /// one of its versions, a text with no object deleted, a slug redirect dropped. Follow
    /// with reextract-fields --field legal_references. Resumable.
    RenameTexts {
        /// Chemin du dataset JSONL de re-frappe.
        dataset: std::path::PathBuf,
        /// Prints what each version merge would write, and writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Rebase les clés d'article (num_key et colonnes liées) vers la clé
    /// publique slug. One-shot, idempotent.
    RekeyArticleKeys,
    /// Rebase `legal_article.num_key` (+ liens possédés) et
    /// `legal_toc_edge.child_num_key` vers la clé d'IDENTITÉ recalculée depuis
    /// le num source. One-shot, idempotent.
    RekeyIdentityKeys,
    /// Retire l'astérisque Légifrance (`R*600-1`) des clés d'article, colonnes
    /// porteuses et blobs de citation compris ; `num` la garde. **Dry-run par
    /// défaut**. Idempotent.
    DestarArticleKeys {
        /// Applique réellement le désétoilage. Sans ce flag : dry-run.
        #[arg(long)]
        applique: bool,
    },
    LoadLegalCorpus {
        /// Restreint le chargement aux datasets dont le nom contient cette sous-chaîne
        /// (chargement chirurgical, ex. `--only eu-rproc`). Défaut : tous les datasets.
        #[arg(long)]
        only: Option<String>,
    },
    /// Writes the hand-written names of texts no sync writes, from lj-norm's
    /// `text_aliases.tsv`, replacing theirs.
    TextAliases {
        /// The texts, each with rows in the table.
        #[arg(long = "uid", required = true)]
        uids: Vec<String>,
    },
    /// Génère les datasets catalogue EUR-Lex (règlements/directives UE cités
    /// mais absents) sous `<state_dir>/ingest/corpus/`, via SPARQL Cellar,
    /// pilotés par les slashnums réellement cités (spans non liés de
    /// `legal_citation`). Entrées catalogue-seul (`articles: []`) ; auto-validées
    /// (le titre FR doit porter le slashnum cité). À enchaîner avec
    /// `load-legal-corpus` ; les citations s'attachent à la passe intégrale
    /// suivante. `--limit` borne aux N slashnums les plus cités (rodage).
    /// Idempotent (skip datasets présents).
    IngestEuCatalog {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// EUR-Lex registry: every regulation and directive (sector 3, base,
    /// delegated and implementing acts) enters the catalogue, cited or not, as
    /// a catalogue-only entry loaded right away. Delta by default, on the acts
    /// CELLAR registered since the watermark of the eu-law manifest; `--full`
    /// sweeps the whole registry, which is also the bootstrap when the
    /// watermark is absent, and stamps `ABROGE` on the acts with no article
    /// whose end of validity is past. Idempotent.
    SyncEuCatalog {
        #[arg(long)]
        full: bool,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Sorts the JORF's and the bulletins' stock for their rulings, counted per issuer and kind;
    /// `--apply` writes them out of the norms, `--restore` names a trace whose rules come back.
    JournalRulings {
        #[arg(long)]
        apply: bool,
        #[arg(long)]
        restore: Option<std::path::PathBuf>,
    },
    /// Takes the JO texts with neither body nor article that name their addressees
    /// out of the norms, each slug leading to its notice. Counts only, without `--apply`.
    MoveToJournal {
        /// The measures of role `individuel` that have a body or articles instead.
        #[arg(long, group = "selection")]
        with_body: bool,
        /// The texts of a nature that is no norm instead: avis, parliamentary
        /// notices, results, lists, reports and the like.
        #[arg(long, group = "selection")]
        notices: bool,
        /// The codes a codification act printed as its annex instead, LEGI
        /// holding them consolidated.
        #[arg(long, group = "selection")]
        codes: bool,
        /// The texts of every order that are no norm instead, a court's ruling
        /// leading to its decision when the corpus holds it.
        #[arg(long, group = "selection")]
        no_norm: bool,
        /// The texts listed in this file instead, one uid a line, whatever the
        /// journal that published them.
        #[arg(long, group = "selection")]
        texts: Option<std::path::PathBuf>,
        #[arg(long)]
        apply: bool,
    },
    /// Gives their CELLAR text, French HTML else the PDF's text layer, to the
    /// European acts with neither body nor article. Replayable.
    EuBodies {
        #[arg(long)]
        limit: Option<usize>,
        /// Reads again every act with no numbered article whose body was not
        /// written on or after this date, and writes over it.
        #[arg(long)]
        refresh: Option<chrono::NaiveDate>,
        /// Prints each body's length and head, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Third door onto the EU corpus, the one the French JO opens: every DILA
    /// fiche of European nature is a shell, an act named with no body. Each is
    /// paired with its EUR-Lex act by the number its title carries, that act is
    /// minted at the catalogue when the corpus lacks it, then the shell
    /// collapses into it, carrying over the date and the NOR that EUR-Lex does
    /// not publish and leaving its slug as a redirect. `--limit` bounds the pass
    /// (rodage). Idempotent, the merged shells leaving the source query.
    SyncEuJorf {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Merges the `EU/` fiches an old ingest left under two uids, number and year
    /// swapped, the CELEX their articles carry naming the one that survives. The
    /// other keeps its slug as a redirect, and its body moves when it is the one
    /// that has it. Dry run listing the pairs unless `--apply`. One-off: no code
    /// produces the swapped form any more.
    MergeEuSwappedUids {
        #[arg(long)]
        apply: bool,
    },
    /// Daily sync of the EU fund: every act of the registry (`eu-*.json`
    /// datasets) carries its whole consolidated series, sourced as Formex 4
    /// through CELLAR (`.FRA.fmx4` manifestation, cellar item). A version is
    /// written per change of body, not per consolidation. Each pass asks the
    /// consolidated versions of every act with a body by SPARQL, and probes
    /// those the dataset has not read. An act whose dataset already lists every
    /// applicable snapshot is skipped, unless the DB lags its last written
    /// version (run interrupted between write and load). Acts with no Formex
    /// keep their stock. `--limit` bounds to the first N acts, `--only` filters
    /// by dataset name substring (both leave the manifest alone), `--force`
    /// refetches the whole series and reloads. A pass also probes a batch of
    /// the acts never visited; `--backlog` probes every act never visited, the
    /// stock catch-up run by hand, with `--concurrency` CELLAR fetches at once.
    SyncEuLaw {
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        only: Option<String>,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        backlog: bool,
        #[arg(long, default_value_t = 4)]
        concurrency: usize,
    },
    /// Reads the preamble of each EU act whose dataset never read one, from the
    /// act as adopted, and writes its visas and recitals in front of the act's
    /// rows, which keep their passages. One CELLAR request at a time. `--limit` takes the first N acts, `--only` filters by
    /// dataset name substring.
    FillEuLawPreambles {
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        only: Option<String>,
    },
    /// Ingestion catalogue des règlements de procédure des juridictions UE
    /// (Cour de justice, Tribunal, ex-TFP). Écrit des datasets catalogue curés
    /// (variantes = alias TSV du linker) ; enchaîner avec `load-legal-corpus`.
    /// `--dry-run` liste sans écrire. Idempotent.
    IngestEuRproc {
        #[arg(long)]
        dry_run: bool,
    },
    /// Rafraîchit la fraîcheur « as-of » des sources *live* autoritaires
    /// (legifrance/kali/jorf) à la date du jour dans `ingest_freshness` :
    /// re-confirme que la copie reflète le droit en vigueur. À lancer après
    /// chaque ingest LEGI/KALI/JORF (cron). Idempotent (une ligne par source).
    StampFreshness,
    /// Joue les invariants de fin de chaîne : des contrôles de données qui
    /// publient leur nombre de lignes fautives dans `ingest.invariant.breach`
    /// et nomment chaque fautif au journal. Ne fait jamais échouer la chaîne.
    Invariants,
    /// Recalcule l'ordre de lecture (`legal_article.reading_rank`) des textes
    /// sales — ceux dont un article a un rang `NULL`. Appelé en fin de chaque
    /// pipeline qui écrit des articles ; en manuel pour le rattrapage.
    /// Idempotent : une seconde passe n'écrit rien.
    ReadingRanks,
    /// Reclasse les `source` catégorie/méthode hérités (`treaty`, `eu-law`,
    /// `official-fr`, `traduction-automatique`) en libellés de diffuseur réels,
    /// dérivés de `source_url`. Idempotent ; lignes sans URL hors bulk JORF
    /// laissées au reload de curation (loguées). One-shot après déploiement.
    RelabelSources,
    /// Canonicalise les variantes d'hôte d'un diffuseur (`jafbase.fr` →
    /// `jafbase`) vers son libellé unique. Idempotent. One-shot
    /// post-déploiement.
    CanonicalizeSourceLabels,
    /// Ingère un fond bulk DILA (`tar.gz` locaux sous
    /// `<cache>/dila/<fond>/tarballs/`) : `jade` (admin CE/CAA/TC), `constit`
    /// (Conseil constitutionnel). Idempotent ; dédup par `canonical_ref`.
    IngestDila {
        /// Fond DILA à ingérer.
        #[arg(value_enum)]
        fond: pipeline::Fond,
    },
    /// Rewrites the decision texts an unchanged cached JADE, CONSTIT or CNIL member
    /// reads differently, and the CJUE texts holding a reference the strip now
    /// decodes or a table of contents, re-extracts their fields and leaves their passages to
    /// `embed-missing`. A CJUE footnote call split over three lines is joined back in place,
    /// fields and passages untouched. Replayable.
    BackfillDecisionText {
        /// One fond; all four when absent.
        #[arg(long, value_enum)]
        fond: Option<pipeline::TextFond>,
        /// Counts what would change and writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Recases the French decision texts stored in capitals, as the ingest now
    /// writes them, re-extracts the fields of the decisions read in them and
    /// leaves their passages to `embed-missing`. Replayable.
    RecaseTexts {
        /// Counts what would change and writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Writes « par » back in the opendata texts whose pseudonymiser lettered it
    /// as a name, as the ingest now writes them, re-extracts the fields of the
    /// decisions read in them and leaves their passages to `embed-missing`.
    /// Replayable.
    RestorePar {
        /// Counts what would change and writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Writes where the moyens annexés of each stored text start. Replayable.
    AnnexStarts,
    /// Tags the passages of the decisions whose text carries the court's
    /// summary. Replayable.
    HeadnoteTags,
    /// Sync incrémental d'un fond DILA (télécharge les incréments postérieurs
    /// au watermark). N'ingère rien — `ingest-dila` consomme les archives.
    SyncDila {
        /// DILA funds to sync, in this order.
        #[arg(value_enum, required = true, num_args = 1..)]
        fonds: Vec<pipeline::Fond>,
    },
    /// Backfill de la colonne `decisions.ecli` depuis
    /// `source_fields->>'ecli'` : expose l'ECLI sur les lignes historiques
    /// (Judilibre le porte dans son payload, colonne NULL).
    /// Keyset batché, idempotent.
    BackfillEcli,
    /// Construit le vocabulaire d'autocomplétion : n-grammes 1-3 comptés sur
    /// un échantillon des décisions + articles + titres, FST déposé en blob dans
    /// `suggest_index`. Relançable (remplace le blob).
    BuildSuggest,
    /// Re-dérive `decisions.canonical_ref`. Sans `--force` : ne traite que les
    /// `NULL` (peuplement). Avec `--force` : **re-dérive toutes** les décisions
    /// (`full_text` présent) pour migrer les clés 3-champs historiques
    /// `{nom}|{rg}|{date}` en 4-champs `{type}|{location}|{rg}|{date}`. Pur
    /// calcul, aucun re-embed ; une clé `None` laisse l'existante (jamais
    /// d'écrasement vers `NULL`).
    BackfillCanonicalRef {
        /// Re-dérive toutes les décisions (pas seulement `canonical_ref IS NULL`).
        #[arg(long)]
        force: bool,
    },
    /// Fusion rétroactive des **faux splits cross-source** : décisions
    /// distinctes au même `canonical_ref` avec sources **disjointes** = même
    /// décision multi-sources. Garde l'autorité (rang max), fusionne les autres
    /// dedans. Jamais de fusion intra-source. Aucun re-embed. Idempotent.
    MergeCrossSourceDuplicates,
    /// Merges the decisions JuriCAF holds under two slug families of one court, every provenance kept, then the decisions the court's own site wrote beside such a pair; counts them without `--apply`.
    MergeJuricafTwins {
        #[arg(long)]
        apply: bool,
    },
    /// Merges decisions held once per language into one with each language's text, from a list of `KEEPER<TAB>ABSORBED` public ids; checks and counts without `--apply`.
    MergeLanguagePairs {
        pairs: std::path::PathBuf,
        #[arg(long)]
        apply: bool,
    },
    /// Absorbs each Judilibre record holding no ruling into the decision of the
    /// same court, day and chamber that joins its number.
    AbsorbCopies {
        /// Reads the court days Judilibre fed in the last N days.
        #[arg(long)]
        days: i32,
    },
    /// Read-only: recomputes `canonical_ref` per provenance on all-judilibre multi-provenance
    /// decisions and counts legitimate, ambiguous and false merges (diverging keys).
    AnalyzeFalseMerges,
    /// Writes the courts the referential holds by their own name, closed ones
    /// and their successors, from the versioned table. Replays without writing.
    SeedJurisdictions,
    /// Read only: resolves each provenance ingested in the last `--days` days as
    /// if it arrived now, and writes to `--out` every resolution that differs
    /// from where it sits.
    ProbeIdentity {
        #[arg(long, default_value_t = 30)]
        days: i32,
        /// `decision_sources.source` (`judilibre`, `opendata`…), repeatable; all
        /// by default.
        #[arg(long)]
        source: Vec<String>,
        #[arg(long)]
        out: std::path::PathBuf,
        /// Moves the provenances alone on their decision to where they resolve.
        #[arg(long)]
        apply: bool,
    },
    /// CEDH bootstrap (HUDOC): sweeps every year and ingests the judgments and
    /// decisions in French and in English. Idempotent by `content_checksum`.
    IngestCedh {
        /// Première année balayée (défaut : 1960). Backfill ciblé d'un trou
        /// d'ingest sans re-lister le fonds ancien.
        #[arg(long)]
        from_year: Option<i32>,
    },
    /// Réchauffe le cache disque des corps CEDH (`<cache_dir>/cedh/bodies/`) sans
    /// toucher la base — découple le fetch réseau throttlé de l'ingest. Ensuite
    /// `ingest-cedh` relit le cache (sans réseau), seul l'embedding reste.
    CacheCedh {
        /// Première année réchauffée (défaut : 1960).
        #[arg(long)]
        from_year: Option<i32>,
    },
    /// CJUE bootstrap (EUR-Lex, then Curia): sweeps every year from 1954 and ingests
    /// the judgments, orders and opinions in their languages of procedure, French and
    /// English. Idempotent.
    IngestCjue {
        /// Reads again every text held under 6,000 bytes, which may be EUR-Lex's summary.
        #[arg(long)]
        short: bool,
    },
    /// Sync incrémental CEDH : ne balaye que l'année courante.
    SyncCedh {
        /// Only asks HUDOC again for the rows it served empty four weeks ago or more.
        #[arg(long)]
        stubs: bool,
    },
    /// The European Committee of Social Rights' decisions on collective complaints, from HUDOC ESC, in French and in English with their separate opinions: each text never visited or whose documents HUDOC changed since.
    SyncCeds {
        /// Reads every text, visited or not.
        #[arg(long)]
        full: bool,
    },
    /// The United Nations treaty bodies' views and decisions on communications and the WGAD's opinions, from the UN Digital Library, in French and in English: the documents of this year and the last never visited or whose file changed since.
    SyncUndl {
        /// Reads every year of every body, every document visited or not.
        #[arg(long)]
        full: bool,
    },
    /// The International Court of Justice's judgments, advisory opinions and orders, time-limit orders left out, in French and in English with their opinions, from the PDFs staged under the state dir: reads the case pages of the decisions the site's latest listing adds, lists the PDFs still to stage in `ingest/icj/wanted.tsv`, and loads each text whose staged files changed.
    SyncIcj {
        /// Reads every case page and every text, visited or not.
        #[arg(long)]
        full: bool,
    },
    /// Sync incrémental CJUE : ne balaye que l'année courante.
    SyncCjue,
    /// Pastes the CJUE's and the CEDH's own summaries on the texts of their decisions,
    /// each in its language. Idempotent.
    SyncCourtSummaries {
        /// First year swept, every year by default.
        #[arg(long)]
        from_year: Option<i32>,
        /// Last year swept, the current one by default.
        #[arg(long)]
        to_year: Option<i32>,
    },
    /// Catches the CJUE corpus up on joined cases: sweeps
    /// `case-law_joins_case_court` at CELLAR and poses it in `source_fields`.
    /// Poses no docket number: chain `reextract-fields --jurisdiction-type CJUE
    /// --field docket_numbers`, which reads them back.
    BackfillCjueJoinedCases {
        #[arg(long)]
        dry_run: bool,
    },
    /// Fetches the rapporteur public's conclusions that the ArianeWeb bundles name and `conclusions` never visited, their PDF and text to the bucket.
    SyncCeConclusions {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Writes each CJUE opinion without a live page back as a page of kind conclusions,
    /// under the address it had, its texts from the bucket and its summary kept.
    PageCjueConclusions {
        #[arg(long)]
        dry_run: bool,
    },
    /// Reads again the Advocate General of each EUR-Lex conclusions from its title.
    ConclusionsAuthors,
    /// Catches the CJUE corpus up on the CELLAR French title, whose second field
    /// names the parties. Poses no name: chain `reextract-fields
    /// --jurisdiction-type CJUE --field case_name`, then `--field search_title`.
    BackfillCjueTitles {
        #[arg(long)]
        dry_run: bool,
    },
    /// Bootstrap CNDA (Cour nationale du droit d'asile) : crawl la liste
    /// jurisprudentielle paginée de `cnda.fr`, fusionne fiche HTML + PDF lié par
    /// numéro et les ingère (`source_uid = cnda/<numero>`, ECLI fabriqué).
    /// Idempotent par `content_checksum`. `--mode all` force la ré-extraction
    /// complète (re-OCR + ré-chunk/ré-embed) de toutes les décisions, même à
    /// PDF inchangé. `--only <numéro>` (répétable) : ne ré-ingère que ces
    /// décisions précises — crawl la liste mais ne traite/persiste que les
    /// numéros visés (re-OCR forcé, ne touche pas le watermark).
    IngestCnda {
        #[arg(long, value_enum, default_value_t = pipeline::IngestMode::MissingHash)]
        mode: pipeline::IngestMode,
        #[arg(long)]
        only: Vec<String>,
    },
    /// Sync incrémental CNDA : reprend le crawl à la page suivant le
    /// watermark.
    SyncCnda,
    /// The Défenseur des droits decisions and court decisions held in the cache, written without reading its catalogue.
    IngestDdd {
        #[arg(long, value_enum, default_value_t = pipeline::IngestMode::MissingHash)]
        mode: pipeline::IngestMode,
    },
    /// The deeds companies filed at the INPI, the companies the decisions name most first: lists again the companies listed 30 days ago, then downloads into the bucket until `--calls` INPI calls are spent or `--minutes` have passed, each deed's row and text written to `inpi_deed`.
    InpiDeeds {
        #[arg(long)]
        calls: u64,
        #[arg(long)]
        minutes: Option<u64>,
    },
    /// The deeds the INPI cache lists and the bucket holds, written to `inpi_deed` without an INPI call; a company whose stored deed has no row is listed again by the next `inpi-deeds`, after which this command reads its text.
    InpiDeedsIndex,
    /// The newest page of the Défenseur des droits decisions list, then of its court decisions list, every page with `--full`: fetches the notices the cache lacks, then writes those listed.
    SyncDdd {
        #[arg(long)]
        full: bool,
    },
    /// The Autorité de la concurrence decisions of its data.gouv dataset, when a new file is published; `--mode all` writes the file held again.
    SyncAdlc {
        #[arg(long, value_enum, default_value_t = pipeline::IngestMode::MissingHash)]
        mode: pipeline::IngestMode,
    },
    /// The European Commission's competition decisions of the documents published in the last week, of every document with `--full`.
    SyncComeu {
        #[arg(long)]
        full: bool,
    },
    /// The decisions of the AMF's Commission des sanctions whose page changed since it was last read, every page with `--full`.
    SyncAmf {
        #[arg(long)]
        full: bool,
    },
    /// The CADA's avis, conseils and sanctions: its data.gouv file when a new one is published, then the cada.fr pages the base lacks, newest first until a listing page it holds whole past the first five, every listing page with `--full`.
    SyncCada {
        #[arg(long)]
        full: bool,
    },
    /// The rulings of the financial courts (Cour des comptes, regional and territorial chambers, Cour d'appel financière, CDBF) from ccomptes.fr: the publication pages its sitemap dated in the last two weeks and not visited since, every page not visited since its date with `--full`.
    SyncCcomptes {
        #[arg(long)]
        full: bool,
    },
    /// The DILA's company agreements (base ACCO) as `ACCORD_ENTREPRISE` texts, each with its row of metadata: the increments published since the last run; the stock first with `--stock`, by hand.
    SyncAcco {
        #[arg(long)]
        stock: bool,
        /// A file of documents, one a line as the archives name them under `bureautique/`, read again although their agreement is unchanged, after a change to how a file is read, from the archives holding one, brought back from the cache bucket; nothing is fetched from the DILA.
        #[arg(long)]
        reread: Option<std::path::PathBuf>,
        /// Logs the archives `--reread` would bring back from the cache bucket, and stops.
        #[arg(long, requires = "reread")]
        dry_run: bool,
    },
    /// The company agreements whose file is images, listed in `ingest/acco/no-text.tsv`: the pages of their files that show a picture or its text, from the ACCO archives, laid out, drawn and read by the Mistral OCR, each answer kept in the bucket, and written as `sync-acco` writes them, those read to no text moved to `ingest/acco/ocr-empty.tsv`; with `--count`, those pages counted and nothing sent.
    OcrAcco {
        #[arg(long)]
        count: bool,
        /// Files sent to the OCR at most, for a trial run.
        #[arg(long)]
        limit: Option<usize>,
        /// The faces that lay the pages out, the redaction module's `redactor/fonts`.
        #[arg(long)]
        fonts: std::path::PathBuf,
        /// Logs the archives the run would bring back from the cache bucket, and stops.
        #[arg(long)]
        dry_run: bool,
    },
    /// The Code du travail numérique's own pages (answers by agreement, ministry sheets, information pages) as `FICHE_PRATIQUE` texts with their edges to the codes: the pages its sitemap dates anew since their visit, ten minutes of reading; all of them with `--full`.
    SyncCtn {
        #[arg(long)]
        full: bool,
    },
    /// cnil.fr's pages: each a publication of the CNIL's site, its guidance also a text of the norms. The news listing's new items, the sitemap's new and changed pages, the CNIL Direct answers, the letter models, the glossary and the pages they link, then the pages outside the sitemap read longest ago, ten minutes of reading; every page and every link with `--full`.
    SyncCnilSite {
        #[arg(long)]
        full: bool,
        /// Reads and counts, writes neither the base nor the visits.
        #[arg(long)]
        dry_run: bool,
    },
    /// The Conseil d'État's and the Tribunal des conflits' decisions of the Revue générale du droit under `dir`, then their usual names on the decisions they fall on. A post already written with the same fields and text is skipped.
    LoadRgd {
        dir: std::path::PathBuf,
        /// Reads the pull and counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Merges each decision the Revue générale du droit alone holds into the decision a reviewed pairs file names beside it, `<keeper> <loser>` a line, when both share court, day and a docket key and the loser's text is held in the keeper's, or court and day alone on a `day <keeper> <loser>` line, and retires each post a `retire <source_uid> <holder>` line names, whose text is the holder's decision, until the post changes. A pair an earlier run merged has its keeper's fields fused again, so a run stopped before its end is replayed whole. Writes nothing without `--apply`.
    MergeRgdTwins {
        pairs: std::path::PathBuf,
        /// Merges and retires; without it, logs each line and writes nothing.
        #[arg(long)]
        apply: bool,
    },
    /// The Recueil des arrêts du Conseil d'État of 1821 to 1954 from Gallica: each volume's `texte/<ark>.texteBrut.html` and `pagination/<ark>.pagination.xml` under `dir`, as `listing/volumes.json` lists them, cut into the Conseil d'État's and the Tribunal des conflits' decisions. A decision already written with the same text is skipped. A record its view no longer cuts is renamed onto the new head that reads as its own, and keeps its decision and address, or else retired.
    LoadLebon {
        dir: std::path::PathBuf,
        /// These volumes alone.
        #[arg(long = "ark")]
        arks: Vec<String>,
        /// Puts each record an earlier reload retired back on its decision, the record that took its place moving onto it from its own decision, which leaves as an absorbed copy does; writes nothing else.
        #[arg(long)]
        restore: bool,
        /// Cuts, reads the base and counts what the run would create, update, rename, retire or restore; writes the cut under `dir/cut/` and nothing to the base.
        #[arg(long)]
        dry_run: bool,
    },
    /// The decisions the tribunaux administratifs and cours administratives d'appel publish on their sites: every listing page, then the items not read yet; `--full` writes the items read before again.
    SyncJuradmSite {
        #[arg(long)]
        full: bool,
        /// Court codes, `ta_cergy_pontoise`; every court with a site by default.
        #[arg(long = "court")]
        courts: Vec<String>,
        /// No item is started past this many minutes.
        #[arg(long)]
        minutes: Option<u64>,
    },
    /// The decisions of the Conseil constitutionnel its site's feed lists and no provenance names yet.
    SyncCcSite,
    /// Links each Conseil constitutionnel decision to the commentary and documentary file its page
    /// links: pages never read, then recent ones still without a commentary.
    SyncCcCommentaries {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// The Conseil d'État's consultative opinions ConsiliaWeb lists and the base lacks, newest first until a page held whole; `--full` reads every page, `--from-base` rewrites those held from their stored text and census fields.
    SyncConsiliaweb {
        #[arg(long)]
        full: bool,
        #[arg(long, conflicts_with = "full")]
        from_base: bool,
    },
    /// Withdraws the decisions whose source stops naming the persons they sanction within eight days.
    ExpireNamed,
    /// The prefectures' recueils des actes administratifs: lists what Attrap dates since `--since`, then reads the queue newest first, each PDF from its prefecture, the scanned pages by the OCR.
    Raa {
        /// First day listed, two weeks back by default.
        #[arg(long)]
        since: Option<chrono::NaiveDate>,
        /// Seconds between two requests to the prefectures, all of them together.
        #[arg(long, default_value_t = 20)]
        pace: u64,
        /// Stops reading after this many minutes.
        #[arg(long)]
        minutes: Option<u64>,
        /// Lists, reads nothing.
        #[arg(long)]
        list_only: bool,
        /// Also OCRs the `backlog`, the pages `raa-resplit` queued again on recueils already read.
        #[arg(long)]
        backlog: bool,
        /// Lists and fetches nothing, reads only the OCR's queue.
        #[arg(long, conflicts_with = "list_only")]
        ocr_only: bool,
    },
    /// Splits again the recueils read or awaiting their OCR from the PDFs the bucket keeps, by id, and queues for the OCR the pages of their text layer the split now sends there; the pages the OCR read keep their text, the recueil its body until the queued pages are read. Takes no lock: a row written since it was read is left to the next pass.
    RaaResplit {
        /// Starts after this recueil id, the last one a stopped pass logged.
        #[arg(long, allow_hyphen_values = true)]
        after: Option<i64>,
        /// Stops after this many minutes.
        #[arg(long)]
        minutes: Option<u64>,
        /// Counts, writes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// The local authorities' acts the open-data feeds shaped like the SCDL délibérations schema list, each act's PDF kept in the bucket and read page by page.
    Actes {
        #[command(subcommand)]
        action: ActesAction,
    },
    /// BODACC or JOAFE from the DILA bulk: mirrors the published files, then writes each container not yet written or changed since.
    Gazette {
        #[arg(value_parser = pipeline::parse_gazette_source)]
        source: lj_gazette::Source,
        /// The whole history, not the current year alone.
        #[arg(long)]
        stock: bool,
        /// Reads the local mirror as it stands, without fetching.
        #[arg(long)]
        offline: bool,
        /// Writes nothing: checks every notice comes back whole from its record, and prints what the specs leave in the rest.
        #[arg(long, conflicts_with = "verify")]
        dry_run: bool,
        /// Rebuilds every stored notice from its row and compares it with the source.
        #[arg(long, conflicts_with = "reclass")]
        verify: bool,
        /// Reads every container again and rewrites the family, action or kind of each notice whose rules now give another.
        #[arg(long, conflicts_with = "dry_run")]
        reclass: bool,
        /// Reads every container again and writes each one whose notice count is no longer the one stored, its notices with it.
        #[arg(long, conflicts_with_all = ["dry_run", "verify", "reclass"])]
        recount: bool,
    },
    /// The JuriCAF decision pages of the fonds no primary source serves that the site imported since the last run, read from its imports page from the day of that run, each batch loaded then written to the folder; a refusal stops it.
    SyncJuricaf {
        /// A country as JuriCAF names it, `Belgique` or `Burkina Faso`, repeatable.
        #[arg(long = "country")]
        countries: Vec<String>,
        /// Reads the stock instead, every decision of each country listed by slices of dates, and fetches every page the folder lacks, with no time budget.
        #[arg(long)]
        full: bool,
        /// Counts the decisions by country and court, and fetches no page.
        #[arg(long, conflicts_with_all = ["countries", "full"])]
        list: bool,
    },
    /// The decisions of the Swiss courts entscheidsuche.ch serves, read 200 at a time by id, each page loaded then kept; the stock resumes where it stopped, then each run reads the days scraped since.
    SyncEntscheidsuche {
        /// Spends no time budget.
        #[arg(long)]
        full: bool,
        /// Stops after this many documents.
        #[arg(long)]
        limit: Option<usize>,
        /// A court's id in the index, `VD_TC`, or a chamber's, `VD_TC_031`, repeatable; each set keeps its own cursor.
        #[arg(long = "court")]
        courts: Vec<String>,
        /// Lists the index's ids instead, and reads every document the base lacks, holds from an older scrape, or holds cut where the index cut it.
        #[arg(long)]
        missing: bool,
        /// With `--missing` and `--court`: reads every listed document again and rewrites its decision, for a court whose row in the table changed.
        #[arg(long, requires_all = ["missing", "courts"])]
        rewrite: bool,
        /// Seconds between pages of 200.
        #[arg(long)]
        pace: Option<u64>,
        /// Reads the Federal Court's reports of volume 126 on alone, and writes again the decisions they newly name so that these take the report's reference; with `--full`, every report.
        #[arg(long, conflicts_with_all = ["missing", "courts"])]
        publications: bool,
        /// Reads by the OCR the file of each printed report of 1875 to 1953 a run refused, keeps Mistral's answer in the bucket and loads the report again from it.
        #[arg(long, conflicts_with_all = ["missing", "courts", "publications"])]
        ocr_printed: bool,
        /// With `--ocr-printed`: this document only, `CH_BGB_001_BGE-1-I-169`, repeatable.
        #[arg(long = "id", requires = "ocr_printed")]
        ids: Vec<String>,
    },
    /// One-shot, for an entscheidsuche spider that renamed its documents: pairs each new id with the old ids of the same file, read from two of the spider's job files, or with the old id of the same docket a day apart, and merges their decisions into one under the new id; or, with `--twins`, merges the decisions of one text held under several ids of a docket into one holding every provenance. Dry run by default.
    #[command(group = clap::ArgGroup::new("pairing").required(true).args(["spider", "shifted", "twins"]))]
    EntscheidsucheRekey {
        /// The spider whose job files pair the ids, `VD_FindInfo`.
        #[arg(long, requires_all = ["before", "after"])]
        spider: Option<String>,
        /// The job file from before the renaming, `Job_<time>_<id>.json`.
        #[arg(long)]
        before: Option<String>,
        /// The job file from after it.
        #[arg(long)]
        after: Option<String>,
        /// The court whose ids moved by a day, `ZH_SVG`.
        #[arg(long)]
        shifted: Option<String>,
        /// Every court: one text held as several decisions under ids of one docket.
        #[arg(long)]
        twins: bool,
        /// Writes; without it, counts and writes nothing.
        #[arg(long)]
        apply: bool,
    },
    /// The decisions of Monaco's courts Légimonaco serves, read 200 at a time by the day the portal deployed them, each page loaded then kept; the first run reads the stock, each next one what was deployed since.
    SyncLegimonaco {
        /// Spends no time budget.
        #[arg(long)]
        full: bool,
        /// Stops after this many documents.
        #[arg(long)]
        limit: Option<usize>,
        /// Fetches and parses from the start, counts the decisions by court, and loads nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// One country's norms read from its official consolidations, every dated state of a text written as the versions of its articles. A run reads the states never visited and those the listing says were modified since their visit, and rebuilds a text they moved from the base for the states it did not read.
    SyncNorms {
        country: pipeline::NormsCountry,
        /// Which visited states are read again: those modified since, or every one not visited for six days too.
        #[arg(long, value_enum, default_value_t = pipeline::NormsScan::Daily)]
        scan: pipeline::NormsScan,
        /// Reads only the acts with these keys, separated by commas, at their publisher (RS number at Fedlex, a Justel numac, `FR/121.1` for a canton, eJO post ids, CNLEGIS ids or uids, Adala file ids, a Beninese law's uid such as `BJ/LOI-2013-06`, a Justice Laws folder such as `C-46` or `DORS-2007-151`, an e-Laws key such as `92c06` or `900194`, a LégisQuébec or New Brunswick key such as `A-2.1-r2` or `2011-c23`, a BC Laws key such as `14015` or `36-2016`, an Alberta key such as `A-1.4` or `230-1999`, a Yukon key such as `2002-0133` or `R-1980-0303`, a Newfoundland and Labrador key such as `A-14` or `NLR-79-16`, a Manitoba key such as `A2` or `73-2015`, a BWB id such as `BWBR0005289` or `BWBV0001029`, a Tunisian code's slug such as `code-travail-tunisie-tn`, a Lexpol id such as `181151` or a uid such as `FR-PF/LP-2020-34`), or every act under a key (`FR`).
        #[arg(long)]
        only: Option<String>,
        /// Lists at most this many texts at each publisher host.
        #[arg(long)]
        limit: Option<usize>,
        /// Reads every state again and rebuilds each text from it, as if none had been visited.
        #[arg(long)]
        fresh: bool,
        /// Reads no act never visited once this many minutes have passed, and says how many each publisher has left: a first read carries over to the next run.
        /// For ca-mb and ca-nl, first reads the site's indexes, then the pages they list into the cache for this many minutes, those never kept first, then those kept longest ago; without it they load the cache alone.
        /// For pf, first reads Lexpol's listing once a day, then into the cache for this many minutes the pages lacking a version it names, the latest version of each text in force, the texts' older versions, then the codes'; without it pf loads the cache alone.
        #[arg(long)]
        minutes: Option<u64>,
        /// Reads the states a run would read and rebuilds the texts it would write, and writes nothing but a Tunisian code's dataset, to `ingest/cache/justice-tn/`.
        #[arg(long)]
        dry_run: bool,
        /// Reads CNLEGIS's scans, and a Tunisian code's changed Arabic edition, by the OCR on the keys whose tenant starts with this; without it a scan is visited and not written, and a Tunisian code fails.
        #[arg(long)]
        ocr_tenant: Option<String>,
        /// For pf and nc, seconds of pause after each batch of texts written.
        #[arg(long)]
        pace: Option<u64>,
    },
    /// The French decisions of the Belgian courts juportal.be publishes, each page fetched then loaded and kept; each run reads the portal's feeds since the last one.
    SyncJuportal {
        /// Lists the stock instead, by the ECLI search engine and the feeds since 2024, and spends no time budget.
        #[arg(long)]
        full: bool,
        /// `k/n`: only the ECLIs whose hash is `k` modulo `n`, beside the stock's other shards.
        #[arg(long, value_parser = pipeline::parse_shard, requires = "full")]
        shard: Option<(i64, i64)>,
        /// Seconds between two requests at least, 1 by default, twice the last answer's time when the portal answers slower.
        #[arg(long, requires = "full")]
        pace: Option<u64>,
        /// Stops after this many pages.
        #[arg(long)]
        limit: Option<usize>,
        /// Fetches and parses `--limit` pages, 20 by default, and prints a line for each, without the database.
        #[arg(long)]
        dry_run: bool,
    },
    /// The rulings of the Dutch courts data.rechtspraak.nl publishes, each document read then loaded, none kept; each run reads the documents modified since the last one.
    SyncRechtspraak {
        /// Walks the stock instead, decision month by month newest first, skipping what the base holds.
        #[arg(long)]
        full: bool,
        /// The month (`YYYY-MM`) the stock walk starts at; by default the month the last walk stopped at, else the current one.
        #[arg(long, requires = "full")]
        month: Option<String>,
        /// Starts no batch of the stock walk past this many minutes.
        #[arg(long, requires = "full")]
        minutes: Option<u64>,
        /// Stops after this many documents.
        #[arg(long)]
        limit: Option<usize>,
        /// Reads and parses `--limit` documents, 20 by default, and prints a line for each, without the database.
        #[arg(long)]
        dry_run: bool,
    },
    /// The Canadian decisions of A2AJ's dataset, each language a row holds: each court file whose checksum moved since its last load is fetched, kept under `<cache>/a2aj/`, and read row by row.
    SyncA2aj {
        /// Reads only these courts, by their code in the dataset: `SCC`, `FC`, `RAD`, `NSCA`, `ONCA`, `ONLTB`, `BCSC`.
        #[arg(long, value_delimiter = ',')]
        court: Vec<String>,
        /// Reads only the courts loaded once, a court's first load being a hand run at night.
        #[arg(long)]
        followed: bool,
        /// Fetches the files and counts what each court would load and refuse, without the database.
        #[arg(long)]
        dry_run: bool,
    },
    /// CourtListener's case law from a quarterly bulk snapshot, staged in the bucket under `courtlistener/<snapshot>/`, never in the base: each table streamed once into runs by cluster range, then each range joined into cases, one line a case with its docket, citations and opinions. Run under `nice -n 19 ionice -c3`.
    StageCourtlistener {
        /// The snapshot's date, as its files name it: `2026-09-30`.
        #[arg(long)]
        snapshot: String,
        /// `runs` reads the snapshot, `cases` joins the runs staged, `all` both.
        #[arg(long, value_enum, default_value_t)]
        phase: pipeline::CourtlistenerPhase,
        /// Reads this many rows of each table, staged apart under `<snapshot>-limit<n>/`.
        #[arg(long)]
        limit: Option<u64>,
    },
    /// The Obwalden decisions of OpenCaseLaw's dataset, its court file read whole: each entry naming a ruling of a body the table holds is loaded, the opinions, reports, rule texts and essays refused.
    SyncOpencaselaw {
        /// Reads the file and prints what it would load and refuse, without the database.
        #[arg(long)]
        dry_run: bool,
    },
    /// The arrêts of the Belgian Conseil du contentieux des étrangers, from rvv-cce.be, French then Dutch then German: the months whose count moved are listed again, then each arrêt's PDF the base lacks, kept in the bucket.
    SyncCce {
        /// Spends no time budget: the stock.
        #[arg(long)]
        full: bool,
        /// `k/n`: only the months whose `year * 12 + month - 1` is `k` modulo `n`, beside the stock's other shards.
        #[arg(long, value_parser = pipeline::parse_shard, requires = "full")]
        shard: Option<(i64, i64)>,
        /// Seconds between two requests to the site, 10 by default, its `Crawl-delay`.
        #[arg(long, requires = "full")]
        pace: Option<u64>,
        /// Stops after this many PDFs fetched.
        #[arg(long)]
        limit: Option<usize>,
        /// Lists each language's newest month's first page, fetches and parses `--limit` PDFs of it, 3 by default, and prints a line for each, without the database or the bucket.
        #[arg(long)]
        dry_run: bool,
        /// Writes these arrêts over, read again from the bucket and the kept months, without asking the site.
        #[arg(long, value_delimiter = ',', conflicts_with_all = ["full", "limit", "dry_run"])]
        only: Vec<u32>,
    },
    /// The Belgian Conseil d'État's arrêts from raadvst-consetat.be, French then Dutch then German: `--fetch` lists the years whose count moved and keeps each document's PDF in the bucket, one request at a time; without it, the documents the bucket holds and the base lacks are written, with no request.
    SyncRaadvst {
        /// Reads the site into the kept years and the bucket, writing nothing to the base.
        #[arg(long)]
        fetch: bool,
        /// Fetches or writes this many documents at most.
        #[arg(long)]
        limit: Option<usize>,
        /// Parses `--limit` documents from the bucket, 200 by default, and prints each one's fields and where it would go, writing nothing.
        #[arg(long, conflicts_with = "fetch")]
        dry_run: bool,
        /// Writes over, from the bucket, the documents the base already holds from this source.
        #[arg(long, conflicts_with = "fetch")]
        again: bool,
        /// With `--again`, only these arrêts' documents.
        #[arg(long, value_delimiter = ',', requires = "again")]
        only: Vec<u32>,
        /// Moves each document written whose text is in another language than its path names to its text's, from the base alone; with `--dry-run`, counts them.
        #[arg(long, conflicts_with_all = ["fetch", "again", "limit"])]
        relabel: bool,
    },
    /// The decisions African courts publish on their own sites (cc-bj, hcc-mg, jurisprudence-mg), each listing walked newest first, each new decision read once, loaded, then kept under `<state_dir>/ingest/court-sites/`; a PDF without a text layer is counted with its pages, and left.
    SyncCourtSites {
        /// A site, repeatable; by default every site still publishing.
        #[arg(long = "site")]
        sites: Vec<String>,
        /// Walks each listing to its end, with no time budget.
        #[arg(long)]
        full: bool,
        /// Stops after this many decisions.
        #[arg(long)]
        limit: Option<usize>,
        /// Starts no listing page of a site past this many minutes after its first, `--full` aside.
        #[arg(long, default_value_t = 10)]
        minutes: u64,
        /// Reads each site's first listing page and `--limit` of its decisions, 5 by default, and prints a line for each, without the database.
        #[arg(long)]
        dry_run: bool,
        /// Reads the scans on the OCR keys whose tenant starts with this, every key otherwise.
        #[arg(long)]
        ocr_tenant: Option<String>,
    },
    /// Keeps in the bucket the PDF of each decision a court site loaded, fetched at the site's pace when the bucket lacks it.
    CourtSitePdfs {
        /// A site, repeatable; by default every site.
        #[arg(long = "site")]
        sites: Vec<String>,
    },
    /// The decisions of Luxembourg's judicial order the Administration judiciaire publishes on data.public.lu, one archive per dataset and year, each archive uploaded again since its last load read whole.
    SyncJusticeLu {
        /// Reads every archive, with no time budget.
        #[arg(long)]
        full: bool,
        /// A dataset's slug, `cour-de-cassation-1`, repeatable.
        #[arg(long = "dataset")]
        datasets: Vec<String>,
        /// Counts the archives and megabytes of each dataset, and loads nothing.
        #[arg(long, conflicts_with = "full")]
        list: bool,
    },
    /// The rulings of Luxembourg's Cour constitutionnelle the Mémorial published, from Legilux: each one never visited or whose file Legilux modified since, from its Akoma Ntoso file, else cut from its issue's PDF.
    SyncLegiluxRulings {
        /// Reads every ruling, visited or not.
        #[arg(long)]
        full: bool,
    },
    /// The decisions Legalis publishes, from legalis.net: its sitemap, then each page new or modified since its last visit, kept under `<state_dir>/ingest/legalis/html/`.
    SyncLegalis {
        /// Spends no time budget.
        #[arg(long)]
        full: bool,
        /// Stops after this many pages fetched.
        #[arg(long)]
        limit: Option<usize>,
        /// Fetches and keeps the pages, tells what the load would do, loads nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Import joined Brazilian STJ journal metadata and decision text from JSON Lines.
    LoadStj {
        file: std::path::PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// The newest rulings of Canadian courts from their Decisia sites, one request every 30 s through the egress gateway: each court's newest until a listing page holds none the base lacks, each page kept under `<cache>/decisia/{source}/`.
    SyncDecisia {
        /// The A2AJ datasets of the courts to read, `SCC`, `FCA`, `FC`, `TCC`, `CMAC`, `ONCA`; every one when absent.
        #[arg(long, value_delimiter = ',')]
        court: Vec<String>,
        /// Stops after this many pages fetched.
        #[arg(long)]
        limit: Option<usize>,
        /// Fetches and parses, keeps the pages, loads nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Loads the JuriCAF pages fetched by `sync-juricaf`, under `<state_dir>/ingest/juricaf-probe/html/`.
    JuricafProbe {
        /// Folder of the HTML pages, `<state_dir>/ingest/juricaf-probe/html` by default.
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        #[arg(long, value_enum, default_value_t = pipeline::IngestMode::MissingHash)]
        mode: pipeline::IngestMode,
        /// Writes nothing, and counts where each page would go.
        #[arg(long)]
        dry_run: bool,
        /// `SLUG`: a page of an attach-only court written as a decision of its own, one its
        /// court's site lacks.
        #[arg(long = "create")]
        creates: Vec<String>,
        /// `SLUG=PUBLIC_ID`: a page of an attach-only court written, or moved, onto this decision.
        #[arg(long = "attach", value_parser = parse_attach)]
        attaches: Vec<(String, String)>,
    },
    /// Backfill `article_scope` depuis les compteurs d'applicabilité
    /// outre-mer : `etend`/`ecarte` vers NC/PF/WF/TF, version cible résolue par
    /// l'ancre de rédaction ou gelée à la date du compteur. Dry-run par défaut.
    ScopeBackfillCompteurs {
        /// Collectivité : PF, NC, WF ou TF.
        #[arg(long, default_value = "PF")]
        collectivite: String,
        /// Restreint à un texte (LEGITEXT…) pour un pilote ciblé.
        #[arg(long)]
        text_uid: Option<String>,
        /// Écrit en base (sinon dry-run).
        #[arg(long)]
        apply: bool,
    },
    /// Backfill Alsace-Moselle : clauses des trois départements →
    /// restreint/ecarte `geo:FR-ALS`, textes entièrement locaux →
    /// `legal_text.default_scope`. Dry-run par défaut.
    ScopeBackfillAlsace {
        /// Écrit en base (sinon dry-run).
        #[arg(long)]
        apply: bool,
    },
    /// Backfill `solution_uid` dans les `source_fields` CNDA : les provenances
    /// écrites avant que le parser ne pose la clé ne la portent pas, et la
    /// ré-extraction rend alors la déduction générique au lieu du dispositif lu.
    /// Recalculé depuis `(full_text, source_fields)`, sans re-télécharger.
    /// Dry-run par défaut.
    BackfillCndaSolution {
        /// Écrit en base (sinon dry-run).
        #[arg(long)]
        apply: bool,
    },
    /// Charge un registre d'entités : SIRENE, RNA, annuaire des avocats (CNB)
    /// ou avocats aux Conseils (`oacc:`, snapshot curé) — découverte data.gouv +
    /// download streamé (bulk) ou lecture du JSON curé sous
    /// `ingest/corpus/registries/`. Writes only what changed; SIRENE, RNA and `oacc:` by
    /// chunks of uids, each committed on its own, so a rerun resumes. SIGUSR1 holds the
    /// chunks, SIGUSR2 releases them.
    Registries {
        #[arg(value_enum)]
        source: pipeline::RegistrySource,
        /// SIRENE : charge aussi l'historique des dénominations (périodes closes).
        #[arg(long)]
        with_history: bool,
        /// SIRENE, RNA, `oacc:`: staged rows per written chunk.
        #[arg(long, default_value_t = pipeline::REGISTRY_CHUNK)]
        chunk: i64,
        /// SIRENE, RNA, `oacc:`: minutes after which no chunk starts.
        #[arg(long)]
        minutes: Option<u64>,
    },
    /// Resolves the pending actor keys against `entity` (after the monthly
    /// registry reload).
    PartiesRelink {
        /// Toutes les passes pleines (dépliage SIRENE/RNA) — one-shot post-reload
        /// de registre. Sans le flag : passe « cabinets normalisés » + recount
        /// annuaire (hebdo).
        #[arg(long)]
        full: bool,
    },
    /// Re-judges the links legal persons hold by the guards of new links, by chunks
    /// of decision ids, resumable from the id the last run logged.
    PartiesRejudge {
        /// First decision id.
        #[arg(long, default_value_t = 0)]
        from: i64,
        /// Decision ids per transaction.
        #[arg(long, default_value_t = 20_000)]
        chunk: i64,
        /// Minutes after which no chunk starts.
        #[arg(long)]
        minutes: u64,
    },
    /// Charge la vérité terrain du quantum en base, à `PC_GOLD_VERSION`. La
    /// source reste les JSON versionnés en LFS. Idempotent.
    LoadQuantumGold {
        /// Répertoire des records, un JSON par décision nommé de son
        /// `source_uid`, barre doublée en tirets bas.
        #[arg(long)]
        dir: std::path::PathBuf,
    },
    /// Two readings of a campaign, JSONL `{source_uid, quantum}`: the first one's
    /// record at `PC_READING_VERSION`, its rows under the publication guards.
    /// Idempotent.
    LoadQuantumReadings {
        /// The two readings, first then second.
        #[arg(long = "lecture", required = true, num_args = 2)]
        lectures: Vec<std::path::PathBuf>,
    },
    /// Deterministic quantum pass, sure mode, over the fonds decisions that name
    /// a bodily-injury poste; written at `PC_EXTRACT_VERSION`, under the manual
    /// revisions. Idempotent.
    QuantumExtract {
        /// Reads only the first N decisions of the fonds (tuning).
        #[arg(long)]
        limit: Option<usize>,
        /// Reads only these decisions of the fonds, by internal id; repeatable.
        #[arg(long = "decision")]
        decisions: Vec<i64>,
    },
    /// Applicability: the assertions (places, window, version) compiled from the
    /// versions, the text's counters and the repository's default table.
    #[command(subcommand)]
    Assertions(AssertionsCommand),
    /// Maintenance DB (sous-commandes).
    #[command(subcommand)]
    Db(DbCommand),
}

#[derive(Subcommand, Clone)]
enum ActesAction {
    /// Finds the feeds whose header names `DELIB_OBJET` and `DELIB_URL`, in OpenDataSoft's federated catalogue and among data.gouv.fr's datasets declaring the SCDL schema or found by searching `délibérations`, and stores them with Digitech's portals of the embedded table.
    Discover {
        /// Logs the feeds found, stores nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Reads each feed's rows as its CSV downloads, and each Digitech portal's acts, eight domains at once, a domain's portals one after another, one request at a time; stores the acts not seen before or changed since.
    List {
        /// Reads this feed alone.
        #[arg(long)]
        feed: Option<String>,
        /// Lists the portals of the embedded table, or `--feed` alone, and logs what each holds; stores nothing.
        #[arg(long)]
        dry_run: bool,
        /// Reads each portal from its first act rather than from 92 days before its last listing.
        #[arg(long)]
        full: bool,
    },
    /// Fetches the acts listed newest first, eight hosts at once, each host one request at a time; the pages without text wait for the OCR.
    Fetch {
        /// Stops after this many minutes.
        #[arg(long)]
        minutes: Option<u64>,
        /// Fetches this feed's acts alone.
        #[arg(long)]
        feed: Option<String>,
        /// Fetches this host's acts alone.
        #[arg(long)]
        host: Option<String>,
    },
    /// Puts back in the fetch queue the acts of a host closed in a state, as never visited.
    Requeue {
        #[arg(long)]
        host: String,
        #[arg(long, value_enum)]
        state: ClosedActState,
    },
    /// Looks up through the Recherche d'entreprises API the départements of the authorities whose acts no commune places, a région under each of its départements, writes each act's départements, and counts the acts per départements and nature.
    Place,
    /// Reads the acts' scanned pages through the OCR pool, newest first, once the recueils' scans are read; a page's answer kept beside the PDF.
    Ocr {
        /// Reads every page of the acts listed in this file, one id a line, rather than the queue.
        #[arg(long)]
        ids: Option<std::path::PathBuf>,
        /// Stops once this many pages are sent.
        #[arg(long)]
        pages: Option<usize>,
        /// Stops after this many minutes.
        #[arg(long)]
        minutes: Option<u64>,
    },
}

/// A state that takes a local authority's act out of the fetch queue.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum ClosedActState {
    Gone,
    NotPdf,
    Oversized,
    Unreadable,
    Failed,
}

impl ClosedActState {
    fn column(self) -> &'static str {
        match self {
            Self::Gone => "gone",
            Self::NotPdf => "not_pdf",
            Self::Oversized => "oversized",
            Self::Unreadable => "unreadable",
            Self::Failed => "failed",
        }
    }
}

/// A fonds whose text `ocr-rebuild` rewrites.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum OcrFonds {
    Circulaires,
    Bulletins,
    Raa,
}

#[derive(Subcommand, Clone)]
enum AssertionsCommand {
    /// Compiles the texts never compiled or modified within `--days` days;
    /// `--full` rereads the whole fund and writes only what changed.
    Compile {
        #[arg(long)]
        full: bool,
        #[arg(long, default_value_t = 3)]
        days: i32,
        /// A single text, whose rows are printed in dry-run.
        #[arg(long)]
        text_uid: Option<String>,
        #[arg(long)]
        dry_run: bool,
        /// Starts no batch of texts with an article after this many seconds, then
        /// compiles the texts without one and ends with success.
        #[arg(long = "stop-after", value_name = "SECS")]
        stop_after: Option<u64>,
    },
    /// The three-term control per unfolded place: overlap, gap, inversion, and
    /// the versions without a state. Reports, breaks nothing.
    Control,
    /// Rebuilds `text_place_coverage` and the natures from the assertions
    /// already written, without recompiling. Replayable.
    Coverage,
}

#[derive(Subcommand)]
enum DbCommand {
    /// ANALYZE des tables.
    Analyze,
    /// Maintenance hebdomadaire des tables de recherche : REINDEX TABLE
    /// CONCURRENTLY + VACUUM, sans indisponibilité.
    ReindexSearch,
    /// VACUUM FULL des tables de recherche — repli MANUEL : compacte heap et
    /// TOAST en rendant l'espace à l'OS, au prix d'un lock exclusif par table.
    /// Hors chaîne planifiée.
    VacuumFull,
    /// GC des tokens/clients MCP expirés.
    GcMcp,
    /// Préchauffe le cache (prewarm).
    Prewarm,
    /// Purge les tombstones **orphelins** (retraits totaux : retirés, vidés,
    /// sans provenance active). Dry-run par défaut ; `--apply` pour supprimer.
    PurgeOrphanTombstones {
        /// Supprime réellement. Sans ce flag : compte + échantillon, aucune
        /// suppression.
        #[arg(long)]
        apply: bool,
    },
    /// Writes each passage's scope seat and seat paths from its decision, in id order, a vacuum
    /// every `--vacuum-every` rows written so the next batches reuse the space; resumes from `--from-id`.
    FillChunkSeats {
        #[arg(long, default_value_t = 0)]
        from_id: i64,
        #[arg(long, default_value_t = 10_000)]
        batch: i64,
        #[arg(long, default_value_t = 300_000)]
        vacuum_every: u64,
        /// Stops after this long, under the watchdog.
        #[arg(long, default_value_t = 12_600)]
        max_secs: u64,
    },
}

impl Command {
    /// The run's own `--minutes`, after which no chunk starts.
    fn chunk_minutes(&self) -> Option<u64> {
        match self {
            Command::Registries { minutes, .. } => *minutes,
            Command::PartiesRejudge { minutes, .. } => Some(*minutes),
            _ => None,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Command::Chain { .. } => "chain",
            Command::Sync => "sync",
            Command::JudilibreRanges => "judilibre-ranges",
            Command::Analyze => "analyze",
            Command::Migrate => "migrate",
            Command::Credential { .. } => "credential",
            Command::Submissions { .. } => "submissions",
            Command::Names { .. } => "names",
            Command::Renvois => "renvois",
            Command::AliasCandidats { .. } => "alias-candidats",
            Command::UsageTerms { .. } => "usage-terms",
            Command::Ingest { .. } => "ingest",
            Command::Refetch { .. } => "refetch",
            Command::OpendataByDecision { .. } => "opendata-by-decision",
            Command::JudilibreReconcile { .. } => "judilibre-reconcile",
            Command::ReextractFields { .. } => "reextract-fields",
            Command::ResolveSeats { .. } => "resolve-seats",
            Command::ResolveFormations { .. } => "resolve-formations",
            Command::EmbedMissing { .. } => "embed-missing",
            Command::EmbedNorms { .. } => "embed-norms",
            Command::EmbedParliament { .. } => "embed-parliament",
            Command::EmbedPublications { .. } => "embed-publications",
            Command::PurgeReverses => "purge-reverses",
            Command::Withdraw { .. } => "withdraw",
            Command::GenerateSummaries { .. } => "generate-summaries",
            Command::MoveReaderSummaries { .. } => "move-reader-summaries",
            Command::UpgradeSummariesCommentaries { .. } => "upgrade-summaries-commentaries",
            Command::RecollageSummaries { .. } => "recollage-summaries",
            Command::RecleanSummaries => "reclean-summaries",
            Command::SummaryInputs { .. } => "summary-inputs",
            Command::SummaryFinish { .. } => "summary-finish",
            Command::SummaryBatch { .. } => "summary-batch",
            Command::ResyncLegalArrays => "resync-legal-arrays",
            Command::Precompute => "precompute",
            Command::ResyncJurisdictionCounts => "resync-jurisdiction-counts",
            Command::ResyncCorpusCounts => "resync-corpus-counts",
            Command::RekeyCnb { .. } => "rekey-cnb",
            Command::CnbHistory { .. } => "cnb-history",
            Command::DeriveAffiliations { .. } => "derive-affiliations",
            Command::DeriveArticleStates { .. } => "derive-article-states",
            Command::Reconcile => "reconcile",
            Command::Sitemap { .. } => "sitemap",
            Command::Indexnow { .. } => "indexnow",
            Command::IndexnowFormer { .. } => "indexnow-former",
            Command::DisposableDomains => "disposable-domains",
            Command::Legi { .. } => "legi",
            Command::SyncLegi => "sync-legi",
            Command::AuditLegiVersions { .. } => "audit-legi-versions",
            Command::RedateDilaVersions { .. } => "redate-dila-versions",
            Command::LegiDropPlaceholders { .. } => "legi-drop-placeholders",
            Command::BackfillLinks { .. } => "backfill-links",
            Command::BackfillToc { .. } => "backfill-toc",
            Command::BackfillTextes { .. } => "backfill-textes",
            Command::BackfillTextLanguages { .. } => "backfill-text-languages",
            Command::Kali { .. } => "kali",
            Command::SyncKali => "sync-kali",
            Command::RequalifierKali { .. } => "requalifier-kali",
            Command::Annonces { .. } => "annonces",
            Command::AnnoncesCouverture { .. } => "annonces-couverture",
            Command::AnnoncesBackfill { .. } => "annonces-backfill",
            Command::AnnoncesContenu { .. } => "annonces-contenu",
            Command::AnnoncesEnrichir { .. } => "annonces-enrichir",
            Command::AnnoncesDecp { .. } => "annonces-decp",
            Command::AnnoncesDiscover => "annonces-discover",
            Command::AnnoncesSonderLiens { .. } => "annonces-sonder-liens",
            Command::AnnoncesRegulariser { .. } => "annonces-regulariser",
            Command::AnnoncesResoudre { .. } => "annonces-resoudre",
            Command::AnnoncesJumeler { .. } => "annonces-jumeler",
            Command::Bofip { .. } => "bofip",
            Command::SyncBofip => "sync-bofip",
            Command::SyncBofipRetired { .. } => "sync-bofip-retired",
            Command::SyncBoss { .. } => "sync-boss",
            Command::SyncCirculaires => "sync-circulaires",
            Command::SyncCirculairesBodies { .. } => "sync-circulaires-bodies",
            Command::ProbeCurated => "probe-curated",
            Command::SyncBoMa { .. } => "sync-bo-ma",
            Command::SyncBoMaActs { .. } => "sync-bo-ma-acts",
            Command::SyncJoradp { .. } => "sync-joradp",
            Command::SyncJors { .. } => "sync-jors",
            Command::SyncJoSgg { .. } => "sync-jo-sgg",
            Command::SyncJoTg { .. } => "sync-jo-tg",
            Command::SyncJort { .. } => "sync-jort",
            Command::SyncBulletins { .. } => "sync-bulletins",
            Command::BucketCompress { .. } => "bucket-compress",
            Command::OcrPdf { .. } => "ocr-pdf",
            Command::OcrRebuild { .. } => "ocr-rebuild",
            Command::OcrPages { .. } => "ocr-pages",
            Command::SyncQuestions { .. } => "sync-questions",
            Command::SyncParliament { .. } => "sync-parliament",
            Command::SyncParliamentAmendments { .. } => "sync-parliament-amendments",
            Command::SyncParliamentDebates { .. } => "sync-parliament-debates",
            Command::SyncParliamentTexts { .. } => "sync-parliament-texts",
            Command::SyncServicePublic => "sync-service-public",
            Command::BackfillTreatyBodies => "backfill-treaty-bodies",
            Command::SyncAriane { .. } => "sync-ariane",
            Command::SyncCeList => "sync-ce-list",
            Command::SyncWikiNames => "sync-wiki-names",
            Command::SyncDoctrineNames { .. } => "sync-doctrine-names",
            Command::SyncHal { .. } => "sync-hal",
            Command::SyncDoctrineOai { .. } => "sync-doctrine-oai",
            Command::SeedArticleCommentaires => "seed-article-commentaires",
            Command::ExtractTextRefs => "extract-text-refs",
            Command::Jorf { .. } => "jorf",
            Command::SyncJorf => "sync-jorf",
            Command::JorfUnnumbered => "jorf-unnumbered",
            Command::JorfPublications => "jorf-publications",
            Command::TreatyArticles { .. } => "treaty-articles",
            Command::TreatyParties => "treaty-parties",
            Command::BackfillArticleText { .. } => "backfill-article-text",
            Command::BackfillDecisionText { .. } => "backfill-decision-text",
            Command::RecaseTexts { .. } => "recase-texts",
            Command::RestorePar { .. } => "restore-par",
            Command::AnnexStarts => "annex-starts",
            Command::HeadnoteTags => "headnote-tags",
            Command::AssignSlugs => "assign-slugs",
            Command::DropCountrySuffix => "drop-country-suffix",
            Command::RemintTextSlugs { .. } => "remint-text-slugs",
            Command::AuditTocPaths => "audit-toc-paths",
            Command::RefileUnionTexts => "refile-union-texts",
            Command::BackfillTextRoles => "backfill-text-roles",
            Command::StampTexts => "stamp-texts",
            Command::MoveChronicle { .. } => "move-chronicle",
            Command::RenameTexts { .. } => "rename-texts",
            Command::RekeyArticleKeys => "rekey-article-keys",
            Command::RekeyIdentityKeys => "rekey-identity-keys",
            Command::DestarArticleKeys { .. } => "destar-article-keys",
            Command::LoadLegalCorpus { .. } => "load-legal-corpus",
            Command::TextAliases { .. } => "text-aliases",
            Command::IngestEuCatalog { .. } => "ingest-eu-catalog",
            Command::SyncEuCatalog { .. } => "sync-eu-catalog",
            Command::EuBodies { .. } => "eu-bodies",
            Command::JournalRulings { .. } => "journal-rulings",
            Command::MoveToJournal { .. } => "move-to-journal",
            Command::SyncEuJorf { .. } => "sync-eu-jorf",
            Command::MergeEuSwappedUids { .. } => "merge-eu-swapped-uids",
            Command::SyncEuLaw { .. } => "sync-eu-law",
            Command::FillEuLawPreambles { .. } => "fill-eu-law-preambles",
            Command::IngestEuRproc { .. } => "ingest-eu-rproc",
            Command::StampFreshness => "stamp-freshness",
            Command::Invariants => "invariants",
            Command::ReadingRanks => "reading-ranks",
            Command::RelabelSources => "relabel-sources",
            Command::CanonicalizeSourceLabels => "canonicalize-source-labels",
            Command::IngestDila { .. } => "ingest-dila",
            Command::SyncDila { .. } => "sync-dila",
            Command::BackfillEcli => "backfill-ecli",
            Command::BuildSuggest => "build-suggest",
            Command::BackfillCanonicalRef { .. } => "backfill-canonical-ref",
            Command::MergeCrossSourceDuplicates => "merge-cross-source-duplicates",
            Command::AbsorbCopies { .. } => "absorb-copies",
            Command::MergeJuricafTwins { .. } => "merge-juricaf-twins",
            Command::MergeLanguagePairs { .. } => "merge-language-pairs",
            Command::AnalyzeFalseMerges => "analyze-false-merges",
            Command::ProbeIdentity { .. } => "probe-identity",
            Command::SeedJurisdictions => "seed-jurisdictions",
            Command::IngestCedh { .. } => "ingest-cedh",
            Command::CacheCedh { .. } => "cache-cedh",
            Command::IngestCjue { .. } => "ingest-cjue",
            Command::SyncCedh { .. } => "sync-cedh",
            Command::SyncCeds { .. } => "sync-ceds",
            Command::SyncUndl { .. } => "sync-undl",
            Command::SyncIcj { .. } => "sync-icj",
            Command::SyncCjue => "sync-cjue",
            Command::SyncCourtSummaries { .. } => "sync-court-summaries",
            Command::BackfillCjueJoinedCases { .. } => "backfill-cjue-joined-cases",
            Command::SyncCeConclusions { .. } => "sync-ce-conclusions",
            Command::PageCjueConclusions { .. } => "page-cjue-conclusions",
            Command::ConclusionsAuthors => "conclusions-authors",
            Command::BackfillCjueTitles { .. } => "backfill-cjue-titles",
            Command::IngestCnda { .. } => "ingest-cnda",
            Command::SyncCnda => "sync-cnda",
            Command::IngestDdd { .. } => "ingest-ddd",
            Command::InpiDeeds { .. } => "inpi-deeds",
            Command::InpiDeedsIndex => "inpi-deeds-index",
            Command::SyncDdd { .. } => "sync-ddd",
            Command::SyncAdlc { .. } => "sync-adlc",
            Command::SyncCada { .. } => "sync-cada",
            Command::SyncCcomptes { .. } => "sync-ccomptes",
            Command::SyncCnilSite { .. } => "sync-cnil-site",
            Command::SyncCtn { .. } => "sync-ctn",
            Command::SyncAcco { .. } => "sync-acco",
            Command::OcrAcco { .. } => "ocr-acco",
            Command::SyncComeu { .. } => "sync-comeu",
            Command::SyncAmf { .. } => "sync-amf",
            Command::SyncJuradmSite { .. } => "sync-juradm-site",
            Command::LoadRgd { .. } => "load-rgd",
            Command::MergeRgdTwins { .. } => "merge-rgd-twins",
            Command::LoadLebon { .. } => "load-lebon",
            Command::SyncCcSite => "sync-cc-site",
            Command::SyncCcCommentaries { .. } => "sync-cc-commentaries",
            Command::SyncConsiliaweb { .. } => "sync-consiliaweb",
            Command::ExpireNamed => "expire-named",
            Command::Raa { .. } => "raa",
            Command::RaaResplit { .. } => "raa-resplit",
            Command::Actes {
                action: ActesAction::Discover { .. },
            } => "actes:discover",
            Command::Actes {
                action: ActesAction::List { .. },
            } => "actes:list",
            Command::Actes {
                action: ActesAction::Fetch { .. },
            } => "actes:fetch",
            Command::Actes {
                action: ActesAction::Requeue { .. },
            } => "actes:requeue",
            Command::Actes {
                action: ActesAction::Place,
            } => "actes:place",
            Command::Actes {
                action: ActesAction::Ocr { .. },
            } => "actes:ocr",
            Command::Gazette { .. } => "gazette",
            Command::SyncJuricaf { .. } => "sync-juricaf",
            Command::SyncEntscheidsuche { .. } => "sync-entscheidsuche",
            Command::EntscheidsucheRekey { .. } => "entscheidsuche-rekey",
            Command::SyncLegimonaco { .. } => "sync-legimonaco",
            Command::SyncNorms { .. } => "sync-norms",
            Command::SyncJuportal { .. } => "sync-juportal",
            Command::SyncRechtspraak { .. } => "sync-rechtspraak",
            Command::SyncJusticeLu { .. } => "sync-justice-lu",
            Command::SyncLegiluxRulings { .. } => "sync-legilux-rulings",
            Command::SyncCce { .. } => "sync-cce",
            Command::SyncRaadvst { .. } => "sync-raadvst",
            Command::StageCourtlistener { .. } => "stage-courtlistener",
            Command::SyncOpencaselaw { .. } => "sync-opencaselaw",
            Command::SyncA2aj { .. } => "sync-a2aj",
            Command::SyncCourtSites { .. } => "sync-court-sites",
            Command::CourtSitePdfs { .. } => "court-site-pdfs",
            Command::LoadStj { .. } => "load-stj",
            Command::SyncDecisia { .. } => "sync-decisia",
            Command::SyncLegalis { .. } => "sync-legalis",
            Command::JuricafProbe { .. } => "juricaf-probe",
            Command::ScopeBackfillCompteurs { .. } => "scope-backfill-compteurs",
            Command::ScopeBackfillAlsace { .. } => "scope-backfill-alsace",
            Command::BackfillCndaSolution { .. } => "backfill-cnda-solution",
            Command::Registries { .. } => "registries",
            Command::PartiesRelink { .. } => "parties-relink",
            Command::PartiesRejudge { .. } => "parties-rejudge",
            Command::LoadQuantumGold { .. } => "load-quantum-gold",
            Command::LoadQuantumReadings { .. } => "load-quantum-readings",
            Command::QuantumExtract { .. } => "quantum-extract",
            Command::Assertions(AssertionsCommand::Compile { .. }) => "assertions:compile",
            Command::Assertions(AssertionsCommand::Control) => "assertions:control",
            Command::Assertions(AssertionsCommand::Coverage) => "assertions:coverage",
            Command::Db(DbCommand::Analyze) => "db:analyze",
            Command::Db(DbCommand::ReindexSearch) => "db:reindex-search",
            Command::Db(DbCommand::VacuumFull) => "db:vacuum-full",
            Command::Db(DbCommand::GcMcp) => "db:gc-mcp",
            Command::Db(DbCommand::Prewarm) => "db:prewarm",
            Command::Db(DbCommand::PurgeOrphanTombstones { .. }) => "db:purge-orphan-tombstones",
            Command::Db(DbCommand::FillChunkSeats { .. }) => "db:fill-chunk-seats",
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let settings = Settings::from_env()?;

    let _telemetry_guard = init_telemetry(&cli.log_level, &settings)?;
    install_panic_hook();
    lj_sources_annonces::poser_sortie(Some(settings.egress_proxy.clone()));

    let result = match cli.command {
        Command::Chain { kind, plan: false } => chain::run(kind).await,
        Command::Chain { kind, plan: true } => chain::walk(kind).await,
        command => {
            let watchdog_secs = direct_watchdog_secs(&command, settings.watchdog_secs);
            run_with_watchdog(command, watchdog_secs).await
        }
    };
    arm_teardown_sentinel();
    result
}

/// What a run with `--minutes` may take past them: the chunk under way, then the closing count.
const PAST_MINUTES_SECS: u64 = 900;

/// The setting, raised so a run's own `--minutes` ends it before the watchdog does; 0 stays off.
fn direct_watchdog_secs(command: &Command, setting: u64) -> u64 {
    match command.chunk_minutes() {
        Some(minutes) if setting > 0 => setting.max(minutes * 60 + PAST_MINUTES_SECS),
        _ => setting,
    }
}

/// Délai accordé au teardown post-commande (flush télémétrie + drop du
/// runtime) avant que la sentinelle ne considère le process comme coincé.
const TEARDOWN_SENTINEL_SECS: u64 = 60;

fn arm_teardown_sentinel() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(TEARDOWN_SENTINEL_SECS));
        eprintln!(
            "lj-ingest: teardown stuck > {TEARDOWN_SENTINEL_SECS} s, thread state before abort:"
        );
        if let Ok(tasks) = std::fs::read_dir("/proc/self/task") {
            for task in tasks.flatten() {
                let path = task.path();
                let read = |f: &str| {
                    std::fs::read_to_string(path.join(f))
                        .unwrap_or_default()
                        .trim()
                        .to_string()
                };
                // stat : champ 3 = état (R/S/D/…), juste après le `comm`
                // parenthésé (qui peut contenir espaces et parenthèses → on
                // coupe après la DERNIÈRE parenthèse fermante).
                let stat = read("stat");
                let state = stat
                    .rsplit(')')
                    .next()
                    .and_then(|rest| rest.split_whitespace().next())
                    .unwrap_or("?")
                    .to_string();
                eprintln!(
                    "  tid={} comm={} state={} wchan={}",
                    task.file_name().to_string_lossy(),
                    read("comm"),
                    state,
                    read("wchan"),
                );
            }
        }
        std::process::abort();
    });
}

async fn run_with_watchdog(command: Command, watchdog_secs: u64) -> Result<()> {
    let phase = command.label();
    let started = Instant::now();
    tracing::info!(phase, "lj-ingest command: start");

    let result = if watchdog_secs == 0 {
        dispatch(command).await.map(Some)
    } else {
        let watchdog = Duration::from_secs(watchdog_secs);
        let command =
            lj_sources::publisher::GIVE_UP_BY.scope(started + watchdog, dispatch(command));
        match tokio::time::timeout(watchdog, command).await {
            Ok(inner) => inner.map(Some),
            Err(_) => Ok(None),
        }
    };

    let elapsed_s = started.elapsed().as_secs();
    match result {
        Ok(Some(())) => {
            tracing::info!(phase, elapsed_s, "lj-ingest command: success");
            Ok(())
        }
        Ok(None) => {
            tracing::error!(
                phase,
                elapsed_s,
                watchdog_secs,
                "lj-ingest command: watchdog deadline exceeded, aborting"
            );
            Err(anyhow!(
                "watchdog: la commande `{phase}` a dépassé {watchdog_secs} s"
            ))
        }
        Err(e) => {
            // `{e:#}` et non `{e}` : l'alternate déplie la chaîne anyhow sur une ligne.
            tracing::error!(phase, elapsed_s, error = %format!("{e:#}"), "lj-ingest command: failed");
            Err(e)
        }
    }
}

fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(panic = %info, "panic lj-ingest");
        default(info);
    }));
}

fn init_telemetry(log_level: &str, settings: &Settings) -> Result<TelemetryGuard> {
    let level = logging::resolve_level(Some(log_level));
    // `rustls_platform_verifier` logs each invalid certificate of the thousands of buyer sites
    // probed at ERROR, usvg warns on each glyph no face carries, 1.8 a page of the ACCO scans
    // drawn for the OCR. The builder's default directive applies to an empty string alone.
    let filter = EnvFilter::builder()
        .with_default_directive(level.into())
        .parse_lossy(format!(
            "{level},rustls_platform_verifier=off,usvg::text=error"
        ));

    let otlp = match (
        settings.grafana_otlp_endpoint.clone(),
        settings.grafana_otlp_user.clone(),
        settings.grafana_cloud_api_key.clone(),
    ) {
        (Some(endpoint), Some(user), Some(api_key)) => Some(OtlpCreds {
            endpoint,
            user,
            api_key,
        }),
        _ => None,
    };

    lj_telemetry::init(InitOpts {
        filter,
        json: logging::json_format(),
        service_name: settings.otel_service_name.clone(),
        deployment_environment: settings.deployment_environment.clone(),
        host_name: settings.host_name.clone(),
        container_name: settings.container_name.clone(),
        otlp_log_filter: Targets::new().with_default(LevelFilter::INFO),
        otlp,
    })
}

async fn dispatch(command: Command) -> Result<()> {
    match command {
        Command::Chain { .. } => unreachable!("Command::Chain est déroulée par main"),
        Command::Sync => cmd_sync().await,
        Command::JudilibreRanges => cmd_judilibre_ranges().await,
        Command::Analyze => cmd_analyze(),
        Command::Migrate => cmd_migrate().await,
        Command::Submissions { action } => match action {
            SubmissionsAction::List => pipeline::submissions::list().await,
            SubmissionsAction::Show { id } => pipeline::submissions::show(id).await,
            SubmissionsAction::Approve {
                id,
                court,
                number,
                date,
                name,
                code,
            } => {
                let approval = pipeline::submissions::Approval {
                    court,
                    number,
                    date,
                    name,
                    code,
                };
                pipeline::submissions::approve(id, approval).await
            }
            SubmissionsAction::Reject { id } => pipeline::submissions::reject(id).await,
            SubmissionsAction::Load { dir, dry_run, mode } => {
                pipeline::submissions::load(&dir, dry_run, mode).await
            }
        },
        Command::Names { action } => match action {
            NamesAction::Add {
                public_id,
                name,
                by,
                reference,
            } => pipeline::manual_names::add(&public_id, &name, &by, &reference).await,
            NamesAction::Drop { public_id, name } => {
                pipeline::manual_names::drop(&public_id, &name).await
            }
            NamesAction::Repose => pipeline::manual_names::repose().await,
        },
        Command::Credential { action } => match action {
            CredentialAction::Import {
                provider,
                from,
                tenants,
                account,
                url,
                in_flight,
            } => {
                credential::import(
                    &provider,
                    &from,
                    tenants.as_deref(),
                    account.as_deref(),
                    url.as_deref(),
                    in_flight,
                )
                .await
            }
            CredentialAction::Seed => credential::seed().await,
            CredentialAction::List => credential::list().await,
            CredentialAction::Name {
                fingerprint,
                tenant,
                account,
            } => credential::name(&fingerprint, tenant.as_deref(), account.as_deref()).await,
            CredentialAction::Forget { fingerprint } => credential::forget(&fingerprint).await,
            CredentialAction::RenamePool { from, to } => credential::rename_pool(&from, &to).await,
            CredentialAction::Disable {
                fingerprint,
                status,
                until_enabled,
            } => credential::disable(&fingerprint, status, until_enabled).await,
            CredentialAction::Enable { fingerprint } => credential::enable(&fingerprint).await,
            CredentialAction::Probe { provider, tenant } => {
                credential::probe(&provider, &tenant).await
            }
        },
        Command::Renvois => renvois::run().await,
        Command::AliasCandidats { revue } => alias_candidats::run(revue).await,
        Command::UsageTerms {
            chunks,
            min_citations,
            workers,
        } => usage_terms::run(chunks, min_citations, workers).await,
        Command::Ingest { mode } => cmd_ingest(mode).await,
        Command::Refetch { ids } => cmd_refetch(ids).await,
        Command::OpendataByDecision { month, dry_run } => {
            pipeline::opendata_by_decision(&month, dry_run).await
        }
        Command::JudilibreReconcile { apply } => judilibre_reconcile::run(apply).await,
        Command::ReextractFields {
            dry_run,
            full,
            jurisdiction_type,
            jurisdiction_code,
            field,
            citing_ref_uid,
            text_query,
            several_provenances,
            workers,
        } => {
            cmd_reextract_fields(
                dry_run,
                full,
                jurisdiction_type,
                jurisdiction_code,
                field,
                citing_ref_uid,
                text_query,
                several_provenances,
                workers,
            )
            .await
        }
        Command::ResolveSeats { dry_run } => pipeline::resolve_seats(dry_run).await,
        Command::ResolveFormations { dry_run } => pipeline::resolve_formations(dry_run).await,
        Command::EmbedMissing {
            limit,
            stock,
            shard,
            summarised,
            by_jurisdiction,
            multilingual,
            any_generation,
            seat,
            stop_after,
        } => {
            pipeline::embed_missing(
                limit,
                stock,
                shard,
                lj_store::repository::EmbedScope {
                    summarised,
                    by_jurisdiction,
                    multilingual,
                    any_generation,
                },
                seat.as_deref(),
                stop_after.map(std::time::Duration::from_secs),
            )
            .await
        }
        Command::EmbedParliament {
            limit,
            stock,
            stop_after,
        } => {
            pipeline::embed_parliament(limit, stock, stop_after.map(std::time::Duration::from_secs))
                .await
        }
        Command::EmbedNorms {
            limit,
            stock,
            whole,
            questions,
            stop_after,
        } => {
            let vectors = match questions {
                true => lj_store::repository::NormVectors::Questions,
                false => lj_store::repository::NormVectors::Articles,
            };
            pipeline::embed_norms(
                limit,
                stock,
                whole,
                vectors,
                stop_after.map(std::time::Duration::from_secs),
            )
            .await
        }
        Command::EmbedPublications {
            limit,
            stock,
            stop_after,
        } => {
            pipeline::embed_publications(
                limit,
                stock,
                stop_after.map(std::time::Duration::from_secs),
            )
            .await
        }
        Command::PurgeReverses => cmd_purge_reverses().await,
        Command::Withdraw {
            public_id,
            reason,
            lift,
        } => cmd_withdraw(&public_id, reason.as_deref(), lift).await,
        Command::GenerateSummaries {
            limit,
            refresh_stale,
            cited_min,
            by_jurisdiction,
            reverse,
            models,
            accounts,
            jurisdictions,
            named,
            langs,
            reader,
            stop_after,
            max_in_flight,
        } => {
            let order = match (cited_min, by_jurisdiction) {
                (Some(min), _) => summary::Order::Cited {
                    min,
                    only: jurisdictions,
                    named,
                },
                (None, true) => summary::Order::Jurisdiction {
                    reverse,
                    only: jurisdictions,
                    named,
                },
                (None, false) if jurisdictions.is_empty() && !named => summary::Order::Sweep,
                (None, false) => {
                    anyhow::bail!(
                        "--jurisdiction and --named need --cited-min or --by-jurisdiction"
                    )
                }
            };
            summary_pipeline_generate(
                limit,
                refresh_stale,
                order,
                models,
                accounts,
                langs,
                reader,
                stop_after.map(std::time::Duration::from_secs),
                max_in_flight,
            )
            .await
        }
        Command::MoveReaderSummaries { batch } => summary::move_reader_summaries(batch).await,
        Command::UpgradeSummariesCommentaries { limit } => {
            summary::upgrade_summaries_commentaries(500, limit.map(|l| l as i64)).await?;
            pipeline::sync_court_summaries(None, None).await
        }
        Command::RecollageSummaries {
            from_engine,
            jurisdiction,
            limit,
            models,
        } => summary_pipeline_recollage(from_engine, jurisdiction, limit, models).await,
        Command::RecleanSummaries => summary::reclean_summaries().await,
        Command::SummaryInputs { bench, out } => summary::export_inputs(&bench, &out).await,
        Command::SummaryFinish {
            answer,
            inputs,
            answers,
            out,
        } => summary::finish_answers(answer, &inputs, &answers, &out),
        Command::SummaryBatch {
            limit,
            reverse,
            wait,
            jurisdictions,
            skip,
        } => summary_batch::run(limit, reverse, wait, &jurisdictions, skip.as_deref()).await,
        Command::ResyncLegalArrays => citations_maintenance::resync_arrays().await,
        Command::Precompute => pipeline::precompute_all().await,
        Command::ResyncJurisdictionCounts => pipeline::resync_jurisdiction_counts().await,
        Command::ResyncCorpusCounts => pipeline::resync_corpus_counts().await,
        Command::RekeyCnb { apply } => pipeline::rekey_cnb(apply).await,
        Command::CnbHistory { apply } => pipeline::replay_cnb_history(apply).await,
        Command::DeriveAffiliations { apply } => pipeline::derive_affiliations(apply).await,
        Command::DeriveArticleStates {
            jurisdiction,
            apply,
        } => pipeline::derive_article_states(&jurisdiction, apply).await,
        Command::Reconcile => pipeline::reconcile_all().await,
        Command::Sitemap { dry_run } => cmd_sitemap(dry_run).await,
        Command::Indexnow {
            since_hours,
            max_urls,
        } => cmd_indexnow(since_hours, max_urls).await,
        Command::IndexnowFormer { limit, dry_run } => {
            indexnow_former::run(&Settings::from_env()?, limit, dry_run).await
        }
        Command::DisposableDomains => disposable_domains::refresh().await,
        Command::Legi {
            paths,
            textes,
            stock_ancien,
        } => pipeline::ingest_legi(&paths, &textes, stock_ancien).await,
        Command::SyncLegi => pipeline::sync_legi().await,
        Command::AuditLegiVersions { text, paths } => {
            pipeline::audit_legi_versions(&text, &paths).await
        }
        Command::RedateDilaVersions { apply } => pipeline::redate_dila_versions(apply).await,
        Command::LegiDropPlaceholders { apply } => pipeline::drop_legi_placeholders(apply).await,
        Command::BackfillLinks { paths } => pipeline::backfill_links(&paths).await,
        Command::BackfillToc { paths } => pipeline::backfill_toc(&paths).await,
        Command::BackfillTextes { paths } => pipeline::backfill_textes(&paths).await,
        Command::BackfillTextLanguages { apply } => pipeline::backfill_text_languages(apply).await,
        Command::Kali {
            paths,
            textes,
            stock_ancien,
        } => pipeline::ingest_kali(&paths, &textes, stock_ancien).await,
        Command::SyncKali => pipeline::sync_kali().await,
        Command::RequalifierKali { lot } => pipeline::requalifier_kali(lot).await,
        Command::Annonces {
            centrale_jours,
            relancer_muets,
        } => pipeline::annonces(centrale_jours, relancer_muets).await,
        Command::AnnoncesCouverture { limite } => pipeline::annonces_couverture(limite).await,
        Command::AnnoncesBackfill { depuis, jusqu } => {
            let date = |s: &str| {
                s.parse::<jiff::civil::Date>()
                    .map_err(|e| anyhow!("date {s} illisible: {e}"))
            };
            let depuis = depuis.as_deref().map(date).transpose()?;
            pipeline::annonces_backfill(depuis, date(&jusqu)?).await
        }
        Command::AnnoncesContenu { depuis, jusqu } => {
            let date = |s: &str| {
                s.parse::<jiff::civil::Date>()
                    .map_err(|e| anyhow!("date {s} illisible: {e}"))
            };
            let depuis = depuis.as_deref().map(date).transpose()?;
            pipeline::annonces_contenu(depuis, date(&jusqu)?).await
        }
        Command::AnnoncesEnrichir {
            limite,
            budget_min,
            sans_acheteur,
            sans_zone,
            sans_contenu,
        } => {
            use lj_store::repository::FileEnrichissement;
            let file = match (sans_acheteur, sans_zone, sans_contenu) {
                (true, false, false) => FileEnrichissement::SansAcheteur,
                (false, true, false) => FileEnrichissement::SansZone,
                (false, false, true) => FileEnrichissement::SansContenu,
                (false, false, false) => FileEnrichissement::NonVisitees,
                _ => anyhow::bail!("annonces-enrichir : une file à la fois"),
            };
            pipeline::annonces_enrichir(limite, budget_min, file).await
        }
        Command::AnnoncesDecp { depuis, applique } => {
            pipeline::annonces_decp(depuis.as_deref(), applique).await
        }
        Command::AnnoncesDiscover => pipeline::annonces_discover().await,
        Command::AnnoncesSonderLiens { par_moteur } => {
            pipeline::annonces_sonder_liens(par_moteur).await
        }
        Command::AnnoncesRegulariser { formes } => pipeline::annonces_regulariser(formes).await,
        Command::AnnoncesResoudre { applique, limite } => {
            pipeline::annonces_resoudre(limite, applique).await
        }
        Command::AnnoncesJumeler { applique } => pipeline::annonces_jumeler(applique).await,
        Command::Bofip { path } => pipeline::ingest_bofip(&path).await,
        Command::SyncBofip => pipeline::sync_bofip().await,
        Command::SyncBofipRetired { limit } => pipeline::sync_bofip_retired(limit).await,
        Command::SyncBoss { dry_run } => pipeline::sync_boss(dry_run).await,
        Command::SyncCirculaires => pipeline::sync_circulaires().await,
        Command::SyncBoMaActs {
            from,
            to,
            only,
            dry_run,
            report,
        } => {
            pipeline::sync_bo_ma_acts(pipeline::BoActsArgs {
                years: from..=to,
                only,
                dry_run,
                report,
            })
            .await
        }
        Command::SyncJoradp {
            edition,
            from,
            to,
            only,
            pages,
            ocr_tenant,
            dry_run,
            report,
        } => {
            pipeline::sync_joradp(pipeline::JoradpArgs {
                language: if edition == "ar" { "ar" } else { "fr" },
                years: from..=to,
                only,
                pages,
                ocr_tenant: ocr_tenant.unwrap_or_default(),
                dry_run,
                report,
            })
            .await
        }
        Command::SyncJors {
            from,
            to,
            only,
            recut,
            pages,
            per_minute,
            ocr_tenant,
            dry_run,
            report,
        } => {
            pipeline::sync_jors(pipeline::JorsArgs {
                years: from..=to,
                only,
                recut,
                pages,
                per_minute,
                ocr_tenant: ocr_tenant.unwrap_or_default(),
                dry_run,
                report,
            })
            .await
        }
        Command::SyncJoSgg {
            country,
            stock,
            from,
            to,
            only,
            recut,
            limit,
            pages,
            ocr_tenant,
            dry_run,
            report,
        } => {
            pipeline::sync_jo_sgg(pipeline::JoSggArgs {
                site: country.site(),
                every_page: stock,
                years: match (from, to) {
                    (None, None) => None,
                    (from, to) => Some(from.unwrap_or(1960)..=to.unwrap_or(9999)),
                },
                only,
                recut,
                limit,
                pages,
                ocr_tenant,
                dry_run,
                report,
            })
            .await
        }
        Command::SyncJoTg {
            from,
            to,
            only,
            recut,
            pages,
            ocr_tenant,
            dry_run,
            report,
        } => {
            pipeline::sync_jo_tg(pipeline::JoTgArgs {
                years: from..=to,
                only,
                recut,
                pages,
                ocr_tenant,
                dry_run,
                report,
            })
            .await
        }
        Command::SyncJort {
            language,
            from,
            to,
            only,
            minutes,
            dry_run,
            report,
            ocr_tenant,
        } => {
            pipeline::sync_jort(pipeline::JortArgs {
                language,
                years: from..=to,
                only,
                minutes,
                dry_run,
                report,
                ocr_tenant,
            })
            .await
        }
        Command::ProbeCurated => pipeline::probe_curated().await,
        Command::SyncBoMa {
            edition,
            from,
            to,
            pages,
            per_minute,
            ocr_tenant,
        } => {
            pipeline::sync_bo_ma(
                edition,
                from..=to,
                pages,
                per_minute,
                ocr_tenant.as_deref().unwrap_or_default(),
            )
            .await
        }
        Command::SyncCirculairesBodies { ocr_tenant } => {
            pipeline::sync_circulaires_bodies(ocr_tenant.as_deref().unwrap_or_default()).await
        }
        Command::SyncBulletins {
            site,
            full,
            dry_run,
        } => pipeline::sync_bulletins(site, full, dry_run).await,
        Command::BucketCompress { apply } => pipeline::bucket_compress(apply).await,
        Command::OcrPdf {
            key,
            out,
            ocr_tenant,
        } => pipeline::ocr_pdf(&key, &out, &ocr_tenant).await,
        Command::OcrRebuild { fonds } => match fonds {
            OcrFonds::Circulaires => pipeline::rebuild_circulaires_ocr().await,
            OcrFonds::Bulletins => pipeline::rebuild_bulletins_ocr().await,
            OcrFonds::Raa => pipeline::rebuild_raa_ocr().await,
        },
        Command::OcrPages {
            fonds,
            pages,
            model,
            whole,
            dry_run,
        } => match fonds {
            OcrFonds::Circulaires => {
                let list = pages.ok_or_else(|| anyhow!("ocr-pages circulaires takes --pages"))?;
                pipeline::set_circulaires_ocr_pages(&list, model.as_deref(), whole, dry_run).await
            }
            _ if pages.is_some() || model.is_some() || whole => {
                anyhow::bail!("--pages, --model and --whole are the circulaires' alone")
            }
            OcrFonds::Bulletins => pipeline::blank_bulletins_ocr(dry_run).await,
            OcrFonds::Raa => pipeline::blank_raa_ocr(dry_run).await,
        },
        Command::SyncQuestions {
            source,
            full,
            dry_run,
        } => pipeline::sync_questions(source, full, dry_run).await,
        Command::SyncParliament { dry_run } => pipeline::sync_parliament(dry_run).await,
        Command::SyncParliamentAmendments { full, dry_run } => {
            pipeline::sync_parliament_amendments(full, dry_run).await
        }
        Command::SyncParliamentDebates { full, dry_run } => {
            pipeline::sync_parliament_debates(full, dry_run).await
        }
        Command::SyncParliamentTexts {
            kind,
            recut_before,
            limit,
            dry_run,
        } => pipeline::sync_parliament_texts(kind, recut_before, limit, dry_run).await,
        Command::SyncServicePublic => pipeline::sync_service_public().await,
        Command::BackfillTreatyBodies => pipeline::backfill_treaty_bodies().await,
        Command::SyncAriane {
            years,
            census_only,
            limit,
        } => pipeline::sync_ariane(years, census_only, limit).await,
        Command::SyncCeList => pipeline::sync_ce_list().await,
        Command::SyncWikiNames => pipeline::sync_wiki_names().await,
        Command::SyncDoctrineNames {
            scan,
            limit,
            dry_run,
        } => pipeline::sync_doctrine_names(scan, limit, dry_run).await,
        Command::SyncHal { scan } => pipeline::sync_hal(scan).await,
        Command::SyncDoctrineOai { scan, dry_run } => {
            pipeline::sync_doctrine_oai(scan, dry_run).await
        }
        Command::SeedArticleCommentaires => pipeline::seed_article_commentaires().await,
        Command::ExtractTextRefs => pipeline::extract_text_refs().await,
        Command::Jorf { paths } => pipeline::ingest_jorf(&paths).await,
        Command::SyncJorf => pipeline::sync_jorf().await,
        Command::JorfUnnumbered => pipeline::backfill_jorf_pieces().await,
        Command::JorfPublications => pipeline::backfill_jorf_publications().await,
        Command::TreatyArticles { dry_run, held } => pipeline::treaty_articles(dry_run, held).await,
        Command::TreatyParties => pipeline::treaty_parties().await,
        Command::BackfillArticleText { fond, dry_run } => {
            pipeline::backfill_article_text(fond, dry_run).await
        }
        Command::BackfillDecisionText { fond, dry_run } => {
            pipeline::backfill_decision_text(fond, dry_run).await
        }
        Command::RecaseTexts { dry_run } => {
            pipeline::repair_texts(pipeline::TextRepair::Recase, dry_run).await
        }
        Command::RestorePar { dry_run } => {
            pipeline::repair_texts(pipeline::TextRepair::Par, dry_run).await
        }
        Command::AnnexStarts => pipeline::annex_starts().await,
        Command::HeadnoteTags => pipeline::headnote_tags().await,
        Command::AssignSlugs => pipeline::assign_slugs().await,
        Command::DropCountrySuffix => pipeline::drop_country_suffix().await,
        Command::RemintTextSlugs { applique, only } => {
            pipeline::remint_text_slugs(applique, only.as_deref()).await
        }
        Command::AuditTocPaths => pipeline::audit_toc_paths().await,
        Command::RefileUnionTexts => pipeline::refile_union_texts().await,
        Command::BackfillTextRoles => pipeline::backfill_text_roles().await,
        Command::StampTexts => pipeline::stamp_texts().await,
        Command::MoveChronicle { vehicle, exclude } => {
            pipeline::move_chronicle(&vehicle, &exclude).await
        }
        Command::RenameTexts { dataset, dry_run } => {
            pipeline::rename_texts(&dataset, dry_run).await
        }
        Command::RekeyArticleKeys => pipeline::rekey_article_keys().await,
        Command::RekeyIdentityKeys => pipeline::rekey_identity_keys().await,
        Command::DestarArticleKeys { applique } => pipeline::destar_article_keys(applique).await,
        Command::LoadLegalCorpus { only } => pipeline::load_legal_corpus(only.as_deref()).await,
        Command::TextAliases { uids } => pipeline::write_text_aliases(&uids).await,
        Command::IngestEuCatalog { limit } => pipeline::ingest_eu_catalog(limit).await,
        Command::SyncEuCatalog { full, limit } => pipeline::sync_eu_catalog(full, limit).await,
        Command::EuBodies {
            limit,
            refresh,
            dry_run,
        } => pipeline::fill_eu_bodies(limit, refresh, dry_run).await,
        Command::JournalRulings { apply, restore } => {
            pipeline::journal_rulings(apply, restore.as_deref()).await
        }
        Command::MoveToJournal {
            with_body,
            notices,
            codes,
            no_norm,
            texts,
            apply,
        } => {
            let selection = match texts {
                Some(path) => pipeline::MoveSelection::Listed(path),
                None if with_body => pipeline::MoveSelection::Measures,
                None if notices => pipeline::MoveSelection::Notices,
                None if codes => pipeline::MoveSelection::Codes,
                None if no_norm => pipeline::MoveSelection::NoNorm,
                None => pipeline::MoveSelection::Bare,
            };
            pipeline::move_to_journal(selection, apply).await
        }
        Command::SyncEuJorf { limit } => pipeline::sync_eu_jorf(limit).await,
        Command::MergeEuSwappedUids { apply } => pipeline::merge_eu_swapped_uids(apply).await,
        Command::SyncEuLaw {
            limit,
            only,
            force,
            backlog,
            concurrency,
        } => pipeline::sync_eu_law(limit, only.as_deref(), force, backlog, concurrency).await,
        Command::FillEuLawPreambles { limit, only } => {
            pipeline::fill_eu_law_preambles(limit, only.as_deref()).await
        }
        Command::IngestEuRproc { dry_run } => pipeline::ingest_eu_rproc(dry_run).await,
        Command::StampFreshness => pipeline::stamp_freshness().await,
        Command::Invariants => invariants::run().await,
        Command::ReadingRanks => pipeline::reading_ranks().await,
        Command::RelabelSources => pipeline::relabel_sources().await,
        Command::CanonicalizeSourceLabels => pipeline::canonicalize_source_labels().await,
        Command::IngestDila { fond } => pipeline::ingest_dila(fond).await,
        Command::SyncDila { fonds } => {
            for fond in fonds {
                pipeline::sync_dila(fond).await?;
            }
            Ok(())
        }
        Command::BackfillEcli => pipeline::backfill_ecli().await,
        Command::BuildSuggest => pipeline::build_suggest().await,
        Command::BackfillCanonicalRef { force } => pipeline::backfill_canonical_ref(force).await,
        Command::MergeCrossSourceDuplicates => pipeline::merge_cross_source_duplicates().await,
        Command::AbsorbCopies { days } => pipeline::absorb_copies(days).await,
        Command::MergeJuricafTwins { apply } => pipeline::merge_juricaf_twins(apply).await,
        Command::MergeLanguagePairs { pairs, apply } => {
            pipeline::merge_language_pairs(&pairs, apply).await
        }
        Command::AnalyzeFalseMerges => pipeline::analyze_false_merges().await,
        Command::ProbeIdentity {
            days,
            source,
            out,
            apply,
        } => pipeline::probe_identity(days, &source, &out, apply).await,
        Command::SeedJurisdictions => pipeline::seed_jurisdictions().await,
        Command::IngestCedh { from_year } => pipeline::ingest_cedh(from_year).await,
        Command::CacheCedh { from_year } => pipeline::cache_cedh(from_year).await,
        Command::IngestCjue { short } => pipeline::ingest_cjue(short).await,
        Command::SyncCedh { stubs: false } => pipeline::sync_cedh().await,
        Command::SyncCedh { stubs: true } => pipeline::sync_cedh_stubs().await,
        Command::SyncCeds { full } => pipeline::sync_ceds(full).await,
        Command::SyncUndl { full } => pipeline::sync_undl(full).await,
        Command::SyncIcj { full } => pipeline::sync_icj(full).await,
        Command::SyncCjue => pipeline::sync_cjue().await,
        Command::SyncCourtSummaries { from_year, to_year } => {
            pipeline::sync_court_summaries(from_year, to_year).await
        }
        Command::BackfillCjueJoinedCases { dry_run } => {
            pipeline::backfill_cjue_joined_cases(dry_run).await
        }
        Command::BackfillCjueTitles { dry_run } => pipeline::backfill_cjue_titles(dry_run).await,
        Command::SyncCeConclusions { limit } => pipeline::sync_ce_conclusions(limit).await,
        Command::PageCjueConclusions { dry_run } => pipeline::page_cjue_conclusions(dry_run).await,
        Command::ConclusionsAuthors => pipeline::conclusions_authors().await,
        Command::IngestCnda { mode, only } => pipeline::ingest_cnda(mode, only).await,
        Command::SyncCnda => pipeline::sync_cnda().await,
        Command::IngestDdd { mode } => pipeline::ingest_ddd(mode).await,
        Command::InpiDeeds { calls, minutes } => pipeline::inpi_deeds(calls, minutes).await,
        Command::InpiDeedsIndex => pipeline::inpi_deeds_index().await,
        Command::SyncDdd { full } => pipeline::sync_ddd(full).await,
        Command::SyncAdlc { mode } => pipeline::sync_adlc(mode).await,
        Command::SyncCada { full } => pipeline::sync_cada(full).await,
        Command::SyncCcomptes { full } => pipeline::sync_ccomptes(full).await,
        Command::SyncCnilSite { full, dry_run } => pipeline::sync_cnil_site(full, dry_run).await,
        Command::SyncCtn { full } => pipeline::sync_ctn(full).await,
        Command::SyncAcco {
            stock,
            reread,
            dry_run,
        } => pipeline::sync_acco(stock, reread, dry_run).await,
        Command::OcrAcco {
            count,
            limit,
            fonts,
            dry_run,
        } => pipeline::ocr_acco(count, limit, fonts, dry_run).await,
        Command::SyncComeu { full } => pipeline::sync_comeu(full).await,
        Command::SyncAmf { full } => pipeline::sync_amf(full).await,
        Command::SyncJuradmSite {
            full,
            courts,
            minutes,
        } => pipeline::sync_juradm_site(full, &courts, minutes).await,
        Command::LoadRgd { dir, dry_run } => pipeline::load_rgd(&dir, dry_run).await,
        Command::MergeRgdTwins { pairs, apply } => pipeline::merge_rgd_twins(&pairs, apply).await,
        Command::LoadLebon {
            dir,
            arks,
            restore,
            dry_run,
        } => pipeline::load_lebon(&dir, &arks, restore, dry_run).await,
        Command::SyncCcSite => pipeline::sync_cc_site().await,
        Command::SyncCcCommentaries { limit } => pipeline::sync_cc_commentaries(limit).await,
        Command::SyncConsiliaweb {
            from_base: true, ..
        } => pipeline::rewrite_consiliaweb().await,
        Command::SyncConsiliaweb { full, .. } => pipeline::sync_consiliaweb(full).await,
        Command::ExpireNamed => pipeline::expire_named().await,
        Command::Raa {
            since,
            pace,
            minutes,
            list_only,
            backlog,
            ocr_only,
        } => {
            pipeline::sync_raa(
                since,
                std::time::Duration::from_secs(pace),
                minutes,
                list_only,
                backlog,
                ocr_only,
            )
            .await
        }
        Command::RaaResplit {
            after,
            minutes,
            dry_run,
        } => pipeline::resplit_raa(after, minutes, dry_run).await,
        Command::Actes { action } => match action {
            ActesAction::Discover { dry_run } => pipeline::discover_actes(dry_run).await,
            ActesAction::List {
                feed,
                dry_run,
                full,
            } => pipeline::list_actes(feed, dry_run, full).await,
            ActesAction::Fetch {
                minutes,
                feed,
                host,
            } => pipeline::fetch_actes(minutes, feed, host).await,
            ActesAction::Requeue { host, state } => {
                pipeline::requeue_actes(&host, state.column()).await
            }
            ActesAction::Place => pipeline::place_actes().await,
            ActesAction::Ocr {
                ids,
                pages,
                minutes,
            } => pipeline::ocr_actes(ids.as_deref(), pages, minutes).await,
        },
        Command::Gazette {
            source,
            stock,
            offline,
            dry_run,
            verify,
            reclass,
            recount,
        } => {
            let mode = match (dry_run, verify, reclass, recount) {
                (true, ..) => pipeline::GazetteMode::DryRun,
                (_, true, ..) => pipeline::GazetteMode::Verify,
                (_, _, true, _) => pipeline::GazetteMode::Reclass,
                (.., true) => pipeline::GazetteMode::Recount,
                _ => pipeline::GazetteMode::Import,
            };
            pipeline::gazette(source, stock, offline, mode).await
        }
        Command::SyncJuricaf {
            countries,
            full,
            list,
        } => pipeline::sync_juricaf(&countries, full, list).await,
        Command::JuricafProbe {
            dir,
            mode,
            dry_run,
            creates,
            attaches,
        } => pipeline::juricaf_probe(dir, mode, dry_run, creates, attaches).await,
        Command::SyncEntscheidsuche {
            full,
            limit,
            courts,
            missing,
            rewrite,
            pace,
            publications,
            ocr_printed,
            ids,
        } => {
            pipeline::sync_entscheidsuche(
                full,
                limit,
                &courts,
                missing,
                rewrite,
                pace.map(std::time::Duration::from_secs),
                publications,
                ocr_printed.then_some(ids.as_slice()),
            )
            .await
        }
        Command::EntscheidsucheRekey {
            spider,
            before,
            after,
            shifted,
            twins,
            apply,
        } => {
            let pairing = match (spider, before, after, shifted, twins) {
                (Some(spider), Some(before), Some(after), None, false) => {
                    pipeline::RekeyPairing::Jobs {
                        spider,
                        before,
                        after,
                    }
                }
                (None, None, None, Some(court), false) => pipeline::RekeyPairing::Shifted { court },
                (None, None, None, None, true) => pipeline::RekeyPairing::Twins,
                _ => anyhow::bail!(
                    "entscheidsuche-rekey: --spider with --before and --after, --shifted, or --twins"
                ),
            };
            pipeline::entscheidsuche_rekey(pairing, apply).await
        }
        Command::SyncLegimonaco {
            full,
            limit,
            dry_run,
        } => pipeline::sync_legimonaco(full, limit, dry_run).await,
        Command::SyncNorms {
            country,
            scan,
            only,
            limit,
            fresh,
            minutes,
            dry_run,
            ocr_tenant,
            pace,
        } => {
            pipeline::sync_norms(
                country, scan, only, limit, fresh, minutes, dry_run, ocr_tenant, pace,
            )
            .await
        }
        Command::SyncJuportal {
            full,
            shard,
            pace,
            limit,
            dry_run,
        } => pipeline::sync_juportal(full, shard, pace, limit, dry_run).await,
        Command::SyncRechtspraak {
            full,
            month,
            minutes,
            limit,
            dry_run,
        } => pipeline::sync_rechtspraak(full, month, minutes, limit, dry_run).await,
        Command::SyncJusticeLu {
            full,
            datasets,
            list,
        } => pipeline::sync_justice_lu(full, &datasets, list).await,
        Command::SyncLegiluxRulings { full } => pipeline::sync_legilux_rulings(full).await,
        Command::SyncCce {
            full,
            shard,
            pace,
            limit,
            dry_run,
            only,
        } => pipeline::sync_cce(full, shard, pace, limit, dry_run, &only).await,
        Command::SyncRaadvst {
            fetch,
            limit,
            dry_run,
            again,
            only,
            relabel,
        } => pipeline::sync_raadvst(fetch, limit, dry_run, again, &only, relabel).await,
        Command::StageCourtlistener {
            snapshot,
            phase,
            limit,
        } => pipeline::stage_courtlistener(snapshot, phase, limit).await,
        Command::SyncOpencaselaw { dry_run } => pipeline::sync_opencaselaw(dry_run).await,
        Command::SyncA2aj {
            court,
            followed,
            dry_run,
        } => pipeline::sync_a2aj(court, followed, dry_run).await,
        Command::SyncCourtSites {
            sites,
            full,
            limit,
            minutes,
            dry_run,
            ocr_tenant,
        } => {
            pipeline::sync_court_sites(
                &sites,
                full,
                limit,
                minutes,
                dry_run,
                ocr_tenant.as_deref().unwrap_or_default(),
            )
            .await
        }
        Command::CourtSitePdfs { sites } => pipeline::keep_court_site_pdfs(&sites).await,
        Command::LoadStj { file, dry_run } => pipeline::load_stj(&file, dry_run).await,
        Command::SyncDecisia {
            court,
            limit,
            dry_run,
        } => pipeline::sync_decisia(court, limit, dry_run).await,
        Command::SyncLegalis {
            full,
            limit,
            dry_run,
        } => pipeline::sync_legalis(full, limit, dry_run).await,
        Command::ScopeBackfillCompteurs {
            collectivite,
            text_uid,
            apply,
        } => pipeline::scope_backfill_compteurs(collectivite, text_uid, apply).await,
        Command::ScopeBackfillAlsace { apply } => pipeline::scope_backfill_alsace(apply).await,
        Command::BackfillCndaSolution { apply } => pipeline::backfill_cnda_solution(apply).await,
        Command::Registries {
            source,
            with_history,
            chunk,
            minutes,
        } => pipeline::load_registries(source, with_history, chunk, minutes).await,
        Command::PartiesRelink { full } => pipeline::relink_parties(full).await,
        Command::PartiesRejudge {
            from,
            chunk,
            minutes,
        } => pipeline::rejudge_parties(from, chunk, minutes).await,
        Command::LoadQuantumGold { dir } => pipeline::load_quantum_gold(&dir).await,
        Command::LoadQuantumReadings { lectures } => {
            pipeline::load_quantum_readings(&lectures[0], &lectures[1]).await
        }
        Command::QuantumExtract { limit, decisions } => {
            pipeline::extract_quantum(limit, &decisions).await
        }
        Command::Assertions(AssertionsCommand::Compile {
            full,
            days,
            text_uid,
            dry_run,
            stop_after,
        }) => {
            pipeline::assertions_compile(pipeline::CompileOptions {
                full,
                days,
                text_uid,
                dry_run,
                stop_after: stop_after.map(std::time::Duration::from_secs),
            })
            .await
        }
        Command::Assertions(AssertionsCommand::Control) => pipeline::assertions_control().await,
        Command::Assertions(AssertionsCommand::Coverage) => pipeline::assertions_coverage().await,
        Command::Db(db_command) => cmd_db(db_command).await,
    }
}

async fn pool_with_migrations(settings: &Settings) -> Result<deadpool_postgres::Pool> {
    let pool =
        lj_pg::db::build_pool(&settings.db_url, 4).map_err(|e| anyhow!("build_pool: {e}"))?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Verify)
        .await
        .map_err(|e| anyhow!("migrations: {e}"))?;
    Ok(pool)
}

/// Pool deadpool sans migrations (pour les commandes de maintenance DB qui ne
/// veulent pas toucher au schéma). `pool_max` : 4 suffit partout sauf
/// `db vacuum-full` (une connexion par table en parallèle + la connexion
/// partagée de `cmd_db`).
async fn pool_only(settings: &Settings, pool_max: usize) -> Result<deadpool_postgres::Pool> {
    lj_pg::db::build_pool(&settings.db_url, pool_max).map_err(|e| anyhow!("build_pool: {e}"))
}

// ─────────────────────────────────────────────────────────────────────────────
// sync
// ─────────────────────────────────────────────────────────────────────────────

async fn cmd_sync() -> Result<()> {
    let settings = Settings::from_env()?;
    let cache_dir = settings.cache_dir();
    let client = judilibre_client(&settings)?;

    // Called from the async task, reqwest's blocking client spends the task's tokio budget of 128
    // and its 128th request never returns; off it, the watchdog keeps its timer, Judilibre its turn.
    let give_up_by = lj_sources::publisher::GIVE_UP_BY.try_with(|by| *by).ok();
    let span = tracing::Span::current();
    let (opendata_dir, proxy) = (cache_dir.clone(), settings.egress_proxy.clone());
    let opendata = tokio::task::spawn_blocking(move || {
        let _span = span.enter();
        tracing::info!("=== sync opendata_conseil_etat ===");
        lj_sources::downloader::sync_opendata(&opendata_dir, &proxy, false, give_up_by)
    });

    tracing::info!("=== sync judilibre ===");
    // No `--from`: each jurisdiction starts at its MONTHLY_START.
    let judilibre = lj_sources::downloader::sync_judilibre(&client, &cache_dir, "").await;

    // An opendata failure leaves the rest of the night's chain going.
    match opendata.await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::error!(error = %e, "opendata sync failed"),
        Err(e) => tracing::error!(error = %e, "opendata sync thread failed"),
    }
    judilibre.map_err(|e| anyhow!("sync judilibre: {e}"))?;
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// judilibre-ranges
// ─────────────────────────────────────────────────────────────────────────────

/// Une plage bornée par bisection : `(date_start, date_end, total)`.
type JudilibreRange = (String, String, i64);

/// Bisection one-shot des plages de bootstrap Judilibre (toutes les
/// juridictions, `max_chunk=50_000`, `date_from="1900-01-01"`).
async fn cmd_judilibre_ranges() -> Result<()> {
    use chrono::{Duration, NaiveDate, Utc};

    let settings = Settings::from_env()?;

    let max_chunk: i64 = 50_000;
    let date_from = "1900-01-01";
    let today = Utc::now().date_naive().format("%Y-%m-%d").to_string();

    let client = judilibre_client(&settings)?;
    let jurs = client
        .jurisdictions()
        .await
        .map_err(|e| anyhow!("taxonomy: {e}"))?;

    async fn scan_total(
        client: &lj_sources::judilibre::JudilibreClient,
        jur: &str,
        d_start: &str,
        d_end: &str,
    ) -> Result<i64> {
        let params: &[(&str, String)] = &[
            ("jurisdiction", jur.to_string()),
            ("date_type", "creation".to_string()),
            ("date_start", d_start.to_string()),
            ("date_end", d_end.to_string()),
            ("batch_size", "1".to_string()),
        ];
        let page = client
            .scan(params)
            .await
            .map_err(|e| anyhow!("scan: {e}"))?;
        Ok(page.get("total").and_then(|v| v.as_i64()).unwrap_or(0))
    }

    fn mid_date(d_start: &str, d_end: &str) -> Result<String> {
        let a = NaiveDate::parse_from_str(d_start, "%Y-%m-%d")?;
        let b = NaiveDate::parse_from_str(d_end, "%Y-%m-%d")?;
        let days = (b - a).num_days() / 2;
        Ok((a + Duration::days(days)).format("%Y-%m-%d").to_string())
    }

    // Bisection dichotomique itérative (pile explicite). Ordre de sortie
    // gauche-d'abord.
    async fn bisect(
        client: &lj_sources::judilibre::JudilibreClient,
        jur: &str,
        start: &str,
        end: &str,
        max_chunk: i64,
    ) -> Result<Vec<JudilibreRange>> {
        use chrono::Duration;
        let mut ranges: Vec<JudilibreRange> = Vec::new();
        let mut stack: Vec<(String, String)> = vec![(start.to_string(), end.to_string())];
        while let Some((d_start, d_end)) = stack.pop() {
            let total = scan_total(client, jur, &d_start, &d_end).await?;
            tracing::info!(%jur, %d_start, %d_end, total, "judilibre_range_scan");
            if total == 0 {
                continue;
            }
            if total <= max_chunk || d_start == d_end {
                ranges.push((d_start, d_end, total));
                continue;
            }
            let mid = mid_date(&d_start, &d_end)?;
            let next_day = (NaiveDate::parse_from_str(&mid, "%Y-%m-%d")? + Duration::days(1))
                .format("%Y-%m-%d")
                .to_string();
            // Empile la moitié droite d'abord pour traiter la gauche en premier.
            stack.push((next_day, d_end));
            stack.push((d_start, mid));
        }
        Ok(ranges)
    }

    let mut all_ranges: Vec<(String, Vec<JudilibreRange>)> = Vec::new();
    for jur in &jurs {
        tracing::info!(%jur, "--- bisect ---");
        let ranges = bisect(&client, jur, date_from, &today, max_chunk).await?;
        all_ranges.push((jur.to_string(), ranges));
    }

    println!("\n# BOOTSTRAP_RANGES");
    println!("BOOTSTRAP_RANGES: dict[str, list[tuple[str, str]]] = {{");
    for (jur, ranges) in &all_ranges {
        println!("    \"{jur}\": [");
        for (d_start, d_end, total) in ranges {
            println!("        (\"{d_start}\", \"{d_end}\"),  # {total}");
        }
        println!("    ],");
    }
    println!("}}");
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// analyze
// ─────────────────────────────────────────────────────────────────────────────

/// Passe d'analyse du corpus local (défauts : `extra_dir=[]`, `sample=20`,
/// `seed=0`, sortie stdout).
fn cmd_analyze() -> Result<()> {
    let settings = Settings::from_env()?;
    let report = analyze::run(&settings.paths().opendata(), &[], 20, 0)?;
    let payload = serde_json::to_string_pretty(&report)?;
    println!("{payload}");
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// migrate
// ─────────────────────────────────────────────────────────────────────────────

async fn cmd_migrate() -> Result<()> {
    let settings = Settings::from_env()?;
    let pool = pool_only(&settings, 4).await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let applied =
        lj_store::migrator::apply_migrations(&conn, lj_store::migrator::MigrationIntent::Apply)
            .await
            .map_err(|e| anyhow!("migrations: {e}"))?;
    if applied.is_empty() {
        println!("Database already up to date.");
    } else {
        println!("Migrations applied: {applied:?}");
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// ingest
// ─────────────────────────────────────────────────────────────────────────────

/// Ingests `opendata_conseil_etat`, then `judilibre`, each from its cache folder.
async fn cmd_ingest(mode: pipeline::IngestMode) -> Result<()> {
    let settings = Settings::from_env()?;
    pipeline::ingest_opendata(&settings.paths().opendata(), mode).await?;
    let judilibre = pipeline::ingest_judilibre(&settings.paths().judilibre(), mode).await;
    pipeline::resolve_pending_citations().await?;
    judilibre
}

// ─────────────────────────────────────────────────────────────────────────────
// reextract-fields
// ─────────────────────────────────────────────────────────────────────────────

/// Ré-extrait les champs structurés depuis les payloads stockés.
/// `--field` (vide → tous les champs ré-extractibles) ; `--juridiction-type`
/// (vide → keyset par version) cible un sous-ensemble quelle que soit la
/// version ; `--citing-ref-uid` cible les décisions citant un texte donné ;
/// `--full` = passe intégrale/relink hebdo (tout le fonds < 1000).
#[allow(clippy::too_many_arguments)]
async fn cmd_reextract_fields(
    dry_run: bool,
    full: bool,
    jurisdiction_type: Vec<String>,
    jurisdiction_code: Vec<String>,
    field: Vec<String>,
    citing_ref_uid: Option<String>,
    text_query: Option<String>,
    several_provenances: bool,
    workers: Option<usize>,
) -> Result<()> {
    let courts = if !jurisdiction_code.is_empty() {
        Some(Courts::Codes(jurisdiction_code))
    } else if !jurisdiction_type.is_empty() {
        Some(Courts::Types(jurisdiction_type))
    } else {
        None
    };
    let worklist = match (&citing_ref_uid, &courts) {
        _ if full => Worklist::Full,
        _ if several_provenances => Worklist::SeveralProvenances,
        (Some(uid), _) => Worklist::CitingRefUid(uid),
        (None, Some(courts)) => Worklist::Courts {
            courts,
            text_query: text_query.as_deref(),
        },
        (None, None) => Worklist::Stale,
    };
    let fields = (!field.is_empty()).then_some(field);
    pipeline::reextract_fields(fields.as_deref(), dry_run, worklist, workers).await
}

async fn cmd_refetch(ids: Vec<String>) -> Result<()> {
    let settings = Settings::from_env()?;
    let client = judilibre_client(&settings)?;
    pipeline::refetch_judilibre(&client, &ids).await
}

// ─────────────────────────────────────────────────────────────────────────────
// purge-reverses
// ─────────────────────────────────────────────────────────────────────────────

/// Hard-delete des décisions retirées (CSV `documents_reverses`).
async fn cmd_purge_reverses() -> Result<()> {
    let settings = Settings::from_env()?;
    let csv_dir = settings.paths().opendata().join("documents_reverses");
    if !csv_dir.exists() {
        return Err(anyhow!("Dossier introuvable : {}", csv_dir.display()));
    }
    let pool = pool_with_migrations(&settings).await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = lj_store::repository::DecisionRepository::new(&conn);
    let summaries = reverses::purge_all(&csv_dir, &repo).await?;
    for s in &summaries {
        println!(
            "{}: {} rows, {} decisions marked deleted, {} missing or already purged.",
            s.file, s.processed, s.newly_deleted, s.already_deleted_or_missing
        );
    }
    Ok(())
}

async fn cmd_withdraw(public_id: &str, reason: Option<&str>, lift: bool) -> Result<()> {
    let settings = Settings::from_env()?;
    let pool = pool_with_migrations(&settings).await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = lj_store::repository::DecisionRepository::new(&conn);
    if lift {
        if !repo.lift_withdrawal(public_id).await? {
            anyhow::bail!("{public_id}: not withdrawn");
        }
        println!("{public_id}: lifted, back at the next read of its source");
        return Ok(());
    }
    let reason = reason.expect("clap requires --reason without --lift");
    for uid in repo.withdraw(public_id, reason).await? {
        println!("{public_id}: {uid} tombstoned");
    }
    println!("{public_id}: withdrawn");
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// generate-summaries
// ─────────────────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
async fn summary_pipeline_generate(
    limit: Option<usize>,
    refresh_stale: bool,
    order: summary::Order,
    models: Vec<summary::Model>,
    accounts: Vec<String>,
    langs: Vec<String>,
    reader: Option<String>,
    stop_after: Option<std::time::Duration>,
    max_in_flight: Option<u16>,
) -> Result<()> {
    summary::backfill_summaries(
        lj_summary::SUMMARY_PROMPT_VERSION,
        1000,
        limit.map(|l| l as i64),
        false,
        refresh_stale,
        order,
        if refresh_stale {
            summary::Doors::All
        } else {
            summary::Doors::ByRank
        },
        if models.is_empty() {
            summary::CHAIN_MODELS
        } else {
            &models
        },
        &accounts,
        &langs,
        reader.as_deref(),
        stop_after,
        max_in_flight,
    )
    .await
}

fn parse_summary_lang(raw: &str) -> Result<String, String> {
    lj_summary::SUMMARY_LANGUAGES
        .iter()
        .any(|(code, _)| *code == raw)
        .then(|| raw.to_owned())
        .ok_or_else(|| format!("no summary is written in `{raw}`"))
}

fn parse_attach(raw: &str) -> Result<(String, String), String> {
    raw.split_once('=')
        .map(|(slug, public_id)| (slug.to_owned(), public_id.to_owned()))
        .ok_or_else(|| format!("`{raw}`: SLUG=PUBLIC_ID expected"))
}

async fn summary_pipeline_recollage(
    from_engine: i16,
    jurisdiction: Option<String>,
    limit: Option<usize>,
    models: Vec<summary::Model>,
) -> Result<()> {
    if from_engine != lj_summary::COURT_SUMMARY_ENGINE {
        lj_summary::SummaryEngine::from_code(from_engine)
            .ok_or_else(|| anyhow!("moteur de résumé inconnu : {from_engine}"))?;
    }
    summary::backfill_summaries(
        lj_summary::SUMMARY_PROMPT_VERSION,
        1000,
        limit.map(|l| l as i64),
        false,
        false,
        summary::Order::Engine {
            code: from_engine,
            jurisdiction,
        },
        summary::Doors::ByRank,
        if models.is_empty() {
            summary::CHAIN_MODELS
        } else {
            &models
        },
        &[],
        &[],
        None,
        None,
        None,
    )
    .await
}

// ─────────────────────────────────────────────────────────────────────────────
// sitemap
// ─────────────────────────────────────────────────────────────────────────────

/// Fenêtre d'archive des fiches de consultation publiées au sitemap.
const ANNONCES_SITEMAP_ARCHIVE_JOURS: i32 = 180;

/// Source sitemap matérialisée : décisions `(public_id, lastmod)` et articles de
/// référentiel `(slug, num, lastmod)` pré-chargés depuis le repo (les méthodes
/// repo sont async, le trait `SitemapSource` est sync).
struct LoadedSitemapSource {
    decisions: Vec<(String, sitemap::SourceLastmod)>,
    referential: Vec<(String, String, String, sitemap::SourceLastmod)>,
    entities: Vec<(String, String, sitemap::SourceLastmod)>,
    texts: Vec<(String, String, sitemap::SourceLastmod)>,
    jurisdiction_hubs: sitemap::JurisdictionHubPages,
    norm_hubs: sitemap::NormHubPages,
    annonces: (Vec<(String, sitemap::SourceLastmod)>, Vec<String>),
    actes: Vec<(String, sitemap::SourceLastmod)>,
}

impl sitemap::SitemapSource for LoadedSitemapSource {
    fn iter_decisions_for_sitemap(&self) -> Result<Vec<(String, sitemap::SourceLastmod)>> {
        Ok(self.decisions.clone())
    }
    fn iter_referential_for_sitemap(
        &self,
    ) -> Result<Vec<(String, String, String, sitemap::SourceLastmod)>> {
        Ok(self.referential.clone())
    }
    fn iter_entities_for_sitemap(&self) -> Result<Vec<(String, String, sitemap::SourceLastmod)>> {
        Ok(self.entities.clone())
    }
    fn iter_texts_for_sitemap(&self) -> Result<Vec<(String, String, sitemap::SourceLastmod)>> {
        Ok(self.texts.clone())
    }
    fn iter_jurisdiction_hubs_for_sitemap(&self) -> Result<sitemap::JurisdictionHubPages> {
        Ok(self.jurisdiction_hubs.clone())
    }
    fn iter_norm_hubs_for_sitemap(&self) -> Result<sitemap::NormHubPages> {
        Ok(self.norm_hubs.clone())
    }
    fn iter_annonces_for_sitemap(&self) -> Result<sitemap::AnnoncesSitemap> {
        Ok(self.annonces.clone())
    }
    fn iter_actes_for_sitemap(&self) -> Result<Vec<(String, sitemap::SourceLastmod)>> {
        Ok(self.actes.clone())
    }
}

fn jurisdiction_type(code: &str) -> Result<lj_dtos::JurisdictionType> {
    lj_dtos::JurisdictionType::from_code(code)
        .ok_or_else(|| anyhow!("unknown jurisdiction_type {code}"))
}

/// Génère les sitemaps et les publie en base.
///
/// Charge les décisions via le repo, construit l'ensemble en mémoire, puis
/// (sauf `--dry-run`) remplace la table `sitemaps` dans une transaction
/// unique — `lj-server` sert ces lignes sous `/sitemap.xml` +
/// `/sitemap-{n}.xml.gz`.
async fn cmd_sitemap(dry_run: bool) -> Result<()> {
    let settings = Settings::from_env()?;

    tracing::info!("=== build sitemaps ===");
    let hub_page_size = i64::from(lj_vocab::HUB_PAGE_SIZE);
    let pool = pool_with_migrations(&settings).await?;
    let (decisions, referential, entities, texts, jurisdiction_hubs, norm_hubs, annonces, actes) = {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        conn.batch_execute("SET statement_timeout = 0")
            .await
            .map_err(|e| anyhow!("set statement_timeout: {e}"))?;
        let repo = lj_store::repository::DecisionRepository::new(&conn);
        let decisions = repo
            .iter_decisions_for_sitemap(sitemap::MAX_URLS_PER_SITEMAP as i64)
            .await
            .map_err(|e| anyhow!("iter_decisions_for_sitemap: {e}"))?
            .into_iter()
            .map(|(id, jt, code, lastmod)| {
                Ok((
                    lj_dtos::decision_path(jurisdiction_type(&jt)?, code.as_deref(), &id),
                    lastmod,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let referential = repo
            .iter_referential_for_sitemap()
            .await
            .map_err(|e| anyhow!("iter_referential_for_sitemap: {e}"))?;
        let entities = repo
            .iter_entities_for_sitemap()
            .await
            .map_err(|e| anyhow!("iter_entities_for_sitemap: {e}"))?;
        let texts = repo
            .iter_texts_for_sitemap()
            .await
            .map_err(|e| anyhow!("iter_texts_for_sitemap: {e}"))?;
        let jurisdiction_hubs = repo
            .iter_jurisdiction_hubs_for_sitemap(hub_page_size)
            .await
            .map_err(|e| anyhow!("iter_jurisdiction_hubs_for_sitemap: {e}"))?
            .into_iter()
            .map(|(jt, code, years)| {
                Ok((
                    jurisdiction_type(&jt)?.url_segment(Some(code.as_str())),
                    code,
                    years,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let norm_hubs = repo
            .iter_norm_hubs_for_sitemap(hub_page_size)
            .await
            .map_err(|e| anyhow!("iter_norm_hubs_for_sitemap: {e}"))?
            .into_iter()
            .map(|(juris, fond, tokens)| (lj_vocab::url_segment(&juris), fond, tokens))
            .collect();
        // Annonces : la fenêtre ouverte + l'archive récente pour les fiches, et
        // les départements qui ont au moins une consultation ouverte pour les
        // hubs — au-delà, la page répond 404.
        let fond = lj_vocab::JOURNAL_FOND_MARCHE;
        let fiches = repo
            .annonces_sitemap(fond, ANNONCES_SITEMAP_ARCHIVE_JOURS)
            .await
            .map_err(|e| anyhow!("annonces_sitemap: {e}"))?
            .into_iter()
            .map(|(uid, date)| (uid, Some(date)))
            .collect();
        let departements = repo
            .annonces_facette(
                &lj_store::repository::AnnonceFiltre::nouveau(fond),
                lj_store::repository::AnnonceAxe::Zone,
            )
            .await
            .map_err(|e| anyhow!("annonces_facette(departement): {e}"))?
            .into_iter()
            .map(|(code, _, _)| code)
            .collect();
        let actes = repo
            .local_act_sitemap()
            .await
            .map_err(|e| anyhow!("local_act_sitemap: {e}"))?
            .into_iter()
            .map(|(id, date)| (format!("{}:{id}", lj_vocab::JOURNAL_FOND_ACTES), date))
            .collect();
        (
            decisions,
            referential,
            entities,
            texts,
            jurisdiction_hubs,
            norm_hubs,
            (fiches, departements),
            actes,
        )
    };
    let source = LoadedSitemapSource {
        decisions,
        referential,
        entities,
        texts,
        jurisdiction_hubs,
        norm_hubs,
        annonces,
        actes,
    };
    let files = sitemap::build_sitemaps(
        &source,
        chrono::Utc::now().date_naive(),
        &settings.web_base_url,
    )?;

    let sub_count = files.len() - 1; // index exclu
    tracing::info!(
        sub_count,
        index = sitemap::SITEMAP_INDEX_NAME,
        "sitemaps generated"
    );

    if dry_run {
        tracing::info!("--dry-run: nothing written to the database.");
        return Ok(());
    }

    // Régénération complète atomique : DELETE + INSERT en une transaction.
    let rows: Vec<lj_store::repository::SitemapRow> = files
        .into_iter()
        .map(|f| lj_store::repository::SitemapRow {
            filename: f.filename,
            content_type: f.content_type.to_string(),
            body: f.body,
            lastmod: f.lastmod,
        })
        .collect();
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let repo = lj_store::repository::DecisionRepository::new(&conn);
    conn.batch_execute("BEGIN").await?;
    match repo.replace_sitemaps(&rows).await {
        Ok(()) => conn.batch_execute("COMMIT").await?,
        Err(e) => {
            let _ = conn.batch_execute("ROLLBACK").await;
            return Err(anyhow!("replace_sitemaps: {e}"));
        }
    }
    tracing::info!(count = rows.len(), "sitemaps published to the database");
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// indexnow
// ─────────────────────────────────────────────────────────────────────────────

/// Pushes to IndexNow what changed at the source within the window: decisions whose
/// provenance was (re)ingested, and consultations published, under the `max_urls` cap.
async fn cmd_indexnow(since_hours: f64, max_urls: usize) -> Result<()> {
    use chrono::{Duration, Utc};

    let settings = Settings::from_env()?;
    let Some(key) = settings.indexnow_key.as_deref() else {
        return Err(anyhow!(
            "LIBREJUSTICE_INDEXNOW_KEY non posé — clé IndexNow requise."
        ));
    };
    let since = Utc::now() - Duration::milliseconds((since_hours * 3_600_000.0) as i64);

    let pool = pool_with_migrations(&settings).await?;
    let (urls, truncated) = {
        let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
        // `ingested_at` carries no index, so the selection is a full seq scan that
        // can outlive the default 30 s `statement_timeout`. Lifted on THIS connection
        // only: `indexnow` is a one-shot CLI process.
        conn.batch_execute("SET statement_timeout = 0").await?;
        let repo = lj_store::repository::DecisionRepository::new(&conn);
        let decisions = repo
            .iter_public_ids_ingested_since(since, max_urls as i64)
            .await
            .map_err(|e| anyhow!("iter_public_ids_ingested_since: {e}"))?;
        let annonces = repo
            .annonces_vues_depuis(lj_vocab::JOURNAL_FOND_MARCHE, since, max_urls as i64)
            .await
            .map_err(|e| anyhow!("annonces_vues_depuis: {e}"))?;
        // Les consultations passent devant : leur fenêtre utile est l'échéance, à
        // trois ou quatre semaines, alors qu'une décision reste indexable des
        // années. Sous le cap, c'est donc la queue des décisions qui cède.
        let web = settings.web_base_url.as_str();
        let mut all: Vec<String> = annonces
            .iter()
            .map(|u| indexnow::notice_url(web, u))
            .collect();
        for (id, jt, code) in &decisions {
            let path = lj_dtos::decision_path(jurisdiction_type(jt)?, code.as_deref(), id);
            all.push(indexnow::decision_url(web, &path));
        }
        let truncated = all.len() > max_urls;
        all.truncate(max_urls);
        (all, truncated)
    };

    if truncated {
        tracing::warn!(
            max_urls,
            since_hours,
            "plus d'URLs (re)publiées que la borne — soumission tronquée. \
             Relancer avec --max-urls plus haut, ou par fenêtres --since-hours plus courtes."
        );
    }
    let submitted = indexnow::submit(&settings.web_base_url, &urls, key).await?;
    tracing::info!(submitted, "IndexNow: URL(s) submitted.");
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// db
// ─────────────────────────────────────────────────────────────────────────────

/// `statement_timeout` of heavy maintenance (ANALYZE, VACUUM FULL, REINDEX, prewarm), above the
/// pool's: a session `SET` overrides the startup `options`, finite so a runaway op is killed.
const MAINTENANCE_STATEMENT_TIMEOUT: &str = "2h";

/// `statement_timeout` of each `REINDEX CONCURRENTLY` of `db reindex-search`. The seven tables'
/// rebuilds wait on each other's snapshots and end together, at the pace of the largest.
const REINDEX_STATEMENT_TIMEOUT: &str = "4h";

/// Maintenance DB. Toutes ouvrent une connexion en `autocommit` et
/// exécutent du SQL de maintenance — pas de migrations.
async fn cmd_db(command: DbCommand) -> Result<()> {
    let settings = Settings::from_env()?;
    // The shared connection below, one per parallel table of `db vacuum-full`
    // and `db reindex-search`, and the blocker sweep and the vacuum of
    // `VACUUM_TABLES` the latter holds throughout.
    let pool = pool_only(&settings, SEARCH_TABLES.len() + 3).await?;
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    // Relève le statement_timeout pour les ops lourdes. `gc-mcp` (DELETE borné)
    // garde le garde-fou 30 s.
    if !matches!(command, DbCommand::GcMcp) {
        conn.batch_execute(&format!(
            "SET statement_timeout = '{MAINTENANCE_STATEMENT_TIMEOUT}'"
        ))
        .await?;
    }
    match command {
        DbCommand::Analyze => db_analyze(&conn).await,
        DbCommand::ReindexSearch => db_reindex_search(&pool).await,
        DbCommand::VacuumFull => db_vacuum_full(&pool).await,
        DbCommand::GcMcp => db_gc_mcp(&conn).await,
        DbCommand::Prewarm => db_prewarm(&conn).await,
        DbCommand::FillChunkSeats {
            from_id,
            batch,
            vacuum_every,
            max_secs,
        } => db_fill_chunk_seats(&conn, from_id, batch, vacuum_every, max_secs).await,
        DbCommand::PurgeOrphanTombstones { apply } => {
            db_purge_orphan_tombstones(&conn, apply).await
        }
    }
}

/// Purge les tombstones orphelins (retraits totaux vidés sans provenance active,
/// cf. `DecisionRepository::purge_orphan_tombstones`). Ceinture-bretelle :
/// dry-run par défaut (compte + échantillon, aucune suppression) ; `--apply`
/// requis pour supprimer ; re-vérifie l'absence d'orphelin résiduel après coup.
async fn db_purge_orphan_tombstones(conn: &lj_pg::db::Connection, apply: bool) -> Result<()> {
    let repo = lj_store::repository::DecisionRepository::new(conn);
    let n = repo.count_orphan_tombstones().await?;
    println!("Orphan tombstones (withdrawn, emptied, no active provenance): {n}");
    let sample = repo.sample_orphan_tombstones(5).await?;
    if !sample.is_empty() {
        println!("source_uid sample: {}", sample.join(", "));
    }
    if n == 0 {
        println!("Nothing to purge.");
        return Ok(());
    }
    if !apply {
        println!("Dry-run: nothing deleted. Re-run with --apply to purge.");
        return Ok(());
    }
    let deleted = repo.purge_orphan_tombstones().await?;
    println!("{deleted} decisions deleted (cascade provenances/chunks/full_text/citations).");
    let remaining = repo.count_orphan_tombstones().await?;
    if remaining != 0 {
        return Err(anyhow!(
            "purge incomplète : {remaining} orphelins résiduels"
        ));
    }
    println!("Verified: 0 orphan left.");
    Ok(())
}

async fn db_analyze(conn: &lj_pg::db::Connection) -> Result<()> {
    // Sans transaction ouverte, chaque `execute` tokio-postgres s'auto-commit.
    // ANALYZE ne tourne pas dans un bloc.
    conn.execute("ANALYZE decisions", &[]).await?;
    conn.execute("ANALYZE decision_chunks", &[]).await?;
    conn.execute("ANALYZE decision_full_text", &[]).await?;
    // Stats fraîches pour l'overlay, les backlinks (GIN `lj_cit_terms`) et le
    // service `/norm/`.
    conn.execute("ANALYZE legal_citation", &[]).await?;
    conn.execute("ANALYZE legal_text", &[]).await?;
    conn.execute("ANALYZE legal_article", &[]).await?;
    // The annonce tables grow by a sliver of their size a day, which never reaches
    // the autoanalyze threshold.
    conn.execute("ANALYZE annonce", &[]).await?;
    conn.execute("ANALYZE annonce_source", &[]).await?;
    conn.execute("ANALYZE annonce_entity", &[]).await?;
    println!("ANALYZE done.");
    Ok(())
}

/// Drops the **invalid** indexes of a table and of its TOAST table. An interrupted
/// `REINDEX CONCURRENTLY` (deadlock, kill, timeout) leaves an `<index>_ccnew` with
/// `indisvalid = false`: never read, but `indisready = true`, so **maintained on
/// every write** at its full size. Called before AND after the reindex.
async fn drop_invalid_indexes(conn: &lj_pg::db::Connection, table: &str) -> Result<()> {
    let rows = conn
        .query(
            "SELECT format('%I.%I', n.nspname, c.relname) FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             JOIN pg_index i ON i.indexrelid = c.oid \
             WHERE NOT i.indisvalid AND i.indrelid IN (to_regclass($1), \
                   (SELECT reltoastrelid FROM pg_class WHERE oid = to_regclass($1)))",
            &[&table],
        )
        .await?;
    for row in &rows {
        let index: String = row.get(0);
        println!(
            "DROP INDEX CONCURRENTLY {index} (invalid, leftover from an interrupted reindex) …"
        );
        conn.batch_execute(&format!("DROP INDEX CONCURRENTLY {index}"))
            .await?;
    }
    Ok(())
}

/// The indexes of a table and of its TOAST table that `db reindex-search` rebuilds: all but
/// the `vchordrq` ones.
async fn rebuilt_indexes(conn: &lj_pg::db::Connection, table: &str) -> Result<Vec<String>> {
    let rows = conn
        .query(
            "SELECT format('%I.%I', n.nspname, c.relname) FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             JOIN pg_index i ON i.indexrelid = c.oid \
             JOIN pg_am a ON a.oid = c.relam \
             WHERE a.amname <> 'vchordrq' AND i.indrelid IN (to_regclass($1), \
                   (SELECT reltoastrelid FROM pg_class WHERE oid = to_regclass($1))) \
             ORDER BY c.oid",
            &[&table],
        )
        .await?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

/// `VACUUM` after a rebuild, with `ANALYZE` on a table carrying a VectorChord index: VectorChord
/// 1.1.1 reports no heap tuples at build, so the rebuild writes 0 to the table's `reltuples`.
async fn vacuum_after_rebuild(conn: &lj_pg::db::Connection, table: &str) -> Result<()> {
    let vchordrq: bool = conn
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_index i \
             JOIN pg_class c ON c.oid = i.indexrelid \
             JOIN pg_am a ON a.oid = c.relam \
             WHERE i.indrelid = to_regclass($1) AND a.amname = 'vchordrq')",
            &[&table],
        )
        .await?
        .get(0);
    let vacuum = if vchordrq {
        "VACUUM (ANALYZE)"
    } else {
        "VACUUM"
    };
    let started = std::time::Instant::now();
    println!("{vacuum} {table} …");
    conn.batch_execute(&format!("{vacuum} {table}")).await?;
    println!(
        "{vacuum} {table} done in {} s.",
        started.elapsed().as_secs()
    );
    Ok(())
}

/// Pooled connections carry a short `statement_timeout`: an older open transaction
/// is a session out of pool, typically a `psql` whose client died unnoticed.
const MAINTENANCE_XACT_GRACE: &str = "5 minutes";

/// A blocker arriving mid-reindex costs as much as one already there.
const MAINTENANCE_SWEEP: std::time::Duration = std::time::Duration::from_secs(60);

/// Cancels transactions older than [`MAINTENANCE_XACT_GRACE`], ours excepted.
/// `REINDEX` and `DROP INDEX CONCURRENTLY` wait on every snapshot older than
/// their own, on any table.
async fn cancel_blocking_transactions(conn: &lj_pg::db::Connection) -> Result<()> {
    let rows = conn
        .query(
            "SELECT pid, application_name, \
                    extract(epoch FROM now() - xact_start)::bigint \
               FROM pg_stat_activity \
              WHERE backend_type = 'client backend' \
                AND pid <> pg_backend_pid() \
                AND application_name IS DISTINCT FROM current_setting('application_name') \
                AND xact_start < now() - $1::text::interval",
            &[&MAINTENANCE_XACT_GRACE],
        )
        .await?;
    for row in &rows {
        let pid: i32 = row.get(0);
        let app: String = row.get(1);
        let age: i64 = row.get(2);
        conn.execute("SELECT pg_cancel_backend($1)", &[&pid])
            .await?;
        println!("maintenance: {age} s transaction cancelled (pid {pid}, application {app}).");
    }
    Ok(())
}

/// Weekly maintenance of the search tables, one connection per table in parallel, no
/// exclusive lock: each index of the table and of its TOAST table but the `vchordrq` ones is
/// rebuilt by `REINDEX INDEX CONCURRENTLY`, then the table gets a plain `VACUUM`.
///
/// The rebuild undoes the btrees' bloat and purges the tantivy tombstones of the BM25 indexes,
/// which the layered merge policy never reclaims. A `vchordrq` index keeps the lists of its
/// build and `VACUUM` removes its dead tuples: each rebuild scans the heap twice and waits on
/// the other tables' rebuilds, which 48 of them on `decision_chunks` stretched past 9,000 s.
///
/// The `VACUUM` makes the heap's dead space reusable in place and keeps the visibility map; it
/// gives nothing back to the OS.
///
/// Alongside, `VACUUM_TABLES` get a `VACUUM (ANALYZE)` alone, one after the other.
///
/// A failure costs its week: the indexes in place stay valid and serve, the leftover is
/// dropped, and the chain reports `chain_failed`. No retry.
///
/// It ends on a `warn!` for each scope seat holding decisions whose passages
/// have no vector index of their own.
async fn db_reindex_search(pool: &deadpool_postgres::Pool) -> Result<()> {
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    cancel_blocking_transactions(&conn).await?;
    let sweeper = tokio::spawn(async move {
        loop {
            tokio::time::sleep(MAINTENANCE_SWEEP).await;
            if let Err(e) = cancel_blocking_transactions(&conn).await {
                eprintln!("maintenance: anti-lock net failed: {e}");
            }
        }
    });

    let mut handles = Vec::new();
    for table in SEARCH_TABLES {
        let pool = pool.clone();
        handles.push(tokio::spawn(async move {
            let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
            conn.batch_execute(&format!(
                "SET statement_timeout = '{REINDEX_STATEMENT_TIMEOUT}'"
            ))
            .await?;
            drop_invalid_indexes(&conn, table).await?;

            let indexes = rebuilt_indexes(&conn, table).await?;
            println!(
                "REINDEX INDEX CONCURRENTLY: {} indexes of {table} … [no exclusive lock]",
                indexes.len()
            );
            let started = std::time::Instant::now();
            for index in &indexes {
                let outcome = conn
                    .batch_execute(&format!("REINDEX INDEX CONCURRENTLY {index}"))
                    .await;
                if let Err(e) = outcome {
                    drop_invalid_indexes(&conn, table).await?;
                    return Err(anyhow!("REINDEX {index} : {e}"));
                }
            }
            println!("REINDEX {table} done in {} s.", started.elapsed().as_secs());

            vacuum_after_rebuild(&conn, table).await?;
            Ok::<(), anyhow::Error>(())
        }));
    }
    let vacuum = {
        let pool = pool.clone();
        tokio::spawn(async move {
            let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
            conn.batch_execute(&format!(
                "SET statement_timeout = '{REINDEX_STATEMENT_TIMEOUT}'"
            ))
            .await?;
            for table in VACUUM_TABLES {
                let started = std::time::Instant::now();
                println!("VACUUM (ANALYZE) {table} …");
                conn.batch_execute(&format!("VACUUM (ANALYZE) {table}"))
                    .await
                    .map_err(|e| anyhow!("VACUUM {table} : {e}"))?;
                println!(
                    "VACUUM (ANALYZE) {table} done in {} s.",
                    started.elapsed().as_secs()
                );
            }
            Ok::<(), anyhow::Error>(())
        })
    };
    let mut failures = Vec::new();
    for (table, handle) in SEARCH_TABLES.iter().zip(handles) {
        if let Err(e) = handle.await? {
            failures.push(format!("{table}: {e}"));
        }
    }
    if let Err(e) = vacuum.await? {
        failures.push(e.to_string());
    }
    sweeper.abort();
    let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
    let unindexed = lj_store::repository::DecisionRepository::new(&conn)
        .unindexed_scope_seats()
        .await?;
    for (seat, decisions) in &unindexed {
        tracing::warn!(
            seat,
            decisions,
            "reindex-search: a scope seat has no vector index, its passages are outside every vector search"
        );
    }
    if unindexed.is_empty() {
        tracing::info!("reindex-search: every scope seat holding decisions has its vector index");
    }
    if !failures.is_empty() {
        return Err(anyhow!(
            "reindex-search en échec — {}",
            failures.join(" ; ")
        ));
    }
    Ok(())
}

/// Tables the JORF and gazette imports append to, vacuumed by `db reindex-search` and never
/// reindexed: autovacuum reaches an append-only table late, and their counts read its visibility map.
const VACUUM_TABLES: [&str; 5] = [
    "text_publication",
    "bodacc_notice",
    "joafe_notice",
    "bodacc_officer",
    "gazette_address",
];

/// Tables porteuses d'index de recherche, couvertes par la maintenance
/// hebdomadaire `db reindex-search` et par le repli manuel `db vacuum-full`.
const SEARCH_TABLES: [&str; 7] = [
    "decision_text",
    "decision_chunks",
    "legal_article",
    "legal_text",
    "legal_article_usage",
    "decisions",
    "parliament_passage",
];

/// `VACUUM FULL` des tables de recherche : compacte le heap et
/// reconstruit **tous** leurs index — seul moyen de purger les tombstones
/// tantivy des gros segments, que les merges par couches ne reprennent
/// jamais. Les cinq tables passent en **parallèle** (une connexion chacune) :
/// le wall-clock tient à la plus grosse. Lock AccessExclusive par table
/// pendant sa réécriture ; un échec n'interrompt pas les autres (join
/// complet puis erreur agrégée).
///
/// Chaque table enchaîne sur un `VACUUM` simple qui reconstruit sa
/// visibility map, que le `VACUUM FULL` laisse vide.
async fn db_vacuum_full(pool: &deadpool_postgres::Pool) -> Result<()> {
    let maintenance_work_mem = "512MB";
    let mut handles = Vec::new();
    for table in SEARCH_TABLES {
        let pool = pool.clone();
        handles.push(tokio::spawn(async move {
            let conn = pool.get().await.map_err(|e| anyhow!("pool.get: {e}"))?;
            // Timeout maintenance + work_mem par connexion (le SET de session
            // de `cmd_db` ne vaut que pour la connexion partagée).
            conn.batch_execute(&format!(
                "SET statement_timeout = '{MAINTENANCE_STATEMENT_TIMEOUT}'; \
                 SET maintenance_work_mem = '{maintenance_work_mem}'"
            ))
            .await?;
            println!("VACUUM FULL {table} (mwm={maintenance_work_mem}) … [lock AccessExclusive]");
            let started = std::time::Instant::now();
            // VACUUM FULL ne peut pas tourner dans un bloc transactionnel.
            conn.batch_execute(&format!("VACUUM FULL {table}")).await?;
            println!(
                "VACUUM FULL {table} done in {} s.",
                started.elapsed().as_secs()
            );
            // VACUUM FULL réécrit le heap et laisse la visibility map VIDE. Tant
            // qu'elle n'est pas reconstruite, tout Index Only Scan va chercher chaque
            // ligne dans le heap pour tester sa visibilité — l'« index only » ne l'est
            // plus. L'autovacuum ne rattrape pas : il se déclenche sur un ratio de
            // lignes mortes que ces tables, fraîchement compactées, mettent des
            // semaines à atteindre. Un VACUUM simple (lock ShareUpdateExclusive, ni
            // lecture ni écriture bloquée) la repose.
            vacuum_after_rebuild(&conn, table).await?;
            Ok::<(), anyhow::Error>(())
        }));
    }
    let mut failures = Vec::new();
    for (table, handle) in SEARCH_TABLES.iter().zip(handles) {
        if let Err(e) = handle.await? {
            failures.push(format!("{table}: {e}"));
        }
    }
    if !failures.is_empty() {
        return Err(anyhow!("VACUUM FULL en échec — {}", failures.join(" ; ")));
    }
    Ok(())
}

async fn db_fill_chunk_seats(
    conn: &lj_pg::db::Connection,
    from_id: i64,
    batch: i64,
    vacuum_every: u64,
    max_secs: u64,
) -> Result<()> {
    let repo = lj_store::repository::DecisionRepository::new(conn);
    let started = std::time::Instant::now();
    let (mut after, mut written, mut since_vacuum) = (from_id, 0u64, 0u64);
    while started.elapsed().as_secs() < max_secs {
        let Some((last, n)) = repo.fill_chunk_seats(after, batch).await? else {
            tracing::warn!(
                written,
                "fill-chunk-seats: every passage carries its decision's seats"
            );
            return Ok(());
        };
        after = last;
        written += n;
        since_vacuum += n;
        if since_vacuum >= vacuum_every {
            repo.vacuum_chunks().await?;
            since_vacuum = 0;
            tracing::info!(after, written, "fill-chunk-seats: vacuumed");
        }
    }
    repo.vacuum_chunks().await?;
    tracing::warn!(
        after,
        written,
        "fill-chunk-seats: time budget spent, resume with --from-id {after}"
    );
    Ok(())
}

/// Purge des tokens/codes MCP expirés — les trois tables.
///
/// `mcp_refresh_tokens` ne fait que croître, sur des lignes qu'aucun chemin
/// ne peut plus valider (`token_refresh` filtre sur `expires_at > now()`).
async fn db_gc_mcp(conn: &lj_pg::db::Connection) -> Result<()> {
    let tokens = conn
        .execute("DELETE FROM mcp_tokens WHERE expires_at < now()", &[])
        .await?;
    let refresh = conn
        .execute(
            "DELETE FROM mcp_refresh_tokens WHERE expires_at < now()",
            &[],
        )
        .await?;
    let codes = conn
        .execute("DELETE FROM mcp_auth_codes WHERE expires_at < now()", &[])
        .await?;
    println!("MCP GC: {tokens} access + {refresh} refresh + {codes} expired code(s) deleted.");
    Ok(())
}

/// Prewarm des index de recherche après un redémarrage : sans lui, la
/// première requête paie l'ouverture des segments à froid.
///
/// La liste est **découverte dans le catalogue**, pas écrite ici : un index
/// neuf est couvert le jour où il existe.
///
/// Deux caches distincts, donc deux modes et aucune concurrence entre eux :
/// l'ANN VectorChord est épinglé en `shared_buffers`, le BM25 est tiré en
/// mode `read` (cache page OS) — les index dépassent ensemble
/// `shared_buffers`.
async fn db_prewarm(conn: &lj_pg::db::Connection) -> Result<()> {
    // Le plus gros d'abord : si le cache manque, c'est lui qu'on veut dedans.
    const INDEXES: &str = "SELECT am.amname, c.relname, t.relname, pg_relation_size(c.oid) \
         FROM pg_index i \
         JOIN pg_class c ON c.oid = i.indexrelid \
         JOIN pg_class t ON t.oid = i.indrelid \
         JOIN pg_am am ON am.oid = c.relam \
         WHERE am.amname IN ('vchordrq', 'bm25') \
         ORDER BY pg_relation_size(c.oid) DESC";

    let mut chauffes = 0usize;
    for row in conn.query(INDEXES, &[]).await? {
        let am: &str = row.get(0);
        let index: &str = row.get(1);
        let table: &str = row.get(2);
        let octets: i64 = row.get(3);

        // Les index du banc vivent dans la même base mais aucune requête servie ne
        // les lit.
        if table.starts_with("bench_") {
            println!("{index}: skipped (bench index, off the served path)");
            continue;
        }

        let go = octets as f64 / 1e9;
        if am == "vchordrq" {
            println!("vchordrq_prewarm('{index}') … [{go:.1} GB, pinned in shared_buffers]"); // sql-splice-ok: progress line, the query below binds $1
            let r = conn
                .query_one("SELECT vchordrq_prewarm($1::text::regclass, 0)", &[&index])
                .await?;
            // Rend un RAPPORT texte multi-ligne (hauteur de l'arbre, nœuds, pages),
            // pas un compte de blocs.
            let rapport: String = r.get(0);
            for ligne in rapport.lines().filter(|l| !l.trim_matches('-').is_empty()) {
                println!("  {}", ligne.trim_end());
            }
        } else {
            println!("pg_prewarm('{index}', 'read') … [{go:.1} GB, OS page cache]"); // sql-splice-ok: progress line, the query below binds $1
            let r = conn
                .query_one("SELECT pg_prewarm($1::text::regclass, 'read')", &[&index])
                .await?;
            // `pg_prewarm` rend le nombre de blocs (int8) chargés.
            let blocs: i64 = r.get(0);
            println!("  {blocs} blocs");
        }
        chauffes += 1;
    }
    println!("{chauffes} indexes prewarmed");
    Ok(())
}
