# São Paulo State Source Parser (`overlay.ingest.parsers.sp_estadual`)

Ingests São Paulo state enacted legislation (`jurisdiction: br.sp.estadual`, `schema_version: "1.1.0"`) for Justiça Livre from ALESP Dados Abertos and ALESP legislative act pages.

## Data Sources & Licensing

source_choice: https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml (ALESP Dados Abertos inventory) and https://www.al.sp.gov.br/repositorio/legislacao/ (al.sp.gov.br act HTML)

- **Licence**: Public Domain — Brazilian official legislative texts are exempt from copyright under Federal Law nº 9.610/1998, Art. 8º, IV, and ALESP publishes `normas.xml` under its open-data portal (`Dados Abertos`).
- **Discovery Only (LexML)**: LexML (`https://www.lexml.gov.br/`) is used for discovery and URN resolution only; LexML-only records without an accompanying ALESP act HTML capture remain `availability: "metadata_only"` (`consolidated: false`) and are never promoted to `full_text`.

## Parsing & Temporal Rules (`1.1.0`)

1. **ALESP `normas.xml` Inventory**:
   - Enumerates `<norma>` entries exactly, distinguishing `<data>` (signature `date`) from `<dataDO>` (`publication_date`).
   - Preserves enacted laws whose `<propositura>` identifies an originating bill (e.g., `PL 829/2026` on Lei `18.516/2026`).
   - Raises `IncompleteInventoryError` on empty, malformed, truncated, or zero-record `<normas>` XML.
   - Records per-act HTTP fetch failures as `FailedRecord` entries in `InventoryResult.failures` for 3-bucket accounting (`full_text + metadata_only + failed == inventory_count`).
2. **ALESP / Fazenda HTML Normalization**:
   - Detects `consolidated: true` only when consolidation/compilation markers (`Última atualização:`, `Texto compilado`, `<s>`, `data-idAnotacao`, `(NR)`) are present alongside extracted statutory articles; original publications (`lc863_1999_original.html`) emit `consolidated: false` and `history: "unavailable"`.
   - Stops article extraction before appended `Retificação` notices and keeps quoted amending provisions (`"Artigo 5º..."`) inside the amending article.
   - Separates struck-through `<s>` text and `<em>` editorial notes from operative `article["text"]`.
3. **Temporal Resolution (`resolve_article_at`)**:
   - Applies inclusive *vacatio legis* day counting (LC 863/1999 Art. 5º § 1º): day 1 is the DOE `publication_date`, the final vacatio day is `pub + (N - 1) days`, and the effective date is `pub + N days`, verified against resolved amending-act HTML (e.g., LC 944/2003 DOE `2003-06-27` + 30 days -> `2003-07-27`).
   - Articles without verified commencement evidence retain `history: "unavailable"` without fabricated `versions[]`.

## Live pilot and inventory identities

The default manifest measures the complete XML index and selects six records for
official text retrieval, including the State Constitution and Leis 11.030,
10.177 and 6.374. It parses the amending act LC 944/2003 first so its
publication date and commencement clause are available when resolving LC 863/1999.
The XML record supplies each publication date. Each selected HTML page must
independently identify the same act and contain statutory articles.

ALESP's [norm-type table](https://www.al.sp.gov.br/norma-web-files/tipos-norma-DXJuy4sH.js)
identifies the types in the index. Multiple records can share the same type,
signature date and act number. The parser keeps those records distinct using
the official `idNorma` in a synthetic ID for each ambiguous record.
Set `JL_CACHE_DIR` to a persistent directory to replay the same XML and HTML
captures. Use a fresh cache directory to measure a new source snapshot.

## Full inventory acquisition

The public Baleg search endpoint publishes the official act URLs and resolves
numbering complements omitted from the XML. Start or resume an acquisition with
`python -m overlay.ingest.parsers.sp_estadual.acquire /persistent/alesp`.
The directory holds compressed listing pages, a SQLite checkpoint per inventory
ID, and compressed source responses addressed by SHA-256. The downloader checks
the reported total against distinct IDs, follows official record details when
the listing lacks a working URL, and keeps missing links separate from network
errors. Use `--retry-errors` to reattempt transient failures. Start a separate
directory when acquiring a newly published inventory snapshot.

A captured HTTP response still requires normalization and identity checks before
it counts as a full text.

For Docker Desktop, keep the live SQLite WAL ledger on a named Linux volume,
mount the archive directory separately, and set `JL_ALESP_DATABASE` to the
ledger path in every container. This keeps WAL locking on one filesystem.
Build the text image from this directory with
`docker build -t jl-alesp-text -f Dockerfile ../../..`. Run
`python -m overlay.ingest.parsers.sp_estadual.assets /persistent/alesp --follow`
alongside the downloader to archive linked annexes and transcribe scans.
Every accepted attachment retains its URL, digest, and extraction method.
Pages below the OCR threshold stay available as raw evidence for review.

Set `JL_ALESP_ACQUISITION_DIR=/persistent/alesp` on the normal
`python -m overlay.ingest.core --source sp_estadual` command to enrich XML
inventory records with captured, independently identified bodies. The explicit
`python -m overlay.ingest.parsers.sp_estadual.normalize ARCHIVE INVENTORY_JSONL OUTPUT_JSONL`
command atomically materializes the same enrichment outside the shared ingester.

To keep workers running across restarts, set `ALESP_ARCHIVE` to an absolute
persistent host directory, then use `docker compose -f compose.yaml up -d --build`
from this directory. The image contains its source. The ledger uses the named
volume `jl-alesp-ledger`. Separate services discover annex links, archive original attachments and transcribe them in Portuguese.
Another worker recovers otherwise unlinked budget laws from the official Finance
Secretariat catalog and verifies each statute's number and signature date.

Use `docker compose -f compose.yaml exec annexes python -m overlay.ingest.parsers.sp_estadual.status /data`
to read live counters. To export an act for offline inspection, run
`python -m overlay.ingest.parsers.sp_estadual.inspect_act /data ID_NORMA /data/exports/ID_NORMA`
in that container. Open the generated `index.html`. Its manifest lists every
source file in document order, including files whose transcription is pending.

Set `JL_ALESP_NORMALIZATION_CACHE` to an explicitly writable persistent directory
to reuse verified PDF and annex processing across exports. Cache keys include
the inventory record, original capture, ordered annex evidence and transcripts,
parser source, PDF extraction tools, and Portuguese OCR version. Snapshot
publication retains the previous complete JSONL until the new file is ready.

Numeric OCR must agree across two page-segmentation modes. Scans that need
review retain their original bytes plus the candidate text, word coordinates,
and confidence values when available. The offline reader labels these drafts
separately from searchable legal text.

A partial publication can set `JL_ALESP_DEFER_PDF_OCR=1` when materializing
a snapshot. PDFs with machine-readable text on every page and no raster
images still undergo identity validation. Documents needing raster OCR retain
their original file digest and `pdf_awaiting_transcription` status until a
regular normalization worker completes. The optional normalization cache can
be shared by both workers. Deferred outcomes are never cached.
