#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(git rev-parse --show-toplevel)"
cd "$REPO_ROOT"

TEST_FILE="overlay/contracts/tests/test_contracts.py"
SCHEMAS=(
  "overlay/contracts/source-manifest.schema.json"
  "overlay/contracts/normalized-document.schema.json"
  "overlay/contracts/sentinels.schema.json"
  "overlay/contracts/dated-lookups.schema.json"
)

first_test_commit="$(git log --reverse --format=%H -- "$TEST_FILE" | sed -n '1p')"
if [[ -z "$first_test_commit" ]]; then
  echo "FAIL: $TEST_FILE has not been committed in git history." >&2
  exit 1
fi

test_ts="$(git show -s --format=%ct "$first_test_commit")"

for schema in "${SCHEMAS[@]}"; do
  first_schema_commit="$(git log --reverse --format=%H -- "$schema" | sed -n '1p')"
  if [[ -z "$first_schema_commit" ]]; then
    echo "FAIL: schema $schema has not been committed yet." >&2
    exit 1
  fi

  if [[ "$first_test_commit" == "$first_schema_commit" ]]; then
    echo "FAIL: $TEST_FILE and $schema were introduced in the same commit ($first_test_commit)." >&2
    exit 1
  fi

  if ! git merge-base --is-ancestor "$first_test_commit" "$first_schema_commit"; then
    echo "FAIL: first commit for $TEST_FILE ($first_test_commit) is not an ancestor of first commit for $schema ($first_schema_commit)." >&2
    exit 1
  fi

  schema_ts="$(git show -s --format=%ct "$first_schema_commit")"
  if [[ "$test_ts" -gt "$schema_ts" ]]; then
    echo "FAIL: $TEST_FILE commit timestamp ($test_ts) is newer than $schema ($schema_ts)." >&2
    exit 1
  fi

  echo "OK: $TEST_FILE ($first_test_commit) precedes $schema ($first_schema_commit)"
done

echo "PASS: test-first commit ordering verified for all contract schemas."
