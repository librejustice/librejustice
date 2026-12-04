# SP Municipal Source Parser (`overlay.ingest.parsers.sp_municipal`)

Ingests São Paulo municipal enacted legislation (`jurisdiction: br.sp.municipal.sao_paulo`, `schema_version: "1.1.0"`) for Justiça Livre from the official Prefeitura de São Paulo portal.

## Source Choice & Licensing

source_choice: Official Prefeitura de São Paulo Catálogo de Legislação Municipal (https://legislacao.prefeitura.sp.gov.br/) for both catalogue discovery and consolidated/detail HTML act texts; synthetic `urn:jl:sp_municipal:<doc_type>:<yyyy-mm-dd>;<number>` IDs are assigned per Amendment 1 due to partial LexML municipal coverage.

- **Portal**: Catálogo de Legislação Municipal — Prefeitura do Município de São Paulo / PRODAM (`https://legislacao.prefeitura.sp.gov.br/`).
- **Licence**: Public Domain (`Domínio Público`) — Brazilian municipal statutory and normative acts are excluded from copyright protection under Lei Federal nº 9.610/1998, Art. 8º, IV.
- **Discovery & Gap Coverage**: LexML (`https://www.lexml.gov.br/`) has partial coverage for São Paulo municipal acts and is listed only as a secondary discovery reference; authoritative text and metadata come from `legislacao.prefeitura.sp.gov.br`.

## Normalization, Struck-Through & Amendment 1 Rules (`1.1.0`)

1. **Canonical Synthetic IDs & Bill Filtering**:
   - Emits canonical synthetic URNs matching `urn:jl:sp_municipal:<doc_type>:<yyyy-mm-dd>;<number>` (e.g., `urn:jl:sp_municipal:lei_organica:1990-04-04;0`, `urn:jl:sp_municipal:lei:2002-07-17;13392`).
   - Legislative bills (`PL`, `PDL`, `PLO`, `PR`, `Projeto de Lei`, `Projeto de Decreto Legislativo`, `Projeto de Resolução`) are excluded and never emitted as enacted norms.
2. **HTML Parsing & Struck-Through / Editorial Note Separation**:
   - Extracts operative text from `<div class="col s12 customStyle">`, skipping table-of-contents `SUMÁRIO` headers and promulgation footers.
   - `<del>...</del>` struck-through segments (including inline `<del>` spans and adjacent split `<del>` tags) are stripped from operative `article["text"]` and preserved as historical `versions[]` when verified dates exist.
   - Trailing/chained parenthetical publisher annotations (e.g., `(Redação dada pela Lei nº 17.854/2022)`, `(Incluído pela ...)`, `(Entra em vigor em 1º de janeiro de 2023)`) are extracted into `article["editorial_notes"]` and stripped from operative `article["text"]`.
3. **Caput-Level Inciso Addressing & Dated Lookups**:
   - Caput-level Roman incisos (`"2, I"`, `"2, II"`, `"2, III"`) are indexed separately from caput `"2"` (while `§` sub-incisos such as `§ 4º, I` remain under `"2"`), ensuring exact dated lookups such as `DL-5` (`2022-12-31`, `superseded`, `R$ 897,50`) and `DL-6` (`2023-01-01`, `in_force`, `R$ 1.000,00`) on Lei nº 13.392/2002.
   - Unannotated articles without verified temporal evidence carry `history: "unavailable"` (with no `versions[]`) and resolve to `status: "unknown"`.
4. **Capture Integrity, Availability & Fail-Closed Inventory**:
   - Computes `capture.sha256` over the exact input bytes (`application/json` for capture envelopes like `sample.json`, `text/html` for consolidated/original/detail HTML), sets `availability: "full_text"` when statutory articles are extracted and `"metadata_only"` (`consolidated: false`, `role: "act_record"`) for detail-only metadata pages, and records `publication_date` (`Data de publicação`) distinct from signature `date` (`Data de assinatura`).
   - Raises `IncompleteInventoryError` on missing/truncated paginated catalogue pages, truncated/empty HTML, or corrupt JSON, while recording per-act fetch/parse failures in `InventoryResult.failures` (`FailedRecord`).

## Exposed Parser Contract

Both `overlay.ingest.parsers.sp_municipal` and `overlay.ingest.parsers.sp_municipal.parser` export:
- `parse(raw_input, manifest) -> Iterable[dict[str, Any]]`
- `parse_inventory(raw_input, manifest) -> InventoryResult`
- `count_inventory(raw_input, manifest) -> int | None`
- `count_index(manifest) -> int | None`
- `resolve_article_at(doc, article_num, as_of) -> dict[str, Any]`

The default refresh inventories the Prefeitura search results for the enacted act types in the manifest. It uses the portal’s 100-row page size and splits publication-date ranges when the portal caps a count at 10,000. A missing page, a repeated range, or a mismatch with the reported total fails the refresh. Records collected from search listings carry the listing’s SHA-256 and remain metadata-only. The core set and the dated-lookup act in `index_count_query.full_text_ids` are hydrated from official act pages, following the publisher’s consolidated edition when available. Set `index_count_query.fetch_all_acts` to true to retrieve the individual texts for the whole inventory.

### Acquire complete texts for a census

Use the JSONL written by the standard municipal ingest as the immutable inventory. The full-text command fetches the Prefeitura’s consolidated edition and then its original page. When neither supplies readable articles, it tries the Câmara’s original PDF archive. The same number can occur in more than one series. An original PDF must identify the expected type, number and signature date. Original editions carry unknown current status and unavailable version history. Portuguese OCR transcriptions identify their extraction method and retain the source PDF for review.

Build the acquisition image and mount a durable snapshot directory containing `inventory.jsonl`:

```sh
docker build -t jl-municipal-full overlay/ingest/parsers/sp_municipal
docker run --rm -v "$PWD:/repo:ro" -v "$SNAPSHOT:/data" -w /repo \
  -e PYTHONPATH=/repo jl-municipal-full python -m overlay.ingest.parsers.sp_municipal.acquire \
  --inventory /data/inventory.jsonl --state /data/acquisition \
  --output /data/full.jsonl --workers 4
```

Each completed or failed act is committed to SQLite immediately. Rerun the same command to resume pending IDs, or add `--retry-failed` to retry errors. `--limit N` attempts at most N IDs. A new inventory digest requires a separate snapshot directory. The output JSONL is replaced atomically only when every inventory ID has a validated full text. Interim runs return nonzero and preserve any earlier published corpus. At the end of each run `acquisition/failures.jsonl` lists unresolved IDs and reasons.

To inspect a running refresh, query `SELECT status, COUNT(*) FROM acts GROUP BY status` in `acquisition/state.sqlite` using a read-only SQLite connection. Raw HTML and PDF downloads are gzip-compressed under `acquisition/captures/<first two hex digits>/<sha256-of-source-URL>.gz`. The normalized record’s `capture.sha256` hashes the uncompressed publisher bytes.

For scanned originals whose embedded transcription is unusable, the worker queries the Câmara catalogue by act type, number and year. When the catalogue explicitly links the dated act to the same original PDF, a receipt is written to `<state>/facsimiles/<first two hex>/<SHA-256 of UTF-8 inventory ID>.json`. Its `capture_path` is relative to the state directory. Gzip-decompress that capture to serve the PDF with the receipt's MIME type and SHA-256. The receipt records all original pages even when transcription fails. The SQLite status counts normalized texts separately.

To retain linked publisher files, run `python -m overlay.ingest.parsers.sp_municipal.attachments --inventory /data/inventory.jsonl --state /data/acquisition` in the same Docker image. Provide a normalized full-text JSONL or a mixed inventory snapshot. The command examines HTML acts with an existing full-text capture, supports repeated `--act ID` filters, archives linked Prefeitura files plus the original Plano Diretor's signed maps and schedules from its download index, and records per-asset failures. Repeating the command retries unresolved acts. Inspect `<state>/attachments/<first two hex>/<SHA-256 of inventory ID>.json` for publisher URLs, MIME types, byte lengths, SHA-256 digests, and gzip archive paths. A receipt covers the links discovered by this resolver. Unlinked attachments and other third-party indexes require separate evidence.

To capture annexes as the resumable full-text worker advances, replace the inventory option with `--ledger /data/acquisition/state.sqlite --follow`. This reads completed rows using short SQLite transactions and finishes when no acts remain pending. Restarting it reuses completed annex receipts.

A Câmara PDF whose own heading matches the inventory act type, number and full date also receives a facsimile receipt (`identity_method=official_pdf_heading`). A reliable heading identifies the facsimile even if later pages or article markers cannot be transcribed. Catalogue-backed receipts use `identity_method=camara_catalogue` and include the separate catalogue capture.

When a text remains unresolved, the worker follows the Prefeitura act's published details link. Where the publisher lists a source reference, `<state>/locators/<first two hex>/<SHA-256 of inventory ID>.json` preserves its exact publication reference, dates, subject, original metadata URL and hashed HTML. A locator supports archival research and never increments facsimile or full-text coverage.

Portuguese OCR saves each completed page under `<state>/transcriptions`, keyed by the original PDF SHA-256 and the OCR recipe/engine version. An interrupted long scan resumes at the first missing page. OCR text is a machine transcription awaiting review and the original PDF is preserved.

Historical scans with large raster pages and an invisible PDF text layer are transcribed from the images using Portuguese OCR. The older scanner's hidden OCR may contain legible headings alongside corrupted statutory text. Visible publisher text layers and newly generated OCR carry separate provenance labels.

A normalized PDF act provides a one-based `source_page_range` with the first and last page of the selected text and the total pages in the preserved PDF. Several acts can share one printed page; the target's heading delimits its normalized text.

To make original scans available ahead of OCR, run `python -m overlay.ingest.parsers.sp_municipal.facsimiles --ledger /data/acquisition/state.sqlite --state /data/acquisition --workers 2`. This separate process reads pending and failed IDs in publication-date order and archives PDFs identified by the Câmara catalogue. It publishes the same per-act facsimile receipts and never changes text status. Use `--through-year YYYY` for a historical tranche, `--limit N` for a bounded run, and `--retry-unverified` after transient failures or matching improvements. Its separate `facsimile-jobs.sqlite` records each attempt, status and error. The exit status also reflects previously unverified IDs still in the selected scope, reported as `prior_unverified`.
