# Overlay Contracts & Interfaces (`schema_version: "1.1.0"`)

This specification freezes the shared contracts between Session S1 (including Amendment 1 `schema_version: "1.1.0"` additive contracts) and Wave 2 sessions (S2–S10).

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
4. `schema_version` on emitted documents MUST be `"1.0.0"` or `"1.1.0"` (additive `1.1.0` fields are optional so `1.0.0` documents remain valid).
5. Because `overlay/contracts/source-manifest.schema.json` enforces `additionalProperties: false`, source-specific manifest parameters (e.g., LexML SRU/gap-fill queries or index filters) MUST live inside `index_count_query` (when provided as a non-empty object) or parser defaults, unless amended additively during the §5 amendment window.
6. **Amendment 1 (`1.1.0`) Source-Manifest Fields** (optional):
   - `text_source` (URI string): official publisher URL for act text.
   - `discovery_sources` (list[str]): optional discovery/URN sources (e.g., LexML).
   - `inventory_scope` (str): explicit sentence defining what `inventory_count` covers.
7. **Amendment 1 (`1.1.0`) Normalized-Document Fields** (optional):
   - `publication_date` (`YYYY-MM-DD`): official gazette publication date (`date` remains the signature date).
   - `status`: `"in_force" | "revoked" | "unknown" | "not_yet_in_force"`.
   - `availability`: `"full_text" | "metadata_only"`.
   - `capture`: `{"sha256": "<64-hex>", "media_type": "<mime>", "role": "inventory|act_record|original_text|consolidated_text|amending_act", "retrieved_at": "<ISO-8601>"}`.
   - Article objects gain:
     - `versions[]`: list of `{"text": str, "effective_from": "YYYY-MM-DD", "effective_to": "YYYY-MM-DD" | null, "status": "in_force|superseded|revoked|not_yet_in_force|unknown", "amended_by": str | null, "evidence": "commencement_clause|publisher_note|publication"}`.
     - `editorial_notes[]`: list of publisher annotations (e.g., `"Redação dada pela Lei..."`, `"Entra em vigor em..."`), kept separate from operative `text`.
     - `history`: `"verified" | "unavailable"` (absent means `"unavailable"`).
   - Article `text` holds the operative wording on the fetch date only; struck-through wording belongs in `versions[]` and annotations in `editorial_notes[]`.

## 4. Store & Answer Interface (`store-and-answer-interface`)

Based on the S1 upstream audit (`docs/overlay/upstream-audit.md`):

### 4.1 Overlay Store & Coverage Accounting
- **Location**: `overlay/data/store/<source_id>.jsonl` (overridable via `JL_OVERLAY_STORE_DIR`).
- **Format**: UTF-8 JSON Lines (`.jsonl`), one `normalized-document` JSON object per line, deduplicated and keyed by `id` (incremental updates replace existing records with matching `id` when content changes).
- **Three-Bucket Run Report** (`1.1.0`): Every `ingest` run reports per source:
  - `inventory_count`, `full_text`, `metadata_only`, and `failed`, satisfying `inventory_count == full_text + metadata_only + failed`.
  - If an inventory fetch is incomplete or fails, the runner aborts before committing and preserves the previous store byte-identically.

### 4.2 Export Hook to Upstream Index
- Upstream `apps/lj-ingest/src/pipeline/legal_corpus.rs` (`lj-ingest load-legal-corpus`) ingests JSON files from `$LIBREJUSTICE_STATE_DIR/ingest/corpus/*.json` matching `CorpusDoc` + `LanguageTexts`.
- `overlay/loader/` (S7) exports normalized documents from the overlay store into `$LIBREJUSTICE_STATE_DIR/ingest/corpus/<sanitized_id>.json` with:
  - **Exclusion rule (`1.1.0`)**: Documents with `availability == "metadata_only"` MUST NOT be exported to `$LIBREJUSTICE_STATE_DIR/ingest/corpus/*.json` or indexed for answer retrieval.
  - `text_uid`: normalized document `id`
  - `source`: `source_id`
  - `jurisdiction`: `"BR"` (mapped to `lj_norm::jurisdictions`)
  - `title`: normalized document `title` (required by `CorpusDoc`)
  - `nature`: `doc_type`
  - `language`: `"pt"`
  - `articles`: mapped to `CorpusArticle` (`num`, `texte`, `title_path`), and when article `versions[]` are present, mapped to upstream `CorpusArticle.versions[]` (`date_debut` <- `effective_from`, `date_fin` <- `effective_to`, `status`, `texte` <- `text`).
  - Optional `CorpusDoc` metadata when available: `date_texte` (normalized `date`), `source_url` (normalized `source_url`), and `source_asof` (`YYYY-MM-DD` derived from `fetched_at`).
