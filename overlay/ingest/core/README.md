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
- `--batch-size <int>`: Checkpoint batch size (number of inventory items per atomic checkpoint under `<store_dir>/.checkpoints/`, default `100`).
- `--resume`: Resume an interrupted run from the saved batch checkpoint after verifying manifest compatibility.

### Environment Variables

- `JL_OVERLAY_STORE_DIR`: Default store directory override when `--store-dir` is omitted.
- `JL_FIXED_NOW`: Fixed UTC ISO-8601 timestamp (e.g., `2026-12-02T00:00:00Z`) used by `now_iso_utc()` for deterministic `generated_at` report timestamps and default `fetched_at` values during offline runs.

## Parser Resolution Convention

1. Validates `manifest["parser"]` against `^[a-z0-9_]+$`.
2. Imports `overlay.ingest.parsers.<name>` (or `overlay.ingest.parsers.<name>.parser`) and looks up `parse_inventory(raw_input, manifest)` (optional, returning `InventoryResult(inventory_count, documents, failures)`) and `parse(raw_input, manifest)` (required).
3. For `fixture_stub`, falls back to `overlay.ingest.core.testdata.fixture_stub_parser`.
4. Unknown parsers fail immediately with a non-zero exit code and clear error message.

## Store Format, Accounting & Atomic Refresh

- **Location**: `<store_dir>/<source_id>.jsonl` (default `overlay/data/store/<source_id>.jsonl`, overridable via `JL_OVERLAY_STORE_DIR` or `--store-dir`).
- **Format**: UTF-8 JSON Lines, one validated `normalized-document` object per line, keyed and deterministically sorted by `id` (`sort_keys=True`).
- **Three-Bucket Accounting (`1.1.0`)**:
  - Every inventory record lands in exactly one bucket: `full_text`, `metadata_only` (when `availability == "metadata_only"` or `text` is empty/whitespace), or `failed` (schema/ID validation errors or parser-reported `FailedRecord` / `_ingest_status == "failed"` items).
  - Enforces `full_text + metadata_only + failed == inventory_count`; any mismatch fails the run with exit code `1`.
- **Atomic Refresh & Incomplete Inventory Abort**:
  - Parsers raise `IncompleteInventoryError` on truncated bulk archives/files or missing results pages.
  - `<store_dir>/<source_id>.jsonl` is atomically replaced (`tempfile` + `os.replace`) **only** when `exit_code == 0` (after parsing, bucket-sum validation, and `invalid_ratio_threshold` checks succeed). Failed refreshes leave any existing `.jsonl` store byte-identical.
- **Deduplication, Incremental Updates & Replay Equivalence**:
  - Documents failing JSON Schema (`normalized-document.schema.json`) or strict `re.fullmatch` ID grammar (`lexml_urn_regex` / `synthetic_urn_regex`) are rejected and never written to the store.
  - `content_digest` ignores fetch/run timestamps (`fetched_at` and `capture.retrieved_at`) while preserving `capture.sha256`, `media_type`, `role`, and `articles[].versions[]`. Identical content is counted as `duplicate` without modifying the store; changed content updates the record in place and increments `updated`.
  - Every `--batch-size` items, the runner writes a batch file with the new documents, failures, and errors. It then atomically replaces `<store_dir>/.checkpoints/<source_id>.checkpoint.json` with the counters, manifest digest, and a reference to that batch. Each batch references its predecessor. Replay follows only the committed chain, so a process interruption before replacement leaves the previous checkpoint usable.
  - Resume also accepts legacy single-file checkpoints and carries their contents into the first incremental commit. The optional `on_batch_commit(batch_num, state)` callback receives cumulative state after the checkpoint is visible. Successful ingestion publishes the live JSONL snapshot and clears the source's checkpoint files.
- **Reports**: The latest JSON report is also written to `<store_dir>/reports/<source_id>.json`.

## Licence Gate

- `licence_status: restricted`: Refused immediately with exit code `2`; zero documents are written to the store.
- `licence_status: unverified`: Allowed with `licence_warning: true` in the JSON report and a warning logged to `stderr`.
- `licence_status: verified`: Allowed with `licence_warning: false`.

## JSON Report Schema

Printed to `stdout` on every run:

- `source_id` (str | null)
- `status` (`"ok"` | `"error"`)
- `generated_at` (str, UTC ISO-8601; honors `JL_FIXED_NOW`)
- `total`, `valid`, `invalid`, `duplicate`, `new`, `updated` (int)
- `inventory_count`, `full_text`, `metadata_only`, `failed` (int)
- `failed_records` (list[dict], each with `id`, `error`, `source_url`)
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
