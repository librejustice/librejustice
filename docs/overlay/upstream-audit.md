# Upstream Audit — librejustice

This document records the Session S1 technical audit of the upstream `librejustice` repository at commit `7197a52` (`main`). Every backticked path in this document was verified to exist on disk (`test -e`).

## Overview & Tech Stack

`librejustice` is a pure Rust workspace (`Cargo.toml`, `Cargo.lock`, pinned toolchain 1.98.1 in `rust-toolchain.toml`) built with Axum, Leptos SSR/WASM (`packages/lj-web`), and PostgreSQL 18 with ParadeDB BM25 and VectorChord (`infra/Dockerfile.pg`), plus a thin Python stdio MCP wrapper (`mcp/lj_mcp.py`).

- **Binaries (`apps`)**: `apps/lj-server` (HTTP and Leptos SSR entrypoint `apps/lj-server/src/main.rs` and `apps/lj-server/src/web_backend.rs`), `apps/lj-ingest` (batch ingestion CLI `apps/lj-ingest/src/main.rs`), `apps/lj-redact`, `apps/lj-htr`.
- **Core library crates (`packages`)**: `packages/lj-api`, `packages/lj-web`, `packages/lj-store`, `packages/lj-norm`, `packages/lj-dtos`, `packages/lj-llm`, `packages/lj-summary`, `packages/lj-sources`, `packages/lj-pg`, `packages/lj-extract`, `packages/lj-textsearch`, `packages/lj-mcp-tools`.
- **Infrastructure (`infra`)**: `infra/docker-compose.yml`, `infra/Dockerfile.app`, `infra/Dockerfile.pg`, `infra/crontab`.
- **Task orchestration**: `.mise.toml` (with `uv` for Python MCP tests) and `.env.example`.

## Hook-Points Summary Table