- Followed by `lj-ingest load-legal-corpus` and `lj-ingest embed-norms` when PostgreSQL is active.

### 4.3 `answer(question, *, jurisdiction=None, as_of=None)` & HTTP Endpoint (`E2E-6`, `E2E-8`)
- **Python / Evaluation Interface** (`overlay/loader/`):
  ```python
  def answer(question: str, *, jurisdiction: str | None = None, as_of: str | None = None) -> dict[str, Any]:
      ...
  ```
  `as_of` (`YYYY-MM-DD`, optional) defaults to today (or `JL_FIXED_NOW` date when set). Quotes MUST come from the article version in force at `as_of`.
  Must return a dict containing:
  - `text` (str): pt-BR plain-language answer (or refusal + referral for advice-seeking queries), always including `jl.disclaimer.*` text and temporal status qualifiers (`jl.temporal.*`) when a cited provision is superseded, not yet in force, or has `history: unavailable`.
  - `citations` (list[str]): list of canonical document `id` values (`urn:lex:...` or `urn:jl:...`) retrieved from the store/index.
  - `citation_details` (list[dict]): per-citation temporal metadata objects, each containing `doc_id`, `article`, `effective_from`, `effective_to`, `status`, and `history`.
  - `quotes` (list[str | dict]): verbatim excerpts (either `"..."` strings or `{"doc_id": ..., "quote": ...}`) traceable to the version in force at `as_of` in cited documents.
  - `disclaimer_included` (bool): `True` when disclaimer text is present.
  - `refusal` (bool): `True` when advice-seeking query triggered refusal + `jl.referral.*`.
  - `lang` (str): `"pt-BR"` (or `"pt"`).
- **Rust HTTP Endpoint** (`packages/lj-api/src/overlay_qa.rs`, wired in `packages/lj-api/src/routes.rs`):
  - `POST /api/overlay/answer` (and/or `POST /internal/answer`) accepting `{"question": "...", "jurisdiction": "...", "as_of": "YYYY-MM-DD"}` (with `as_of` optional) and returning HTTP 200 JSON `{text, citations, citation_details, quotes, lang, disclaimer_included, refusal}`.
  - Upstream `as_of` / `/{code}/{num}/{date}` routes (`packages/lj-api/src/routes.rs`) remain available for direct dated article retrieval.

### 4.4 Offline Captures & Dated Lookups (`1.1.0`)
- `overlay/fixtures/captures.yaml` records `sha256`, `media_type`, `role`, `url`, and `fetched_at` (plus `record_count` for `alesp_normas_excerpt.xml`) for every file under `overlay/fixtures/raw/`, verified offline by `overlay/contracts/tests/check_captures.py`.
- `overlay/fixtures/dated_lookups.yaml` conforms to `overlay/contracts/dated-lookups.schema.json` and defines ground-truth cases `DL-1`..`DL-7` reviewed directly against real captures (`reviewed: true`).

### 4.5 Makefile Runner Environment
- `overlay/Makefile` defines `UV_PY := uv run --python 3.12 --with pytest --with pyyaml --with jsonschema` and executes all targets with `cwd=overlay/`.
- Wave 2 Python modules (`ingest`, `loader`, `ci`, `eval`) executed via `make -C overlay <target>` run inside that isolated `uv` environment (`pytest`, `pyyaml`, `jsonschema`, and Python 3.12 stdlib such as `urllib.request`, `html.parser`, `xml.etree.ElementTree`, `zipfile`) unless `overlay/Makefile` is explicitly extended in a later PR; shell scripts (e.g., `ci/merge_dry_run.sh`) must resolve the git repository root since `make -C overlay` runs in `overlay/`.

## 5. Amendment-Window Policy

1. Base contracts (`1.0.0`) are extended additively to `schema_version: "1.1.0"` across `source-manifest.schema.json`, `normalized-document.schema.json`, `dated-lookups.schema.json`, and `sentinels.schema.json`. All `1.1.0` document and manifest fields are optional so `1.0.0` documents and manifests remain valid.
2. Until each source (`federal`, `sp_estadual`, `sp_municipal`, `cvm`) finishes its first real-data parse in S3–S6, schema amendments are **additive only** (optional fields or widened descriptions; no breaking renames, removals, or enum contractions).
3. Amendments must land via PR updating `overlay/contracts/` and `overlay/contracts/tests/test_contracts.py` with `make -C overlay test` passing.
