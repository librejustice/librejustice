# Brazilian native import

For an isolated candidate, run the following from the repository root. Docker and host Python 3.10+ are required. Supply a new output directory each time. Inputs are read-only normalized JSONL. Include the original files when adding disjoint increments to a clean build.

```sh
overlay/native/run.sh /tmp/native-state-01 \
  /tmp/jl-s6-evidence/acceptance/cvm.jsonl \
  /tmp/jl46/final-state/sp_estadual.jsonl \
  /tmp/jl-city-replay-final/sp_municipal.jsonl \
  /tmp/jl-federal-final/store/federal.jsonl
```

The command builds the binaries, creates a private PostgreSQL and API container, applies migrations, registers Brazil, loads the native corpus and precomputes the reader counts. It checks exported articles and complete bodies, native search index hashes and lexical hits, then reads every full document through the authenticated public API and runs a search for each source. Access the candidate inside its API container on port 3000. The generation's resource names are in `resources.txt`. Existing reader ports are untouched. For previously built images, set `JL_NATIVE_IMAGE` and `JL_NATIVE_PG_IMAGE`. JSONL with conflicting full observations for one ID requires reconciliation in the isolated single-snapshot build. Use the journaled service below for successive observations.

## Packaged deployment and incremental handoff

Build the Brazilian app image using the deployment's `overlay/docker/build` and `overlay/docker/compose.yml` instructions. The native cron image derives from that exact packaged revision. Apply the native override last.

```sh
compose() {
  docker compose --env-file .env -f infra/docker-compose.yml \
    -f overlay/docker/compose.yml -f overlay/native/compose.yml --profile staging "$@"
}
compose build app
compose build cron
compose run --rm cron python3 -m overlay.native.sync --setup
compose up -d cron
```

The publisher atomically replaces completed JSONL files under the read-only `/data/store` mount. To run immediately after publication, use `compose run --rm cron python3 -m overlay.native.sync`. Supercronic also checks at minute 17 of each hour alongside the original jobs. The command hashes the published files and detects replacements during a read. A PostgreSQL advisory lock serializes competing importers. Identical handoffs skip export and load. The cron container stages pending documents under `/var/lib/librejustice/ingest` and uses the configured native database URL.

The database retains the full normalized JSON of each distinct timestamped observation. An older capture or a metadata-only record cannot downgrade the current full text. Newer full observations replace the served document, including all its supplied dated versions. Conflicting payloads with the same observation timestamp abort the handoff. A retry replays pending documents if loading or precomputation failed. The native loader commits per document, so readers can see completed documents before the whole batch finishes. Use an isolated generation for an all-at-once release. Back up the PostgreSQL database to retain the observation journal and native corpus together.

Metadata-only inventory remains in the source stores. Native full-text search contains the supplied full documents. The native writer normalizes whitespace and characters. The isolated export and the cron observation journal retain the original body.

## Regression checks

Run `python3 -m pytest overlay/native/test_native.py` in the overlay test environment for export, duplicate, prose and metadata-promotion cases. To test journal recovery on a **disposable migrated database**, run `compose run --rm -e JL_NATIVE_DISPOSABLE_DB=1 cron python3 -m overlay.native.test_sync` with that database configured. The test inserts a unique fixture, interrupts the import after the native write, retries precomputation, then verifies the latest wording and both retained observations.