| Area | Upstream File Path (Verified) | Line Numbers | Upstream Mechanism | Overlay Gap / Hook Point |
|---|---|---|---|---|
| i18n enum & catalog | `packages/lj-web/src/i18n/mod.rs` | 65–69, 75–267, 399–409 | Compile-time `Lang` enum (`Fr`, `De`, `Nl`) and static `Ui` struct (1,260 `pub` fields across 26 modules) | Add `Pt` variant + pt-BR `Ui` catalog (generated/loaded from overlay locales) and default locale override |
| Base locale (`fr`) | `packages/lj-web/src/i18n/fr/mod.rs` | 28 | Static `FR` instance of `Ui` split across 25 module files | Reference base key/field set (1,260 fields across 26 files) for pt-BR parity |
| Legal disclaimer string | `packages/lj-web/src/i18n/fr/legal.rs` | 92 | Static French non-advice disclaimer | Complement with jl disclaimer and referral keys in pt-BR |
| API lang validation | `packages/lj-api/src/routes.rs` | 938, 1162–1187, 2817–2822 | `checked_lang` strictly enforces 2 lowercase ASCII bytes | Rejects 5-char "pt-BR"; normalize "pt-BR" to "pt" or handle in overlay route |
| Browser locale detection | `packages/lj-api/src/locale.rs` | — | Parses `Accept-Language` and `cf-ipcountry` | Defaults outside CH/BE/NL fall back to French unless overridden |
| Default reader place | `packages/lj-dtos/src/lib.rs` | 1303, 1319 | `DEFAULT_READER_PLACE` ("FR-M"), `READER_LANG_COOKIE` ("lj-lang") | Default reader place and language fallback assume France |
| Web jurisdiction default | `packages/lj-web/src/jurisdiction.rs` | 16 | `FRANCE` ("fr") default reader scope | Override default jurisdiction to Brazil (`BR`) when overlay mode is active |
| Web language redirect | `packages/lj-web/src/app.rs` | 37–46 | `LANG_REDIRECT` routing and locale selection | Default redirect/cookie fallback needs `pt` support in overlay mode |
| Corpus jurisdiction gate | `packages/lj-norm/src/jurisdictions.rs` | 11–88, 254–260 | `DOMESTIC_REGIONS` (FR, EU, INTL) and 61 `COUNTRIES` | Rejects "BR" and dotted tags; add "BR" recognition |
| Jurisdiction labels | `packages/lj-norm/src/referential_labels.rs` | 17–89 | Human labels for recognized jurisdictions | Add "BR" / Brazilian sub-jurisdiction labels |
| API settings & env | `packages/lj-api/src/config.rs` | 12–420 | `Settings` loaded solely from env vars | No YAML config reader; bridge overlay config via env or loader |
| API application state | `packages/lj-api/src/state.rs` | — | `AppState` holds DB pool, embedder, LLM clients, rerank pool | Wire overlay QA/prompt state into `AppState` |
| Ingest settings & paths | `apps/lj-ingest/src/config.rs` | 84–209 | Reads `LIBREJUSTICE_STATE_DIR` and corpus path | Delegates to `StatePaths` (`packages/lj-sources/src/state_paths.rs`) |
| Corpus JSON ingestion | `apps/lj-ingest/src/pipeline/legal_corpus.rs` | 33–193, 273–380, 522–570 | `load-legal-corpus` reads `CorpusDoc` and `LanguageTexts` JSONs | Clean JSON export boundary once "BR" is allowed in `lj-norm` |
| Norm embedding pipeline | `apps/lj-ingest/src/pipeline/embed_norms.rs` | 31 | `embed-norms` embeds articles into `legal_article_passage` | Clean post-load vector indexing hook |
| Text search & retrieval | `packages/lj-api/src/legi.rs` | 2279–2427, 2822–3156, 4331–4369 | `search_textes` searches `legal_article` and vectors | Retrieval-only; no LLM synthesis or answer QA route exists upstream |
| Repository SQL & RRF | `packages/lj-store/src/repository/referential.rs` | 4085–4168, 4296–4842, 6567–6999 | `article_vector_leg`, `search_articles`, `push_scope` | Filters by `jurisdiction`, not `language`; returns `texte`, `language`, `jurisdiction` |
| LLM & embedder clients | `packages/lj-llm/src/backend.rs` | 21–26, 332 | Embedding instructions (`LEGAL_QUERY_INSTRUCTION`), `DummyEmbedder` | `DummyEmbedder` enables offline tests; query instructions are FR/EU-centric |
| Chat LLM clients | `packages/lj-llm/src/mistral.rs` | 202–235 | `MistralClient` (plus `packages/lj-llm/src/gemini.rs`, `packages/lj-llm/src/anthropic.rs`) | Available for overlay QA synthesis; no QA route wired today |
| Summarization prompts | `packages/lj-summary/src/lib.rs` | 70–171 | Batch decision summarizer ("pt" mapped to "Portuguese" at line 158) | Offline decision summarization only; templates live in `packages/lj-summary/data` |
| Rerank prompt | `packages/lj-api/src/rerank.rs` | 57–71 | French `LISTWISE_SCORE_SYS` prompt for search reranking | Search rerank only, not citizen Q&A |
| Task & lint runner | `.mise.toml` | 51, 79–85, 609–752 | Runs cargo fmt, clippy, test, pytest, hurl | No GitHub Actions workflow directory exists upstream today |

## 1. i18n (Localization Files, Locale Codes, and UI Catalog)

Upstream has **no JSON, YAML, FTL, or PO runtime locale files**. All UI copy is compiled directly into Rust static structs:

