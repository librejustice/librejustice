# Federal Source Parser (`overlay.ingest.parsers.federal`)

Ingests Brazilian federal enacted legislation (`jurisdiction: br.federal`, `schema_version: "1.1.0"`) for Justiça Livre by combining the bulk `danalec/legalize-br` metadata archive with official full-text enrichment and pre-1988 gap-fill from Senado Dados Abertos (`legis.senado.leg.br`) and Câmara dos Deputados (`www2.camara.leg.br/legin`).

## Data Sources & Licensing

- **Bulk Index (`danalec/legalize-br`)**:
  - Archive: `https://codeload.github.com/danalec/legalize-br/tar.gz/refs/heads/main`
  - Licence: `BSD-3-Clause` (repository metadata/structure); underlying Brazilian statutory text is in the public domain under Lei nº 9.610/1998, Art. 8º, IV.
  - Scope caveats: Contains ementa-only Markdown records (`availability: "metadata_only"`, `consolidated: false`) spanning 1988–2026 across Federal, Estadual, Municipal, and bill (`PL`/`PLP`/`PEC`/`MPV`/`PLV`) entries, and omits pre-1988 federal codes (e.g., CLT 1943, Código Penal 1940, CPP 1941, CTN 1966).
- **Official Enrichment & Pre-1988 Gap-Fill**:
  - **Senado Federal Dados Abertos**: `https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn=<urn>` + publication HTML (`https://legis.senado.leg.br/norma/<doc_id>/publicacao/<idBinario>`).
  - **Câmara dos Deputados (`legin`)**: `normaatualizada-pl.html` (consolidated) and `republicacao`/`norma-pl.html` (original/republished) HTML pages, including consolidated fallback for LGPD (`Lei 13.709/2018`) when Senado lacks `ATMV*` compilation.

## Filtering, Normalization & Amendment 1 Rules (`1.1.0`)

1. **Non-PL & Federal Filtering**:
   - Only `autoridade == "Federal"` records are emitted (quote-tolerant tarball pre-filter); `Estadual`, `Municipal`, `Distrital`, and missing-authority bill records are skipped.
   - Legislative bills (`rango` matching `PL`, `PLP`, `PEC`, `MPV`, `PDC`, `PLC`, `PDS`, `REQ`, `PLV`, hyphenated forms like `PL-1234`, multi-word forms like `Projeto de Lei` / `Proposta de Emenda à Constituição`, and `identificador` starting with `CAMARA-` unconditionally) emit zero documents.
2. **Canonical IDs & Article Extraction**:
   - Uses LexML URNs (`urn:lex:br:federal:<doc_type>:<yyyy-mm-dd>;<number>`) when present and valid against `overlay/contracts/interfaces.md`.
   - Extracts articles across Brazilian thousands separators (`Art. 1.000.` -> `"1000"`), ordinal-before-hyphen and double-hyphen suffixes (`Art. 3º-A` -> `"3-A"`, `Art. 359-M-A` -> `"359-M-A"`), missing `Art` dot (`Art 1.636.`), and articles lacking `º`/`.` before sentence start (`Art. 227 É dever...`, `Art. 169 Será...`) without false-splitting lowercase cross-references (`Art. 227 da Constituição`) or quoted amending paragraphs (`"Art. 15. ..."`).
   - Tracks structural `title_path` via rank-based stack popping (`PREÂMBULO` < `PARTE`/`LIVRO` < `TÍTULO` < `CAPÍTULO` < `SEÇÃO` < `SUBSEÇÃO` < `DISPOSIÇÕES`), preserving `PARTE > LIVRO` and `LIVRO > PARTE` orderings cleanly.
