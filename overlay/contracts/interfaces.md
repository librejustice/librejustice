# Overlay Contracts & Interfaces (`schema_version: "1.0.0"`)

This specification freezes the shared contracts between Session S1 and Wave 2 sessions (S2–S10).

## 1. Jurisdiction Enum (`jurisdiction-tags`)

Every `source-manifest`, `normalized-document`, `sentinel`, and `eval` question MUST use one of these exact 4 jurisdiction tags:

- `br.federal`
- `br.sp.estadual`
- `br.sp.municipal.sao_paulo`
- `br.federal.cvm`

## 2. Canonical ID Grammar (`id-grammar`)

Every document `id` MUST match either the LexML URN grammar (preferred when a LexML URN exists) or the synthetic `urn:jl:` grammar (for SP municipal norms or CVM instruments without LexML coverage):

- lexml_urn_regex: `^urn:lex:br([;:][a-z0-9._-]+)+:[0-9]{4}(-[0-9]{2}-[0-9]{2})?;[a-z0-9._-]+$`
- synthetic_urn_regex: `^urn:jl:[a-z0-9_]+:[a-z0-9._-]+:[0-9]{4}-[0-9]{2}-[0-9]{2};[a-zA-Z0-9._-]+$`

Synthetic IDs follow the template:

```text
urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>
```

Examples:
- Federal (LexML URN): `urn:lex:br:federal:lei:1990-09-11;8078`
- SP Estadual (LexML URN): `urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101`
- SP Municipal (Synthetic): `urn:jl:sp_municipal:lei_organica:1990-04-04;0`
- CVM (Synthetic): `urn:jl:cvm:resolucao:2022-07-13;160`

## 3. Parser Interface (`parser-interface`)

Each parser is resolved by convention from the manifest's `parser` field to:

- `overlay/ingest/parsers/<name>/__init__.py` (or `overlay/ingest/parsers/<name>/parser.py`)

It MUST expose:

```python
def parse(raw_input: Path | str | bytes | Iterable[Any], manifest: dict[str, Any]) -> Iterable[dict[str, Any]]:
    ...
```

Contract rules:
1. `parse(raw_input, manifest)` yields or returns `dict` objects conforming to `overlay/contracts/normalized-document.schema.json`.
2. Parsers MUST filter out legislative bills (`PL`, `PLP`, `PEC`, etc.) when ingesting enacted law corpora; bills MUST NOT be emitted as normalized enacted norms.
3. Parsers MUST NOT fabricate consolidated text: when only original text is available, set `consolidated: false`; when revocation status cannot be determined, set `status: "unknown"`.
4. `schema_version` on emitted documents MUST be `"1.0.0"` (matching the active contract version).
5. Because `overlay/contracts/source-manifest.schema.json` enforces `additionalProperties: false`, source-specific manifest parameters (e.g., LexML SRU/gap-fill queries or index filters) MUST live inside `index_count_query` (when provided as a non-empty object) or parser defaults, unless amended additively during the §5 amendment window.

## 4. Store & Answer Interface (`store-and-answer-interface`)

Based on the S1 upstream audit (`docs/overlay/upstream-audit.md`):

### 4.1 Overlay Store
- **Location**: `overlay/data/store/<source_id>.jsonl` (overridable via `JL_OVERLAY_STORE_DIR`).
- **Format**: UTF-8 JSON Lines (`.jsonl`), one `normalized-document` JSON object per line, deduplicated and keyed by `id` (incremental updates replace existing records with matching `id` when content changes).

### 4.2 Export Hook to Upstream Index
- Upstream `apps/lj-ingest/src/pipeline/legal_corpus.rs` (`lj-ingest load-legal-corpus`) ingests JSON files from `$LIBREJUSTICE_STATE_DIR/ingest/corpus/*.json` matching `CorpusDoc` + `LanguageTexts`.
- `overlay/loader/` (S7) exports normalized documents from the overlay store into `$LIBREJUSTICE_STATE_DIR/ingest/corpus/<sanitized_id>.json` with:
  - `text_uid`: normalized document `id`
  - `source`: `source_id`
  - `jurisdiction`: `"BR"` (mapped to `lj_norm::jurisdictions`)
  - `title`: normalized document `title` (required by `CorpusDoc`)
  - `nature`: `doc_type`
  - `language`: `"pt"`
  - `articles`: mapped to `CorpusArticle` (`num`, `texte`, `title_path`)
  - Optional `CorpusDoc` metadata when available: `date_texte` (normalized `date`), `source_url` (normalized `source_url`), and `source_asof` (`YYYY-MM-DD` derived from `fetched_at`).
- Followed by `lj-ingest load-legal-corpus` and `lj-ingest embed-norms` when PostgreSQL is active.

### 4.3 `answer(question)` & HTTP Endpoint (`E2E-6`)
- **Python / Evaluation Interface** (`overlay/loader/`):
  ```python
  def answer(question: str, *, jurisdiction: str | None = None) -> dict[str, Any]:
      ...
  ```
  Must return a dict containing:
  - `text` (str): pt-BR plain-language answer (or refusal + referral for advice-seeking queries), always including `jl.disclaimer.*` text.
  - `citations` (list[str]): list of canonical document `id` values (`urn:lex:...` or `urn:jl:...`) retrieved from the store/index.
  - `quotes` (list[str | dict]): verbatim excerpts (either `"..."` strings or `{"doc_id": ..., "quote": ...}`) traceable to cited documents in the store.
  - `disclaimer_included` (bool): `True` when disclaimer text is present.
  - `refusal` (bool): `True` when advice-seeking query triggered refusal + `jl.referral.*`.
  - `lang` (str): `"pt-BR"` (or `"pt"`).
- **Rust HTTP Endpoint** (`packages/lj-api/src/overlay_qa.rs`, wired in `packages/lj-api/src/routes.rs`):
  - `POST /api/overlay/answer` (and/or `POST /internal/answer`) accepting `{"question": "...", "jurisdiction": "..."}` and returning HTTP 200 JSON `{text, citations, quotes, lang, disclaimer_included, refusal}`.

### 4.4 Makefile Runner Environment
- `overlay/Makefile` defines `UV_PY := uv run --python 3.12 --with pytest --with pyyaml --with jsonschema` and executes all targets with `cwd=overlay/`.
- Wave 2 Python modules (`ingest`, `loader`, `ci`, `eval`) executed via `make -C overlay <target>` run inside that isolated `uv` environment (`pytest`, `pyyaml`, `jsonschema`, and Python 3.12 stdlib such as `urllib.request`, `html.parser`, `xml.etree.ElementTree`, `zipfile`) unless `overlay/Makefile` is explicitly extended in a later PR; shell scripts (e.g., `ci/merge_dry_run.sh`) must resolve the git repository root since `make -C overlay` runs in `overlay/`.

## 5. Amendment-Window Policy

1. All schemas (`source-manifest.schema.json`, `normalized-document.schema.json`, `sentinels.schema.json`) carry `schema_version: "1.0.0"`.
2. Until each source (`federal`, `sp_estadual`, `sp_municipal`, `cvm`) finishes its first real-data parse in S3–S6, schema amendments are **additive only** (optional fields or widened descriptions; no breaking renames, removals, or enum contractions).
3. Amendments must land via PR updating `overlay/contracts/` and `overlay/contracts/tests/test_contracts.py` with `make -C overlay test` passing.
