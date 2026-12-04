# Acquire and update the Brazilian corpus

Use an immutable four-source census with its original `reports/` directory,
a previously accepted four-source store, and the city and state workers'
durable capture directories. The updater writes to a separate output directory.
Build the acquisition image from the repository:

```sh
docker build -t jl-corpus-update overlay/ingest/parsers/sp_estadual
```

The following shell function runs the CLI from the checkout. Set `BASELINE`,
`ACCEPTED`, `CITY`, `STATE`, `CACHE` and `OUTPUT` to local paths.
`CITY/inventory.jsonl` is the municipal JSONL used to initialize
`CITY/acquisition/state.sqlite`. `STATE/inventory/sp_estadual.jsonl` is the
frozen state census. `CACHE` is the standard ingestion cache with federal
and CVM publisher bytes. Mount the same Docker volume used by the live ALESP
worker so the CLI can read the ledger and WAL together.

```sh
mkdir -p "$OUTPUT"
corpus_update() {
  docker run --rm -v "$PWD:/repo:ro" -w /repo -e PYTHONPATH=/repo \
    -v "$BASELINE:/baseline:ro" -v "$ACCEPTED:/accepted:ro" \
    -v "$CITY:/city" -v "$STATE:/state" -v "$CACHE:/cache" \
    -v jl-alesp-ledger:/ledger -v "$OUTPUT:/output" -e JL_CACHE_DIR=/cache \
    jl-corpus-update python -m overlay.ingest.update "$@" \
    --baseline /baseline --accepted /accepted --city /city --state /state \
    --state-ledger /ledger/acquisition.sqlite --root /output
}
corpus_update snapshot
corpus_update update --source sp_municipal --workers 8 --limit 100
corpus_update update --source sp_estadual --retry --workers 6 --limit 100
```

`snapshot` performs no network requests. It reads a transactionally consistent
municipal checkpoint and a private SQLite backup of ALESP. For a deployment
with only the already materialized state JSONL, omit `--state-ledger` and supply
`STATE/current/sp_estadual.jsonl`. A fresh `update` starts all four source workers concurrently.
Repeated `--source` flags select workers. Resume uses their existing checkpoints.
`--limit` bounds newly attempted city/state acts. The attachment pass processes
already available bodies. `--retry` also makes previously failed primary text
fetches eligible for another attempt. Municipal annex capture and state archive
and transcription run through their respective parser modules. The state worker also
checks unresolved budget laws against the official Fazenda catalogue and retrieves
matching historical state gazette evidence for unresolved acts. A live state
ledger snapshot reuses `OUTPUT/.cache/alesp-normalized` across runs. The state
parser keys results by source bytes, ordered annex evidence and extraction version.
The snapshot records source-file capture and transcription counts in
`reports/sp_estadual-assets.json`.

Each snapshot has its own directory under `OUTPUT/snapshots`. Source reports
record exact distinct full-text and metadata counts, the raw publisher inventory,
the baseline and snapshot SHA-256, pending and failed acquisition states,
and municipal annex verification. Original facsimiles with pending OCR are
retained with their checksum and counted separately. `audit.json` reconciles
the acts against the original independent census. The four source JSONL files are the only root-level JSONL inputs for native indexing.
`reports/gaps.jsonl` lists missing
text or evidence. The `latest` symlink exposes the newest assembled store.
Only a run passing all four audits and worker checks advances `complete`.
Incomplete snapshots return exit status 1. Failed acquisition commands and
per-source step receipts remain under `OUTPUT/workers` for retry.


### Serving successive publications in Docker

Set `JL_STORE_PATH` to the absolute path of `OUTPUT` and `JL_CONTAINER_STORE`
to `/data/store/complete`. Recreate the app and cron services once with these
settings. Docker then mounts the publication directory and both services can
follow pointer changes inside it. The first complete generation must exist
before the app starts. For an explicitly partial local preview use
`/data/store/latest`. Native cron pins the selected generation while it imports
and checks the pointer again on the next invocation. Deployments with a fixed
JSONL directory can keep their existing `JL_STORE_PATH` setting.

CVM refreshes retain the raw publisher pages used for annex reconciliation in
`JL_CACHE_DIR/cvm`. When the environment has no cache directory configured,
the updater uses `workers/cvm/raw-cache/cvm` beneath its output directory.
Acquired annexes and their extracted text are in `workers/cvm/annex-archive`.
A publication may have a complete primary body and still have unresolved
annexes. See `reports/cvm-annexes.jsonl` for the act-specific evidence.
