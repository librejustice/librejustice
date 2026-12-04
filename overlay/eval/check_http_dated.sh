#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 2 ]]; then
  echo "Usage: $0 FULL_API_CONTAINER PARTIAL_API_CONTAINER" >&2
  exit 2
fi
: "${JL_HTTP_READ_KEY:?Export a read key for the full native article endpoint}"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
run() {
  docker run --rm --network "container:$2" -v "$repo:/repo:ro" -w /repo \
    -e JL_HTTP_READ_KEY -e PYTHONPATH=/repo -e JL_FIXED_NOW=2026-12-02T00:00:00Z \
    "${JL_EVAL_IMAGE:-jl-overlay-ci}" python -m overlay.eval.run_http_dated --deployment "$1"
}
run full "$1"
JL_HTTP_READ_KEY="${JL_PARTIAL_HTTP_READ_KEY:-$JL_HTTP_READ_KEY}" run partial "$2"
