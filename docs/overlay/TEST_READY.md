# Justiça Livre overlay verification

Run these checks from a clean clone of the **top PR** in [stack 24](https://github.com/arthrod/librejustice/stack/24). The fork’s default branch and the original handoff branch predate the implementation.

[Acceptance results for the 71 plan criteria](feature_list.json)

## Offline replay

Fetch the upstream comparison ref and build the test image while networking is available. The image contains the pinned parser dependencies, Rust toolchain, rustfmt and actionlint.

```sh
git fetch https://github.com/librejustice/librejustice.git main:refs/remotes/upstream/main
docker build -t jl-overlay-ci overlay/ci
docker run --rm --network none -v "$PWD:/repo" -w /repo \
  -e PYTHONPATH=/repo -e JL_FIXED_NOW=2026-12-02T00:00:00Z \
  -e JL_OVERLAY_STORE_DIR=/tmp/jl-store -e LIBREJUSTICE_STATE_DIR=/tmp/jl-state \
  jl-overlay-ci bash -euc '
    git config --global --add safe.directory /repo
    actionlint .github/workflows/ci.yml
    python overlay/ci/core_diff_guard.py
    make -C overlay test UV_PY=env
    python overlay/ci/prepare_eval_store.py "$JL_OVERLAY_STORE_DIR"
    python -c "from overlay.loader import export_corpus; export_corpus()"
    make -C overlay lint-i18n merge-dry-run citations eval UV_PY=env
    UV_PY=env python -m pytest -q overlay/tests/e2e mcp/test_lj_mcp.py
  '
```

The ancestry checks require Git history. For native dependencies and configuration, see [the loader integration notes](../../overlay/loader/UPSTREAM_PR.md).

## Release review

The automated benchmark checks the seven dated cases against captured evidence. Its partial-evidence LGPD case uses a separate store so the same question and date can be tested with two different evidence sets. The release decision stays with a Brazilian lawyer under the [release gate](../../overlay/eval/RELEASE_GATE.md).

## Dated HTTP replay

Use two provisioned local Docker API containers, each with its own PostgreSQL database, JSONL store and state directory. Populate the full store with `overlay/ci/prepare_eval_store.py`. For the partial store, serialize `overlay/eval/dl7_partial.json` as one line in `federal.jsonl`. For each deployment, export the corpus, run the native importer and start the overlay server on port 3000 following the [loader integration notes](../../overlay/loader/UPSTREAM_PR.md).

Export a read credential as `JL_HTTP_READ_KEY`. If the two databases use different keys, export the second as `JL_PARTIAL_HTTP_READ_KEY`. With the test image already built, run the following command from the checkout under review.

```sh
overlay/eval/check_http_dated.sh full-api-container partial-api-container
```

The verifier joins each API container’s network namespace and uses its loopback interface. It queries the answer route and authenticated native article route for all seven frozen cases. For DL-7 the native route must return HTTP 200 with unknown status, unavailable history, the requested date, the observation date and publisher URL. The note must identify the observed subject while the historical text and validity bounds are null and the version list is empty. The verifier also retrieves the observation on its capture day. Any discrepancy exits nonzero.
