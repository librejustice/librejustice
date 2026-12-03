# Justiça Livre overlay verification

Run these checks from a clean clone of the **top PR** in [stack 24](https://github.com/arthrod/librejustice/stack/24). The fork’s default branch and the original handoff branch predate the implementation.

## Offline replay

Fetch the upstream comparison ref and build the test image while networking is available. The image contains the pinned parser dependencies and actionlint.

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
  '
```

For the full suite, run `python -m pytest -q overlay mcp/test_lj_mcp.py` in a container with the same Python dependencies, Git, make, actionlint and the pinned Rust toolchain including rustfmt. Set `PYTHONPATH` to the repository root. The ancestry checks require Git history. For native dependencies and configuration, see [the loader integration notes](../../overlay/loader/UPSTREAM_PR.md).

## Release review

The automated benchmark checks the seven dated cases against captured evidence. Its partial-evidence LGPD case uses a separate store so the same question and date can be tested with two different evidence sets. The release decision stays with a Brazilian lawyer under the [release gate](../../overlay/eval/RELEASE_GATE.md).
