# Federal Source Parser (`overlay.ingest.parsers.federal`)

Ingests Brazilian federal enacted legislation (`jurisdiction: br.federal`) for Justiça Livre by combining the bulk `danalec/legalize-br` metadata archive with official full-text enrichment and pre-1988 gap-fill from Senado Dados Abertos (`legis.senado.leg.br`) and Câmara dos Deputados (`www2.camara.leg.br/legin`).

## Data Sources & Licensing

- **Bulk Index (`danalec/legalize-br`)**:
  - Archive: `https://codeload.github.com/danalec/legalize-br/tar.gz/refs/heads/main`
  - Licence: `BSD-3-Clause` (repository metadata/structure); underlying Brazilian statutory text is in the public domain under Lei nº 9.610/1998, Art. 8º, IV.
  - Scope caveats: Contains ementa-only Markdown records (`consolidated: false`) spanning 1988–2026 across Federal, Estadual, Municipal, and bill (`PL`/`PLP`/`PEC`/`MPV`) entries, and omits pre-1988 federal codes (e.g., CLT 1943, Código Penal 1940, CPP 1941, CTN 1966).
- **Official Enrichment & Pre-1988 Gap-Fill**:
  - **Senado Federal Dados Abertos**: `https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn=<urn>` + publication HTML (`https://legis.senado.leg.br/norma/<doc_id>/publicacao/<idBinario>`).
  - **Câmara dos Deputados (`legin`)**: `normaatualizada-pl.html` (consolidated) and `norma-pl.html` (original) HTML pages.

## Filtering & Normalization Rules

1. **Non-PL & Federal Filtering**:
   - Only `autoridade == "Federal"` records are emitted; `Estadual`, `Municipal`, `Distrital`, and missing-authority bill records are skipped.
   - Legislative bills (`rango` in `PL`, `PLP`, `PEC`, `MPV`, `PDC`, `PLC`, `PDS`, `REQ`, or comma-joined `PL ...` combinations, and `identificador` starting with `CAMARA-` when `rango` is a bill) emit zero documents.
2. **Canonical IDs**:
   - Uses LexML URNs (`urn:lex:br:federal:<doc_type>:<yyyy-mm-dd>;<number>`) when present and valid against `overlay/contracts/interfaces.md`.
   - Falls back to a deterministic `urn:lex:br:federal:...` or synthetic `urn:jl:federal:<doc_type>:<yyyy-mm-dd>;<number>` only when a valid LexML URN is absent.
3. **`consolidated` & `status` Derivation (No Fabrication)**:
   - `consolidated: true` ONLY when consolidated full text (`ATMVACD`, `ATMVA`, or Câmara `normaatualizada`) is parsed with real statutory body text.
   - `consolidated: false` for ementa-only `legalize-br` records and for original-publication-only (`PUB`/`REP`/`norma-pl`) full text.
   - `status`: `"in_force"` when `estado` is `vigente` or Senado XML shows active norm without whole-norm revocation; `"revoked"` when `estado` indicates revocation (`revogad*`) or Senado `<vides>` / `<observacao>` indicates whole-norm revocation (`Revogação ... da Norma no Todo`); `"unknown"` when status cannot be determined.

## Caching & Entry Points

- Downloaded tarballs and official XML/HTML responses are cached under `${JL_CACHE_DIR:-/tmp/jl_cache}/federal` (never inside the git repository).
- Exposed parser contract (`overlay/ingest/parsers/federal/__init__.py` & `parser.py`):
  - `parse(raw_input, manifest) -> Iterable[dict[str, Any]]`: handles local fixture paths (`.json`, `.md`, `.tar.gz`), dicts/strings/bytes, and live tarball URLs with `core_set` official enrichment.
  - `count_index(manifest) -> int | None`: returns the exact non-PL Federal dataset count (cached archive count + gap-filled `core_set` norms) for `coverage_ratio` reporting.
