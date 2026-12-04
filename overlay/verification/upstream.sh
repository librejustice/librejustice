#!/bin/sh
# Build the dependency image with docker build -f overlay/ci/Dockerfile -t jl-overlay-verification .
set -eu
cd "$(dirname "$0")/../.."
exec docker run --rm --network none --read-only --tmpfs /tmp \
  -v "$PWD/mcp:/repo/mcp:ro" -v "$PWD/packages:/repo/packages:ro" \
  -w /repo "${JL_VERIFY_IMAGE:-jl-overlay-verification}" \
  python -m pytest -p no:cacheprovider -q mcp
