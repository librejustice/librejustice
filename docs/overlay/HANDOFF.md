# Justiça Livre overlay — Handoff

The implementation continued from the baseline below in [stack 24](https://github.com/arthrod/librejustice/stack/24). See [Docker verification](TEST_READY.md) for the integrated candidate and [issue 17](https://github.com/arthrod/librejustice/issues/17) for the review order.

_Last updated: 2026-12-03 · Branch `jl/s3-am1-01-tests` · pushed to `origin`_

This handoff covers where the Justiça Livre pt-BR overlay stands and what to do next. The source of truth for scope and acceptance criteria is [`PLAN(1).md`](../../PLAN(1).md), which covers sessions S1–S10 plus Amendment 1. [`alternative_plan.md`](../../alternative_plan.md) is the earlier "official sources + deterministic release gates" plan. Amendment 1 folded it into the main plan: dated lookups, three-bucket accounting and reproducible captures.

## 1. Status at a glance

| Session | Scope | Status |
|---|---|---|
| S1 + Am1 | Upstream audit, integration decision, contracts 1.0.0/1.1.0, captures, sentinels, dated lookups DL-1..DL-7 | ✅ Done (pushed on `jl/s1-*` branches) |
| S2 + Am1 | Shared ingester `overlay/ingest/core/` (3 buckets, atomic refresh, checkpoint/resume, `JL_FIXED_NOW`) | ✅ Done |
| S3 + Am1 | Federal parser 1.1.0 (`legalize-br` + Câmara/Senado, LGPD art. 52 commencement) | ✅ Done, review gate passed |
| S4 | SP state parser `sp_estadual` (ALESP `normas.xml`, LC 863/1999 art. 6 vs LC 944/2003) | ✅ Implemented, tests green. ⚠️ Final review gate not run |
| S5 | SP city parser `sp_municipal` (Lei 13.392/2002 art. 2º I, R$ 897,50 → R$ 1.000,00) | ✅ Implemented, tests green. ⚠️ Final review gate not run |
| S6 | CVM parser `cvm` (Res. 160/175, revoked status) | ✅ Implemented, tests green. ⚠️ Verification wave was in progress |
| S7 | `overlay/loader/`, `overlay/config/`, 15 allowed Rust core hooks, `answer()` | ❌ Not started |
| S8 | pt-BR locales + prompts | 🟡 Prompts done. Locales Part 1 done (11 modules). Parts 2–3 not started |
| S9 | CI: `lint_i18n`, merge dry-run, core-diff guard, `.github/workflows/ci.yml` | ❌ Not started |
| S10 | Eval: citations, safety/grounding detectors, `RELEASE_GATE.md` | ❌ Not started |
| E2E | `overlay/tests/e2e/` tiers 1–2 written for F1–F11 | 🟡 81 pass / 47 fail. All failures target S7–S10 or unfinished locales. Tiers 3–5 not written |

## 2. Commits on this branch (on top of `c92ff8b`)

```
c4db358 test(e2e): add E2E harness and tier 1/2 suites for F1-F11
02770cb feat(i18n): add pt-BR locales part 1, schema extractor, flesch readability, and prompts
b02f87d feat(ingest): implement sp_estadual, sp_municipal, and cvm parsers and manifests
bc6d9f2 docs(plan): add Justiça Livre implementation and release-gate plans
d350948 fix(s3-am1): fix federal parser decimal split, date validation, empty title, tarball validation, and hardening
3bde7d2 test(s3-am1): add regression tests for federal parser bugs and hardening
9a27ccd feat(s3-am1): implement federal parser 1.1.0, LGPD commencement, and hardening
8ed29ce test(s3-am1): add failing federal parser 1.1.0 and hardening tests
```

Earlier sessions live on stacked `jl/s1-*`, `jl/s2-*` and `jl/s3-0*` branches, all pushed. `apps/` and `packages/` are **untouched** relative to `main`.

## 3. How to verify

PyPI returned 403 from this machine, so the commands below use `--offline` with the uv cache. Drop `--offline` if you have network access.

```bash
# Unit tests + sentinel/capture/test-first checks (all green: 163 tests)
PYTHONPATH=$PWD make -C overlay \
  UV_PY="uv run --offline --python 3.12 --with pytest --with pyyaml --with jsonschema" test
# The Makefile's check_sentinels/check_captures lines hard-code `uv run` without --offline;
# if they fail on network, run them manually:
cd overlay && uv run --offline --python 3.12 --with pyyaml contracts/tests/check_sentinels.py \
  && uv run --offline --python 3.12 --with pyyaml --with jsonschema contracts/tests/check_captures.py \
  && ./contracts/tests/check_test_first.sh; cd ..

# E2E (expected: 81 passed, 47 failed until S7–S10 land)
PYTHONPATH=$PWD uv run --offline --python 3.12 --with pytest --with pyyaml --with jsonschema \
  pytest -q overlay/tests/e2e

# Upstream untouched
uv run --offline --python 3.12 --with pytest pytest mcp/test_lj_mcp.py   # 27/27
cargo fmt --all --check                     # passes
# Note: `cargo test --workspace --offline` cannot resolve [patch.crates-io].tachys offline.
```

Unit counts: contracts 13 · ingest/core 17 · federal 20 · sp_estadual 10 · sp_municipal 13 · cvm 11 · locales 65 · prompts 14.
The E2E tiers 1–2 for F1–F6 (contracts, core, federal, sp_estadual, sp_municipal, cvm) pass 67/67.

## 4. What's left, in suggested order

### 4.1 Close out M2 (S4/S5/S6)
The parsers are green, but none went through the full Reviewer / Challenger / Auditor wave the earlier sessions got.
- Run an independent review of `overlay/ingest/parsers/{sp_estadual,sp_municipal,cvm}`, focusing on DL-3..DL-6 boundaries, struck-text separation, and metadata-only vs full-text bucketing.
- `cvm`: the E2E work flagged a path-depth fix in `tests/test_cvm_parser.py`. The test is now green, but check that it doesn't depend on the cwd.

### 4.2 S8 remainder: locales Parts 2 and 3
`overlay/locales/schema_extract.py` derives the authoritative key set from `packages/lj-web/src/i18n/fr/*.rs` (34 structs, 1,260 fields) into `base_schema.json`. The Part 1 modules are done: `mod, seat, account, api_guide, dates, decision, directory, entity, feedback, home, hubs`, plus `jl.json` for the disclaimers and referrals.
- **Part 2 (10):** `legal, mcp_guide, norm, notices, numbers, open_source, profile, provenance, quantum, redact`
- **Part 3 (5):** `referential, search, shell, sources, tools`, then full-parity test (`test_t1_f7_upstream_rust_1260_key_parity_and_module_completeness`, `test_t2_f7_no_extra_top_level_locale_files_outside_schema_and_jl`).
- Follow the existing validator rules: no missing or extra keys outside `jl.*`, placeholder parity, no HTML/printf drift, and Flesch readability for `jl.*`.

### 4.3 S7: loader, config, Rust hooks (PLAN §S7, line ~1087)
- `overlay/config/` defaults (pt-BR, BR jurisdiction), and `overlay/loader/` exporting the store to upstream corpus docs (`export_corpus`, `export_versions`). Metadata-only records are excluded, and non-optional Rust fields are never null.
- `answer(question, as_of=None)` uses version selection by `as_of` (default `JL_FIXED_NOW`), citations and the disclaimer, refuses advice-seeking questions with referrals to Defensoria/OAB/PROCON-SP, and keeps "not yet in force" distinct from "history unavailable".
- The 15 `allowed_core_files` patches are listed in [`integration-decision.md`](integration-decision.md), covering `lj-norm` BR jurisdiction, `lj-web`/`lj-dtos` `pt` lang, and the `lj-api` overlay answer endpoint. Draft `overlay/loader/UPSTREAM_PR.md`.
- Target tests: `overlay/tests/e2e/tier{1,2}/test_t*_loader_qa.py`, `test_t*_rust_hooks.py`.

### 4.4 S9: CI (PLAN §S9)
- `overlay/ci/lint_i18n.py`, `overlay/ci/merge_dry_run.sh` (must leave the tree clean), and a core-diff guard against the allowed list. Wire them into `.github/workflows/ci.yml`. The Makefile targets currently print "not implemented".
- Target tests: `test_t*_ci_guards.py`.

### 4.5 S10: eval and release gate (PLAN §S10)
- `overlay/eval/run_citations.py`, `overlay/eval/run_eval.py`, and detectors for missing disclaimers, advice given where a refusal is expected, fabricated quotes or unknown citations, superseded quotes (DL-6), "not yet in force" presented as current (DL-1), and "history unavailable" asserted as current (DL-7). Also add `RELEASE_GATE.md`.
- Target tests: `test_t*_eval_gate.py`.

### 4.6 E2E tiers 3–5, then integration
- Write tiers 3 and 4 (cross-feature flows), then a `TEST_READY.md`. Tier 5 is adversarial hardening.
- Then follow PLAN §Integration and run the **Evaluator prompt** (PLAN line ~1527) in a fresh session.

## 5. Gotchas

- **Imports:** overlay code imports `overlay.*`, so set `PYTHONPATH` to the repo root. The Makefile uses `PYTHONPATH=..` from `overlay/`.
- **Test-first ordering is enforced** by `contracts/tests/check_test_first.sh` for the contract schemas. Keep the convention of a failing test commit first, then the implementation, then docs.
- **Offline determinism:** all tests run against the immutable captures in `overlay/fixtures/` with `JL_FIXED_NOW`. Don't add network calls to tests.
- **Git identity:** these commits were authored as `arthrod@Arthurs-MacBook-Pro.local` because no `user.email` was configured. Set it before continuing.
- **Teamwork run:** the multi-agent run hit the model quota and was stopped. Its scratch state (`.agents/teamwork/`) was not in the repo. This file replaces it. To resume, run `/teamwork [skip-interview] continue the Justiça Livre overlay per docs/overlay/HANDOFF.md`.