- **Locale enum**: `packages/lj-web/src/i18n/mod.rs` (lines 65–69) defines `Lang` with variants `Fr`, `De`, and `Nl` (`ALL` at line 75).
- **UI catalog structure**: `packages/lj-web/src/i18n/mod.rs` (lines 236–267) defines `Ui` with 3 function pointers (`lang_name`, `law_adjective`, `list`) and 24 UI sub-structs (`shell`, `home`, `search`, `notices`, `norm`, `hubs`, `sources`, `legal`, `open_source`, `api_guide`, `mcp_guide`, `account`, `profile`, `decision`, `tools`, `quantum`, `feedback`, `dates`, `directory`, `entity`, `redact`, `provenance`, `numbers`, `referential`).
- **Field inventory**: Across the 26 Rust modules in `packages/lj-web/src/i18n` (`packages/lj-web/src/i18n/fr/mod.rs` plus 24 submodule files and `packages/lj-web/src/i18n/places.rs`), there are **1,260 `pub` fields** in the UI catalog schema. Peer locales reside in `packages/lj-web/src/i18n/de/mod.rs` (`DE`) and `packages/lj-web/src/i18n/nl/mod.rs` (`NL`).
- **Locale selection and validation**:
  - Web UI (`packages/lj-web/src/i18n/mod.rs` lines 184–204 and 399–409; `packages/lj-web/src/app.rs` lines 37–46) resolves language from the query parameter, the "lj-lang" cookie (`READER_LANG_COOKIE` in `packages/lj-dtos/src/lib.rs` line 1319), or `jurisdiction_default`, falling back to French.
  - API validation (`packages/lj-api/src/routes.rs` lines 1166–1176) defines `checked_lang`, which strictly accepts **only two lowercase ASCII letters** (`len == 2`), rejecting "pt-BR" with HTTP 422 while allowing "pt".
  - Browser detection (`packages/lj-api/src/locale.rs`) inspects `Accept-Language` and `cf-ipcountry`.
- **Hardcoded French/European defaults**: `DEFAULT_READER_PLACE` is "FR-M" (`packages/lj-dtos/src/lib.rs` line 1303), `DOMESTIC_REGIONS` is FR, EU, INTL (`packages/lj-norm/src/jurisdictions.rs` line 11), `FRANCE` is "fr" (`packages/lj-web/src/jurisdiction.rs` line 16), and ParadeDB BM25 index migrations configure French stopwords (`packages/lj-store/migrations/0118_release_2026_07_08.sql` line 194 and `packages/lj-store/migrations/0512_release_2026_12_01.sql` line 29).

## 2. Config (Env Vars, Settings, and Runtime Loading)

Upstream has **no YAML, TOML, or JSON application configuration loader** at runtime; all settings come from environment variables (documented in `.env.example` lines 1–99):

- **API/Server configuration**: `packages/lj-api/src/config.rs` (lines 12–420) loads `Settings` from `LIBREJUSTICE_*` and `LIBREJUSTICE_API_*` environment variables (default `LIBREJUSTICE_API_BIND_PORT` is 8300 at line 209; `LIBREJUSTICE_API_LEG_LIMIT` defaults to 200; `LIBREJUSTICE_API_VCHORD_PROBES` defaults to 20).
- **Ingest configuration**: `apps/lj-ingest/src/config.rs` (lines 84–209) reads `LIBREJUSTICE_STATE_DIR` and resolves the corpus directory via `StatePaths` (`packages/lj-sources/src/state_paths.rs` lines 44–71) to the `ingest` `corpus` subdirectory under `LIBREJUSTICE_STATE_DIR` (default under the user local data directory).
- **Leptos SSR configuration**: `apps/lj-server/src/main.rs` (line 56) reads workspace Leptos metadata from `Cargo.toml` (lines 265–321) plus `LEPTOS_*` environment variables (port 3000 in dev, port 8300 in `infra/docker-compose.yml`).
- **Embedder & LLM configuration**: `packages/lj-api/src/embedder.rs` (lines 19–68) reads `LIBREJUSTICE_EMBED_BACKEND` (`auto`, `dummy`, `openai-http`, `cloudflare`), `LIBREJUSTICE_EMBED_URL`, and `LIBREJUSTICE_EMBED_API_KEY`. `packages/lj-api/src/state.rs` wires rerank pools and API key seeds (`LIBREJUSTICE_SEED_MISTRAL_KEYS`, `LIBREJUSTICE_SEED_GEMINI_KEYS`).

## 3. Prompt, Answer Generation, and Citations

