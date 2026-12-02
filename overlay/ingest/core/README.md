# Shared Overlay Ingester (`overlay.ingest.core`)

Manifest-driven ingestion runner, schema/ID-grammar validator, JSONL store, licence gate, and coverage reporter for Justiça Livre legal corpus sources.

## Entry Points

Run with a manifest file path:

```bash
PYTHONPATH=. uv run --python 3.12 --with pytest --with pyyaml --with jsonschema \
  python -m overlay.ingest.core --manifest overlay/ingest/core/testdata/fixture_stub.yaml
```

Run by `source_id` (resolves `overlay/manifests/<source_id>.yaml`, as invoked by `make -C overlay ingest SOURCE=<id>`):

```bash
make -C overlay ingest SOURCE=federal
```

### CLI Flags

- `--manifest <path>`: Path to a YAML source manifest conforming to `overlay/contracts/source-manifest.schema.json`.
- `--source <source_id>`: Source identifier resolving `overlay/manifests/<source_id>.yaml` (mutually exclusive with `--manifest`).
- `--store-dir <path>`: Override store directory (falls back to `JL_OVERLAY_STORE_DIR`, then `overlay/data/store`).
- `--raw-input <path>`: Optional local raw input path passed directly to the resolved parser.

## Parser Resolution Convention

1. Validates `manifest["parser"]` against `^[a-z0-9_]+$`.
2. Imports `overlay.ingest.parsers.<name>` (or `overlay.ingest.parsers.<name>.parser`) and looks up `parse(raw_input, manifest)`.
3. For `fixture_stub`, falls back to `overlay.ingest.core.testdata.fixture_stub_parser`.
4. Unknown parsers fail immediately with a non-zero exit code and clear error message.

## Store Format

- **Location**: `<store_dir>/<source_id>.jsonl` (default `overlay/data/store/<source_id>.jsonl`, overridable via `JL_OVERLAY_STORE_DIR` or `--store-dir`).
- **Format**: UTF-8 JSON Lines, one validated `normalized-document` object per line, keyed by `id`.
- **Deduplication & Incremental Updates**:
  - Documents failing JSON Schema (`normalized-document.schema.json`) or strict `re.fullmatch` ID grammar (`lexml_urn_regex` / `synthetic_urn_regex`) are rejected and never written to the store.
  - Identical content (ignoring `fetched_at`) for an existing `id` is counted as `duplicate` without modifying the store.
  - Changed content for an existing `id` updates the stored record in place and increments `updated`.
- **Reports**: The latest JSON report is also written to `<store_dir>/reports/<source_id>.json`.

## Licence Gate

- `licence_status: restricted`: Refused immediately with exit code `2`; zero documents are written to the store.
- `licence_status: unverified`: Allowed with `licence_warning: true` in the JSON report and a warning logged to `stderr`.
- `licence_status: verified`: Allowed with `licence_warning: false`.

## JSON Report Schema

Printed to `stdout` on every run:

- `source_id` (str | null)
- `status` (`"ok"` | `"error"`)
- `total`, `valid`, `invalid`, `duplicate`, `new`, `updated` (int)
- `store_count` (int)
- `non_consolidated_count`, `non_consolidated` (int)
- `core_set_total`, `core_set_present` (int)
- `missing_core_set` (list[str])
- `core_set_coverage` (float)
- `index_count` (int | null)
- `coverage_ratio` (float | null)
- `invalid_ratio`, `invalid_ratio_threshold` (float)
- `licence_status` (str | null), `licence_warning` (bool)
- `errors` (list[str])
