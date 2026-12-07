# Integration Decision — Justiça Livre

```yaml
decision: patch
upstream_remote: upstream
upstream_url: https://github.com/librejustice/librejustice.git
upstream_branch: main
ci_workflow_path: .github/workflows/ci.yml
```

## Allowed Core Files

```yaml
allowed_core_files:
  - Cargo.toml
  - packages/lj-norm/src/jurisdictions.rs
  - packages/lj-norm/src/referential_labels.rs
  - packages/lj-dtos/src/lib.rs
  - packages/lj-api/Cargo.toml
  - packages/lj-api/src/config.rs
  - packages/lj-api/src/routes.rs
  - packages/lj-api/src/state.rs
  - packages/lj-api/src/lib.rs
  - packages/lj-api/src/overlay_qa.rs
  - packages/lj-web/Cargo.toml
  - packages/lj-web/build.rs
  - packages/lj-web/src/i18n/mod.rs
  - packages/lj-web/src/jurisdiction.rs
  - packages/lj-web/src/app.rs
  - apps/lj-server/src/main.rs
  - apps/lj-ingest/src/pipeline/slugs.rs
  - mcp/lj_mcp.py
  - mcp/test_lj_mcp.py
  - apps/lj-ingest/src/main.rs
  - apps/lj-ingest/src/pipeline/mod.rs
  - apps/lj-ingest/src/pipeline/court_sites.rs
  - apps/lj-ingest/src/pipeline/stj.rs
  - packages/lj-parse/src/court_sites.rs
  - packages/lj-norm/src/applicability.rs
  - packages/lj-store/src/repository/similar.rs
```

*(Note: `.github/workflows/ci.yml` is owned by Session S9 and created outside core crates; `overlay/` and `docs/overlay/` are overlay paths.)*

## Landing route amendment (2026-12-03, #73)

The approved sixteenth path is limited to the reader landing redirect and its tests. The server chooses a jurisdiction before calling the web application. An overlay build must default to Brazil for an anonymous first visit and preserve supported reader preferences and country selections. Ordinary builds retain their French fallback.

## Native import amendment (2026-12-03)

The approved seventeenth path registers Brazil in the native importer’s alpha-3 country table. The real PostgreSQL import inserted the articles and then failed while generating their slugs. This registration lets the importer finish using the same country-code convention as its existing jurisdictions.

## Stdio MCP reader dates (2026-12-03, #108)

The approved client and test paths preserve the consultation date when the original stdio MCP client links to a Brazilian article. A dated search result must open the same historical version in the reader.

## Original judicial features (2026-12-03, #108)

The seven approved paths connect the STJ importer to native decision extraction and storage, route the judicial gazette to Brazil, and exercise the original similar-decision index test against its consolidated migration.

## Rationale (Go/No-Go Analysis)

### Why `hook` (zero core edits) is insufficient
The S1 upstream audit (`docs/overlay/upstream-audit.md`) established four hard technical barriers in the upstream Rust workspace that prevent a pure zero-core-edit `hook` approach:
1. **Compile-time `Ui` struct & `Lang` enum (`packages/lj-web/src/i18n/mod.rs`)**: Upstream does not load runtime JSON/YAML locale files. All 1,260 UI fields are compiled into a static Rust `Ui` struct selected by `Lang::{Fr, De, Nl}`. Adding `pt-BR` requires adding `Lang::Pt` and wiring `packages/lj-web/build.rs` (or a compile-time loader) to read `overlay/locales/pt-BR/`.
2. **`checked_lang` 2-letter validation (`packages/lj-api/src/routes.rs`)**: `checked_lang` strictly rejects any language tag longer than 2 lowercase ASCII characters (returning HTTP 422 for `"pt-BR"`). A minimal patch is needed to normalize `"pt-BR"`/`"pt_BR"` to `"pt"` and default reader language/place (`packages/lj-dtos/src/lib.rs`, `packages/lj-web/src/jurisdiction.rs`, `packages/lj-web/src/app.rs`) when overlay mode is active.
3. **`lj_norm::jurisdictions` gate in `load-legal-corpus` (`apps/lj-ingest/src/pipeline/legal_corpus.rs`, `packages/lj-norm/src/jurisdictions.rs`)**: `lj-ingest load-legal-corpus` calls `lj_norm::jurisdictions::from_url_segment` and aborts with `unknown jurisdiction` for `"BR"` or `"br.*"`. Adding `"BR"` (and Brazilian labels in `packages/lj-norm/src/referential_labels.rs`) unlocks the native `load-legal-corpus` JSON ingestion hook without editing `apps/lj-ingest` at all.
4. **Absent QA `/answer` endpoint (`packages/lj-api/src/routes.rs`)**: Upstream exposes only search endpoints (`GET /internal/search-textes`, `GET /api/search-textes`) and MCP JSON-RPC (`POST /mcp`). Neither `/ask`, `/answer`, nor `/chat` exists. S7 must add `packages/lj-api/src/overlay_qa.rs` and register `POST /api/overlay/answer` (and/or `POST /internal/answer`) in `packages/lj-api/src/routes.rs` backed by upstream retrieval + `lj-llm` synthesis + `jl.disclaimer.*` / `jl.referral.*`.

### Why `fork` is unnecessary
Upstream already provides clean boundaries for almost the entire system:
- `apps/lj-ingest/src/pipeline/legal_corpus.rs` (`lj-ingest load-legal-corpus`) natively ingests `CorpusDoc` + `LanguageTexts` JSON from `$LIBREJUSTICE_STATE_DIR/ingest/corpus/*.json` with zero changes to `apps/lj-ingest` or `packages/lj-store` migrations once `"BR"` is registered in `lj-norm`.
- `packages/lj-store` retrieval (`article_vector_leg` and `search_articles`) does not filter out non-French `language` rows and works natively with `qwen3-embedding-0.6b` multilingual embeddings and `DummyEmbedder` (`LIBREJUSTICE_EMBED_BACKEND=dummy`).
- `packages/lj-llm` already ships `MistralClient`, `GeminiClient`, and `AnthropicBatches`.
- Confining core changes to the documented `allowed_core_files` above keeps >95% of the upstream workspace untouched, allows S7 to draft clean upstream PR notes (`overlay/loader/UPSTREAM_PR.md`), and enables S9's `merge-dry-run` (`git merge --no-commit --no-ff upstream/main`) and core-diff guard to keep upstream syncs mechanical.

## Contract Amendment-Window Policy

1. **Frozen baseline**: All schemas (`source-manifest.schema.json`, `normalized-document.schema.json`, `sentinels.schema.json`), `id-grammar` regexes, `jurisdiction` enum, `parser-interface`, and `store-and-answer-interface` in `overlay/contracts/` carry `schema_version` (starting at `"1.0.0"`).
2. **Additive-only revision window**: Until each source (`federal`, `sp_estadual`, `sp_municipal`, `cvm`) completes its first real-data parse in S3–S6, contract amendments are **additive only** (new optional fields, extended metadata, never breaking existing required fields or removing enum values).
3. **Single merge gate**: Any proposed contract amendment or threshold tuning must land via an explicit PR against the S1 contracts branch (or `overlay/contracts/` after S1 merges) with updated schema tests in `overlay/contracts/tests/` passing `make -C overlay test`.
4. **Core-file escalation**: No session may edit a core file outside `allowed_core_files` above without first amending this `allowed_core_files` list via PR review and re-running the S9 core-diff guard.