Upstream is a **legal search engine and norm/decision browser, not a conversational RAG Q&A assistant**. It has **no existing `answer` pipeline or HTTP Q&A endpoint** (no ask, answer, or chat route exists in `packages/lj-api/src/routes.rs` or `packages/lj-web/public/openapi.json`):

- **Existing prompt templates**:
  - Offline decision summarization: `packages/lj-summary/src/lib.rs` (lines 70–171) and 15 template text files under `packages/lj-summary/data` (notably `packages/lj-summary/data/summary_prompt_block_en.txt` uses `{target_language}`, and `packages/lj-summary/src/lib.rs` line 158 already maps "pt" to "Portuguese").
  - Listwise search reranking: `packages/lj-api/src/rerank.rs` (lines 57–71) defines `LISTWISE_SCORE_SYS` in French for Mistral reranking.
  - Asymmetric embedding prefixes: `packages/lj-llm/src/backend.rs` (lines 21–26) defines `LEGAL_QUERY_INSTRUCTION` and `NORM_QUERY_INSTRUCTION` in English referencing French/European law.
  - MCP tool instructions: `packages/lj-mcp-tools/data/mcp-tools.json` (line 2).
  - Generic disclaimer: `packages/lj-web/src/i18n/fr/legal.rs` (line 92) holds a static French non-advice sentence.
- **Available LLM clients**: `packages/lj-llm/src/mistral.rs` (`MistralClient`, lines 202–235), `packages/lj-llm/src/gemini.rs` (`GeminiClient`), and `packages/lj-llm/src/anthropic.rs` (`AnthropicBatches`) are available in `packages/lj-llm`, while `packages/lj-llm/src/openai_http.rs` handles embeddings.
- **Current response format**: Search endpoints (internal and public search-textes routes) return structured hits (`ArticleSearchHit` and `ArticleSearchResponse` in `packages/lj-dtos/src/lib.rs` lines 1972–2036) with `jurisdiction`, `lang`, and highlighted `snippet`, not synthesized prose answers, verbatim quote verification payloads, or referral links.

## 4. CI (Workflows, Linters, and Task Runners)

Upstream contains **no GitHub Actions workflow directory** (no workflow YAML files exist in the repository). Task automation and lint checks are defined in `.mise.toml`:

