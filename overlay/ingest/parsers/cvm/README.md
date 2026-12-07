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

## Default live ingest

Run `make -C overlay ingest SOURCE=cvm`. The target installs pypdf in its uv environment. The category landing pages highlight selected acts. The manifest queries the legislation search with all status filters and checks the number of distinct result rows against the published total for each category. A short result set fails discovery. Four workers fetch act records in inventory order.

Set `JL_CACHE_DIR` to a persistent directory to reuse complete wrappers and attachments for 24 hours. Search indexes are fetched anew on each run. The parser tries whole-act attachments, prioritizing consolidated text, then DOCX, HTML and PDF. It retains the wrapper's identity and status and hashes the bytes supplying the articles. An attachment with an explicit operative decision can supply full text with an empty article list. A wrapper without extractable statutory text goes in the metadata bucket. An attachment retrieval failure with no successful full-text alternative goes in the failed bucket. Legacy binary Word files and image-only scans have no text extractor in this parser.

### Publicações e anexos separados

Com Poppler instalado, os comandos abaixo arquivam os PDFs vinculados pela CVM e
auditam as publicações do inventário. O diretório de cache contém as páginas e
os arquivos primários já adquiridos. Use um diretório de saída para cada geração.

```sh
python -m overlay.ingest.parsers.cvm.archive_annexes "$INVENTARIO" "$CACHE" "$ANEXOS"
python -m overlay.ingest.parsers.cvm.annexes "$INVENTARIO" "$CACHE" "$SAIDA/reports/cvm-annexes.jsonl" --archive "$ANEXOS" --report-template "$RELATORIO_CVM"
```

Cada recibo identifica o ato e o arquivo primário pelo SHA-256. O manifesto dos
anexos guarda a página da CVM, o vínculo publicado, o PDF original e o hash do
texto extraído. Imagens, gráficos, notas e anexos ainda sem conciliação com
o texto apresentado pelo leitor ficam pendentes no relatório.
