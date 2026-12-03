# Brazilian Docker deployment

Run `overlay/docker/build` from the committed worktree. It builds the original Linux release and tags the upstream runtime by Git revision. The compiler receives JL_OVERLAY=1, and its upstream frontend cache lives under a separate Brazilian directory keyed by the pt-BR catalogue tree. Set the following in the shell on the Docker host.

```sh
export JL_BUILD_COMMIT=$(git rev-parse HEAD)
export JL_STORE_PATH=/absolute/path/to/published/store
compose() { docker compose --env-file .env -f infra/docker-compose.yml -f overlay/docker/compose.yml --profile staging "$@"; }
compose build app
compose run --rm cron lj-ingest migrate
compose up -d
```

Prepare the original PostgreSQL configuration, state directories, egress network, Caddy certificate and deployment environment as required by infra/docker-compose.yml. Select the original prod profile for the tunnel. The application and cron share the resulting image. The app reads JSONL from /data/store and writes its search snapshot to the dedicated named volume as UID 1000. Run `compose exec app check-runtime` to verify the mounted permissions. Each JSONL must be readable by UID 1000. Pass original JSONL files as optional positional arguments to copy them into the isolated test store. Run `overlay/docker/test-app` against a built revision for a fresh Docker project with its own PostgreSQL, unpublished ports and ephemeral state.

## Continuous native import (#109)

Use the cron service for the #109 entrypoint: it has the published store mounted read-only at /data/store, the original database URL, the overlay Python modules, lj-ingest, and the writable /var/lib/librejustice/ingest bind mount. Schedule the #109-owned export, native load and precompute command after a successful publisher handoff. That issue owns the entrypoint, retry semantics and schedule. The app's private SQLite snapshot is independent of the native import state.