- **Linting**: `.mise.toml` `lint` task runs `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
- **Testing**: `.mise.toml` (line 51) `test` task runs `lint`, `cargo test --workspace --tests`, and `uv run pytest mcp -q`.
- **Live HTTP verification**: `.mise.toml` defines `smoke` (line 747), `contract`, `contract-deploy`, `contract-mcp`, and `contract-authed` tasks executing Hurl specs in `tests/smoke` and `tests/contract`.
- **Host CI tooling**: `cargo`, `rustc`, `uv`, `docker`, `make`, `jq`, and `actionlint` are installed locally, enabling S9 to author and validate a new GitHub Actions workflow file at the path recorded in `docs/overlay/integration-decision.md`.

## 5. Test Runners, Suites, and Offline Mocks

- **Rust workspace test suite**: `cargo test --workspace --tests` runs unit and integration tests across `apps` and `packages`, including:
  - Web SSR/SEO parity tests: `packages/lj-web/tests/parity_web_seo.rs`.
  - API routing & dependency boundary tests: `packages/lj-api/src/routes.rs` (lines 2975–3252) and `packages/lj-api/src/lib.rs`.
  - Database-backed norm embedding queue test (marked ignored without `LIBREJUSTICE_TEST_DB_URL`): `packages/lj-store/tests/norm_embed_queue.rs` (line 76).
- **Python MCP tests**: `mcp/test_lj_mcp.py` executed via `uv run pytest mcp -q`.
- **Hurl smoke & contract suites**: `tests/smoke/health.hurl`, `tests/smoke/robots.hurl`, `tests/smoke/search.hurl`, and 24 files in `tests/contract` (including `tests/contract/search-textes.hurl`).
- **Offline embedder mock**: Setting `LIBREJUSTICE_EMBED_BACKEND=dummy` selects `DummyEmbedder` (`packages/lj-api/src/embedder.rs` line 21; `packages/lj-llm/src/backend.rs` line 332), allowing deterministic offline indexing and retrieval tests without external embedding APIs.

## 6. Storage, Ingestion, and Vector Retrieval Backend

- **PostgreSQL 18 + ParadeDB + VectorChord**:
  - Defined in `infra/Dockerfile.pg` (lines 4–14) and `infra/docker-compose.yml` (lines 7–42): PostgreSQL 18 with ParadeDB `pg_search` (BM25), `pgvector`, and VectorChord (`rabitq8` 1024-dim for decisions, `rabitq4` 512-dim for norms). `packages/lj-pg/src/db.rs` sets the Postgres search path to `public,paradedb,comptes`.
  - Core norm tables defined in `packages/lj-store/migrations/0118_release_2026_07_08.sql`, `packages/lj-store/migrations/0476_release_2026_11_21.sql`, and `packages/lj-store/migrations/0512_release_2026_12_01.sql`: `legal_text`, `legal_article` (default `language` "fr" at `packages/lj-store/migrations/0476_release_2026_11_21.sql` line 1316), `legal_article_passage` (512-dim `rabitq4` embeddings), `legal_article_text`, `legal_text_alias`, and `legal_toc_edge`.
  - `tantivy` (`Cargo.toml`, `packages/lj-textsearch`) is used in-process for snippet/tokenization helpers, not as primary persistent storage.
- **Curated JSON Ingestion Hook (`apps/lj-ingest`)**:
  - `apps/lj-ingest/src/main.rs` (lines 1363–1368, 2503, 3344) exposes the `load-legal-corpus` subcommand, implemented in `apps/lj-ingest/src/pipeline/legal_corpus.rs` (lines 33–380, 522–570, 920–948).
  - It reads all JSON files in the corpus directory under `LIBREJUSTICE_STATE_DIR` and deserializes each file as both `CorpusDoc` (required: `text_uid`, `source`, `jurisdiction`, `title`, `nature`, `articles`) and `LanguageTexts` (optional top-level `language` plus per-article `texts`, writing secondary translations via `packages/lj-store/src/repository/language_texts.rs` lines 38–50).
  - **Hard jurisdiction gate**: `apps/lj-ingest/src/pipeline/legal_corpus.rs` (lines 522–526) rejects any `jurisdiction` not accepted by `from_url_segment` in `packages/lj-norm/src/jurisdictions.rs` (lines 11–88, 254–260). Neither "BR" nor dotted Brazilian jurisdiction tags are currently registered, and `packages/lj-norm/src/referential_labels.rs` (lines 17–89) has no "BR" label.
  - `apps/lj-ingest/data/curated_sources.tsv` and `apps/lj-ingest/data/jurisdiction_seed.tsv` provide upstream metadata seeds.
  - Vector indexing runs via `embed-norms` (`apps/lj-ingest/src/pipeline/embed_norms.rs` line 31).
- **Retrieval & Docker Runtime**:
  - `packages/lj-api/src/legi.rs` (`search_textes`, lines 2279–2356 and 2822–3156) delegates to `packages/lj-store/src/repository/referential.rs` (`article_vector_leg` at lines 4085–4168 and `search_articles` at lines 4296–4842; row types in `packages/lj-store/src/repository/types.rs` lines 432–453).
  - Neither `article_vector_leg` nor `search_articles` filters by `language`; both filter solely by `jurisdiction` (via `push_scope`, lines 6982–6999) and return `texte`, `language`, and `jurisdiction`.
  - HTTP search endpoints (internal and public search-textes routes in `packages/lj-api/src/routes.rs` lines 82, 1720–1723, 2305–2460) do not accept a `lang` query parameter.
  - `infra/docker-compose.yml` runs `postgres` on localhost ports 5432 and 5433 by default, while `app` (built via `infra/Dockerfile.app` from host-compiled binaries and `infra/crontab`, listening on port 8300) and `caddy` use `staging` and `prod` profiles, and `embed` (llama.cpp server) uses the `embed` profile.
