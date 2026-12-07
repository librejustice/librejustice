#!/usr/bin/env bash
# From the repository root: overlay/native/run.sh NEW_STATE <original.jsonl>... [increment.jsonl ...]
# Each run gets an independent database, network and reader. Record the printed resource names.
set -euo pipefail
state=${1:?supply a new directory for this generation}
shift
(( $# > 0 )) || { echo 'supply source JSONL files' >&2; exit 2; }
mkdir "$state"
state=$(cd "$state" && pwd -P)
repo=$(cd "$(dirname "$0")/../.." && pwd -P)
image=${JL_NATIVE_IMAGE:-jl-native-reader:local}
pg=${JL_NATIVE_PG_IMAGE:-jl-native-postgres:local}
[[ -n ${JL_NATIVE_IMAGE:-} ]] || docker build -f "$repo/overlay/native/Dockerfile" -t "$image" "$repo"
[[ -n ${JL_NATIVE_PG_IMAGE:-} ]] || docker build -f "$repo/infra/Dockerfile.pg" -t "$pg" "$repo"
mounts=()
inputs=()
for input in "$@"; do
    [[ -f "$input" ]] || { echo "missing input: $input" >&2; exit 1; }
    path="/inputs/${#inputs[@]}.jsonl"
    mounts+=(-v "$(cd "$(dirname "$input")" && pwd -P)/$(basename "$input"):$path:ro")
    inputs+=("$path")
done
docker run --rm "${mounts[@]}" -v "$state:/state" "$image" python -m overlay.native.export /state "${inputs[@]}" | tee "$state/inventory.json"
generation=jl-native-$(python3 -c 'import uuid; print(uuid.uuid4().hex[:16])')
db=$generation-db
api=$generation-api
echo "Docker network $generation, database $db, reader $api" | tee "$state/resources.txt"
docker network create --internal "$generation" >/dev/null
docker run -d --name "$db" --network "$generation" -e POSTGRES_HOST_AUTH_METHOD=trust "$pg" postgres \
    -c shared_preload_libraries=pg_search,vchord,pg_cron -c cron.database_name=postgres >/dev/null
for ((i=0; i<90; i++)); do
    docker exec "$db" pg_isready -h localhost -U postgres >/dev/null && break
    sleep 1
done
opts=(--network "$generation" -v "$state:/state:ro" -e LIBREJUSTICE_STATE_DIR=/state
      -e "LIBREJUSTICE_DB_URL=postgresql://postgres@$db/postgres")
docker run --rm "${opts[@]}" "$image" lj-ingest migrate
docker exec "$db" psql -U postgres -v ON_ERROR_STOP=1 -c \
    "INSERT INTO facet_value(uid,facet,label,sort) VALUES('geo:BR','geo','Brasil',0) ON CONFLICT(uid) DO NOTHING"
docker run --rm "${opts[@]}" "$image" lj-ingest load-legal-corpus
docker run --rm "${opts[@]}" "$image" lj-ingest precompute
docker run -d --name "$api" "${opts[@]}" -e LEPTOS_SITE_ADDR=0.0.0.0:3000 -e LEPTOS_OUTPUT_NAME=lj-web \
    -e LEPTOS_SITE_ROOT=/tmp/site -e LIBREJUSTICE_API_VERSION=native -e LIBREJUSTICE_EMBED_BACKEND=dummy \
    "$image" lj-server >/dev/null
python3 "$repo/overlay/native/verify.py" "$db" "$api" "$state" "$@" | tee "$state/verification.log"
