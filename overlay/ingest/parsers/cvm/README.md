# CVM Source Parser (`overlay.ingest.parsers.cvm`)

source_choice: conteudo.cvm.gov.br/legislacao/ (CVM normative legislation portal with consolidated DOCX/HTML/PDF attachments; synthetic urn:jl:cvm IDs)

Ingests Brazilian Securities and Exchange Commission (CVM) normative acts (`jurisdiction: br.federal.cvm`, `schema_version: "1.1.0"`) — including Resoluções, Instruções, and Deliberações — for Justiça Livre.

## Data Source & Licensing

- **Official Source**: CVM Legislation Portal (`https://conteudo.cvm.gov.br/legislacao/`), covering category indexes (`resolucoes.html`, `instrucoes.html`, `deliberacoes.html`), individual act wrapper pages, and consolidated `.docx` / `.pdf` attachments (plus `https://dados.cvm.gov.br/` for open-data discovery).
- **Licence**: Public Domain — Brazilian federal administrative normative acts are excluded from copyright protection under Lei nº 9.610/1998, Art. 8º, IV (`licence_status: verified`).

## Normalization & Amendment 1 S6 Rules (`1.1.0`)

1. **Canonical Synthetic URNs**:
   - Emits IDs conforming to `urn:jl:cvm:<doc_type>:<yyyy-mm-dd>;<number>` (e.g., `urn:jl:cvm:resolucao:2022-07-13;160`, `urn:jl:cvm:instrucao:2003-12-29;400`), using `manifest["core_set"]` `(doc_type, number)` fallback when a minimal HTML page omits an explicit date.
2. **Document Status (`in_force` / `revoked` / `unknown`)**:
   - Detects document-level passive/self-revocation markers (`(Revogada)`, `(Revogado)`, `Revogada pela ...`, `Revogado pelo ...`, `Norma revogada`, `Situação: Revogada`) -> `status: "revoked"`.
   - Marks explicitly ambiguous status notes (`Situação: indeterminada`, `em revisão`) as `status: "unknown"`.
   - Does **not** misclassify active acts that revoke *other* instruments (`"e revoga as Instruções..."`) or contain sub-provision `"REVOGADO"` markers as `revoked`.
3. **Capture Hashes, `availability` & Bucket Accounting**:
   - Every emitted document includes a deterministic `capture` block (`capture.sha256`, `media_type`, `role`, `retrieved_at`) so re-ingests with unchanged bytes remain idempotent.
   - Acts with extracted statutory articles emit `availability: "full_text"`; wrapper-only HTML pages or unextractable binary PDFs emit `availability: "metadata_only"`, `consolidated: false`, and `articles: []` without fabricating text.
   - Truncated/corrupt/empty inventories and failed index/pagination fetches raise `IncompleteInventoryError` (converted to `ValueError` in `count_index`), preserving prior store bytes. Per-act fetch/parse failures after a valid index are recorded as `FailedRecord` entries in `InventoryResult.failures` so `full_text + metadata_only + failed == inventory_count`.
4. **Article History (`history: "unavailable"`, No `versions[]`)**:
   - Per Amendment 1 S6, every CVM article carries `history: "unavailable"` and omits `versions[]` rather than fabricating version histories. `resolve_article_at(doc, article_num, as_of)` validates `as_of` (`YYYY-MM-DD`) and returns `history: "unavailable"`, `status: "unknown"`, `evidence: null`.
   - Table of Contents (`SUMÁRIO`) page-number lines are filtered out before tracking `ANEXO` / `CAPÍTULO` / `Seção` / `Subseção` `title_path` hierarchies, and duplicate article numbers across distinct annexes are preserved.