3. **`consolidated`, `availability`, `capture` & `versions[]` (No Fabrication)**:
   - `availability: "full_text"` on official parsed norms with extracted statutory body (`articles`); `availability: "metadata_only"` on ementa-only `legalize-br` records and XML-only records.
   - `capture`: `sha256` of exact raw input bytes, `media_type`, `role` (`act_record`, `consolidated_text`, `original_text`), and `retrieved_at` (honoring `JL_FIXED_NOW`).
   - `publication_date`: extracted from Senado `PUB` `<data>` or Câmara DOU publication lines when present.
   - `consolidated: true` ONLY when consolidated full text (`ATMVACD`, `ATMVA`, or Câmara `normaatualizada`) is parsed with real statutory body text.
   - **LGPD Commencement (`AC-3.4`)**: Explicit deferred commencement clauses (e.g., `Art. 65, I-A` added by `Lei 14.010/2020`) populate `versions[]` (`not_yet_in_force` until `2021-07-31`, `in_force` from `2021-08-01`, `evidence: "commencement_clause"`, `history: "verified"`) ONLY on the explicitly referenced articles (`52`, `53`, `54`). All other articles and documents lacking explicit commencement evidence carry `history: "unavailable"` (and dated lookups return `status: "unknown"`).

## Caching, Integrity & Entry Points

- Downloaded tarballs (`legalize-br-<sha256[:12]>.tar.gz`) and official XML/HTML responses are cached under `${JL_CACHE_DIR:-/tmp/jl_cache}/federal` (never inside the git repository).
- Incomplete HTTP reads (`http.client.IncompleteRead`), malformed XML/HTML, and truncated/corrupt tarballs are never cached and raise `IncompleteInventoryError` when inventory integrity fails.
- Exposed parser contract (`overlay/ingest/parsers/federal/__init__.py` & `parser.py`):
  - `parse(raw_input, manifest) -> Iterable[dict[str, Any]]`: handles local fixture paths (`.json`, `.md`, `.html`, `.tar.gz`), dicts/strings/bytes, and live tarball URLs with `core_set` official enrichment.
  - `parse_inventory(raw_input, manifest) -> InventoryResult`: returns `documents` and `failures` (`FailedRecord`) for three-bucket accounting (`inventory_count == full_text + metadata_only + failed`).
  - `count_inventory(raw_input, manifest) -> int | None` & `count_index(manifest) -> int | None`: exact non-PL Federal dataset counts.
  - `resolve_article_at(doc, article_num, as_of) -> dict[str, Any]`: resolves dated article text, status, history, and evidence at `as_of` (`YYYY-MM-DD`).

## Verify complete federal acquisition

Run `python -m overlay.ingest.core --source federal --store-dir /result` with
`JL_CACHE_DIR=/cache`. The federal manifest enables publisher lookup for every
archive entry. Records with an unresolved lookup retain their original metadata
and record the acquisition error. The federal report reports these separately.

With the original inventory snapshot, the acquired snapshot, and the populated
cache, rerun this reconciliation offline:

```sh
python -m overlay.ingest.parsers.federal.verify_acquisition \
  /baseline/federal.jsonl /result/federal.jsonl /cache/federal
```

The command checks every baseline ID and every acquired publication hash. Six
decrees in the December 2026 archive had a signature date that differed from
the Senate register. The acquired records carry the official URN and date,
the original `discovery.id` and capture, and the URL and SHA-256 of the
Senate number lookup that established the correction.

### Annex evidence

Run the following in the ingestion Docker image with Poppler and Portuguese
Tesseract. Each scan writes a new source store. Keep the shared archive on a
durable volume so retries can reuse the original bytes and verified transcriptions.

```sh
python -m overlay.ingest.parsers.federal.annexes /input /cache/federal /archive /initial
python -m overlay.ingest.parsers.federal.annex_sources /initial/reports/federal-annexes.jsonl /archive --retry
python -m overlay.ingest.parsers.federal.annexes /input /cache/federal /archive /result
python -m overlay.ingest.parsers.federal.collection /result /archive
```

Each receipt carries the parent publication digest, captured attachments and
any gaps. The separate 1988 collection index gives the printed heading, PDF
page range, verbatim Gazette pointer and captured section text where an exact
dated heading can be identified. Duplicate sections include rectifications.
A Gazette citation can locate a missing annex while the annex remains unresolved.
Unreviewed whole-page OCR stays in evidence because scanned issues can contain
neighbouring acts. The CPP forms have separately reviewed transcripts pinned
to both Senate images and the two-page Câmara PDF.
