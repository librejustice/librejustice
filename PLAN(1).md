# Justiça Livre: pt-BR overlay for librejustice

Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.

Repository: `arthrod/librejustice`

## Brief

> # Justiça Livre: pt-BR overlay for librejustice
> 
> Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, São Paulo state law, São Paulo city law and CVM regulations. All changes live in locale files, config and an overlay directory with a per-source manifest ingester, so upstream syncs stay mechanical.
> 
> Repository: `arthrod/librejustice`
> 
> Sprint contracts: accepted by the owner in round 1 with 8 evaluator objection(s) open
> 
> ## Brief
> 
> > Adapt this repo to become Justica Livre para direito em língua portuguesa, but ensuring that the modifications can piggy back on any future improvements of the platform.
> 
> ## Decisions taken
> 
> - **A1 First slice is now pt-BR UI plus São Paulo (city, state), federal law and CVM regulations: what exactly counts as 'included' for each source?** → Full consolidated corpus for all four sources · score 0.40
> - **A2 How is 'piggy back on future upstream improvements' to be achieved: a long-lived fork, config/plugin layer, or contributing upstream?** → Isolate changes in locale files, config and an overlay directory; keep core untouched · score 0.70
> - **A3 How is correctness verified, given a Brazilian lawyer review alone cannot run unattended and can block launch?** → Automated checks first, lawyer sample after · score 0.72
> - **A4 Who are the end users: lay citizens, lawyers, or students, and does the product give legal information or advice?** → Target lay citizens with plain-language answers and clear disclaimers · score 0.65
> - **A5 Is the legal corpus a pluggable source module so new jurisdictions and regulators are added by the 'formula' without core edits?** → Per-source manifest plus shared ingester in the overlay · score 0.72
> - **D1 Reuse LexML-derived data instead of scraping Planalto from scratch** → Use the danalec/legalize-br dataset (federal laws as Markdown with YAML frontmatter) · score 0.70
> - **D2 Find existing feeds or APIs before writing parsers for ALESP, the city legislative database and CVM** → Check LexML coverage for SP state and city, and CVM open data or its normative-instruments pages, and feed these into the manifest · score 0.63
> - **D3 Reuse any i18n and config hooks already in librejustice** → Use the repo's existing locale and config mechanism, if present, for pt-BR strings, prompts and the overlay directory · score 0.80
> - **D4 Use standard tooling for the translation lint, upstream-merge dry run and citation-existence checks** → Use off-the-shelf i18n linting and git merge --no-commit dry runs in the CI the repo already uses, plus a small citation-resolution test against the LexML URN or corpus ID · score 0.75
> 
> ## Comments carried into the plan
> 
> - On the adversary stage: First version must have the law of Sao paulo city, state and federal, plus the regulations of cvm, so we can just expand using the formula.
> 
> ## Goals
> 
> - Provide a pt-BR UI, prompts and disclaimers aimed at lay citizens, with plain-language answers.
> - Ingest the full available corpus for four sources: federal, SP state (ALESP), SP city and CVM.
> - Make each source a manifest entry handled by one shared ingester, so new sources need no core edits.
> - Keep the upstream core untouched, or limited to small hook patches that can be sent upstream.
> - Run CI with translation lint, an upstream-merge dry run and a citation-existence test on a fixed pt-BR question set.
> 
> ## Out of scope
> 
> - Giving legal advice or representing users.
> - Jurisdictions beyond federal, SP state, SP city and CVM in this slice.
> - Rewriting upstream retrieval, model or UI core logic.
> - Lawyer review inside the unattended build. It happens as a sample review before public release.
> - Languages other than pt-BR.
> 
> ## Assumptions
> 
> - The librejustice structure, i18n, config and CI are unverified. S1 audits them, and later sessions follow its findings.
> - danalec/legalize-br (LexML-derived, BSD-3) is the federal base. Bills (PL) are filtered out.
> - LexML URNs are the canonical document ID. For sources without a URN, a stable synthetic ID uses the same scheme with a source prefix.
> - 'Full consolidated corpus' means the most consolidated text each source provides. Where only original text exists, it is flagged, not fabricated.
> - overlay/Makefile is the single command entry point. Each target delegates to a script owned by one session.
> - S2 and S3-S6 run in parallel against the S1 parser interface and fixtures. That is an honest split, because parsers and the runner meet only at that interface.
> - If upstream lacks i18n or config hooks, S7 adds a minimal core patch drafted as an upstream PR.
> 
> ## Shared contracts (freeze these first)
> 
> - **source-manifest**: One YAML file per source in overlay/manifests/<source_id>.yaml with source_id, url, format, parser, jurisdiction tag, update_cadence and licence_note. The schema is in overlay/contracts/.
> - **normalized-document**: JSON with id (LexML URN or synthetic), source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, source_url and fetched_at.
> - **parser-interface**: parse(raw_input, manifest) yields normalized-documents. It is registered by name in the manifest 'parser' field. The signature is fixed in overlay/contracts/.
> - **jurisdiction-tags**: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
> - **sentinel-fixtures**: overlay/fixtures/sentinels.yaml lists known norms per source (e.g. CF/1988, CDC Lei 8.078/1990, Constituição SP 1989, Lei Orgânica do Município de SP, Resolução CVM 160 and 175) with expected IDs, plus small raw samples per source.
> - **i18n-keys**: pt-BR locale keys mirror the upstream base locale key set found by the S1 audit. The disclaimer and referral keys are added under an overlay namespace.
> - **make-targets**: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each target calls a script owned by one session.
> - **pt-BR-question-set**: overlay/eval/questions.yaml holds fixed lay-citizen questions, each tagged with jurisdiction and expected citation IDs.
> 
> ## Execution waves
> 
> - Wave 1: S1 Audit and contracts
> - Wave 2 (run together): S2 Shared ingester · S3 Federal source · S4 SP state source · S5 SP city source · S6 CVM source · S7 Upstream hooks and overlay loader · S8 pt-BR locale, prompts and disclaimers · S9 CI and evaluation
> 
> ## S1 · Audit and contracts
> 
> Audit upstream hooks and freeze all shared schemas, fixtures and the Makefile skeleton.
> 
> - Branch: `plan/s1-contracts`
> - Worktree: `git worktree add ../wt-s1 -b plan/s1-contracts`
> - Owns: `overlay/contracts/`, `overlay/fixtures/`, `overlay/Makefile`, `docs/overlay/`
> - Depends on: nothing
> 
> Deliverables:
> 
> - overlay/contracts/: JSON Schemas for source-manifest, normalized-document and sentinels; parser-interface spec (signature parse(raw_input, manifest)); jurisdiction enum with exactly br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm
> - overlay/fixtures/sentinels.yaml with at least 3 entries per jurisdiction tag, each with expected ID
> - overlay/fixtures/raw/<source_id>/ small raw samples for federal, sp_estadual, sp_municipal, cvm, plus a fixture_stub source and a fixture containing PL bill records
> - overlay/Makefile with targets test, ingest, lint-i18n, merge-dry-run, citations, eval; test is real (schema tests), the others are stubs exiting non-zero with 'not implemented'
> - overlay/contracts/tests/: schema validation tests written first and seen failing
> - docs/overlay/upstream-audit.md with sections for i18n, config loading, prompt templates, CI system, test runner, plus a hook-points summary table listing exact core file paths and a storage/vector backend section
> 
> Tasks:
> 
> 1. Write failing schema-validation tests for the manifest, the normalized-document and sentinels.
> 2. Audit the repo's i18n, config loading, prompt templates, CI system and test runner. Write the findings to docs/overlay/upstream-audit.md.
> 3. Define the JSON schemas, the parser interface and the jurisdiction enum.
> 4. Add sentinels.yaml and small raw samples for all four sources.
> 5. Create the Makefile with all targets as stubs that exit non-zero with 'not implemented'.
> 
> Acceptance criteria:
> 
> - [ ] **AC-1.1** Schemas validate the fixtures and reject deliberately broken samples
>   - Check: `make -C overlay test`
>   - Passes when: exit 0; tests named test_manifest_valid, test_manifest_invalid_rejected, test_document_valid, test_document_invalid_rejected, test_sentinels_valid all pass; the git history or commit log shows these tests were added before the schemas
> - [ ] **AC-1.2** Audit covers required topics
>   - Check: `grep -c '^## ' docs/overlay/upstream-audit.md, and grep -iE '^## .*(i18n|config|prompt|CI|test)' docs/overlay/upstream-audit.md`
>   - Passes when: count >= 6 and each of the five named topics matches a heading; each section names at least one real file path that exists (checked by a script running test -e on backticked paths)
> - [ ] **AC-1.3** Every source has sentinels with raw samples
>   - Check: `python script in overlay/contracts/tests counting sentinel entries per jurisdiction tag and confirming each expected ID is valid for its scheme and each source has a raw sample file`
>   - Passes when: >= 3 entries for each of the 4 tags (CF/1988 and Lei 8.078/1990 for federal, Constituição SP 1989 for sp_estadual, Lei Orgânica do Município for sp_municipal, Resolução CVM 160 and 175 for cvm); every tag has a raw sample
> - [ ] **AC-1.4** Makefile stubs fail loudly and the contract is complete
>   - Check: `for t in lint-i18n merge-dry-run citations eval; do make -C overlay $t; done, and make -C overlay -n ingest SOURCE=x`
>   - Passes when: each stub exits non-zero and prints 'not implemented'; all 6 targets are present in the Makefile
> - [ ] **AC-1.5** S1 touched no files outside its owned paths
>   - Check: `git diff --name-only <base>..HEAD`
>   - Passes when: every path starts with overlay/contracts/, overlay/fixtures/, overlay/Makefile or docs/overlay/
> 
> Kickoff prompt:
> 
> ```xml
> <context>
> You are one of 9 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
> Repository: arthrod/librejustice
> What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, São Paulo state law, São Paulo city law and CVM regulations. All changes live in locale files, config and an overlay directory with a per-source manifest ingester, so upstream syncs stay mechanical.
> </context>
> 
> <session id="S1" branch="plan/s1-contracts">
> <goal>Audit upstream hooks and freeze all shared schemas, fixtures and the Makefile skeleton.</goal>
> <owns>
> - overlay/contracts/
> - overlay/fixtures/
> - overlay/Makefile
> - docs/overlay/
> </owns>
> <shared_contracts>
> - source-manifest: One YAML file per source in overlay/manifests/<source_id>.yaml with source_id, url, format, parser, jurisdiction tag, update_cadence and licence_note. The schema is in overlay/contracts/.
> - normalized-document: JSON with id (LexML URN or synthetic), source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, source_url and fetched_at.
> - parser-interface: parse(raw_input, manifest) yields normalized-documents. It is registered by name in the manifest 'parser' field. The signature is fixed in overlay/contracts/.
> - jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
> - sentinel-fixtures: overlay/fixtures/sentinels.yaml lists known norms per source (e.g. CF/1988, CDC Lei 8.078/1990, Constituição SP 1989, Lei Orgânica do Município de SP, Resolução CVM 160 and 175) with expected IDs, plus small raw samples per source.
> - i18n-keys: pt-BR locale keys mirror the upstream base locale key set found by the S1 audit. The disclaimer and referral keys are added under an overlay namespace.
> - make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each target calls a script owned by one session.
> - pt-BR-question-set: overlay/eval/questions.yaml holds fixed lay-citizen questions, each tagged with jurisdiction and expected citation IDs.
> </shared_contracts>
> <deliverables>
> - overlay/contracts/: JSON Schemas for source-manifest, normalized-document and sentinels; parser-interface spec (signature parse(raw_input, manifest)); jurisdiction enum with exactly br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm
> - overlay/fixtures/sentinels.yaml with at least 3 entries per jurisdiction tag, each with expected ID
> - overlay/fixtures/raw/<source_id>/ small raw samples for federal, sp_estadual, sp_municipal, cvm, plus a fixture_stub source and a fixture containing PL bill records
> - overlay/Makefile with targets test, ingest, lint-i18n, merge-dry-run, citations, eval; test is real (schema tests), the others are stubs exiting non-zero with 'not implemented'
> - overlay/contracts/tests/: schema validation tests written first and seen failing
> - docs/overlay/upstream-audit.md with sections for i18n, config loading, prompt templates, CI system, test runner, plus a hook-points summary table listing exact core file paths and a storage/vector backend section
> </deliverables>
> <tasks>
> 1. Write failing schema-validation tests for the manifest, the normalized-document and sentinels.
> 2. Audit the repo's i18n, config loading, prompt templates, CI system and test runner. Write the findings to docs/overlay/upstream-audit.md.
> 3. Define the JSON schemas, the parser interface and the jurisdiction enum.
> 4. Add sentinels.yaml and small raw samples for all four sources.
> 5. Create the Makefile with all targets as stubs that exit non-zero with 'not implemented'.
> </tasks>
> </session>
> 
> <boundaries>
> Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
> Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It happens as a sample review before public release.; Languages other than pt-BR..
> </boundaries>
> 
> <acceptance_criteria>
> - AC-1.1: Schemas validate the fixtures and reject deliberately broken samples | check: make -C overlay test | passes when: exit 0; tests named test_manifest_valid, test_manifest_invalid_rejected, test_document_valid, test_document_invalid_rejected, test_sentinels_valid all pass; the git history or commit log shows these tests were added before the schemas
> - AC-1.2: Audit covers required topics | check: grep -c '^## ' docs/overlay/upstream-audit.md, and grep -iE '^## .*(i18n|config|prompt|CI|test)' docs/overlay/upstream-audit.md | passes when: count >= 6 and each of the five named topics matches a heading; each section names at least one real file path that exists (checked by a script running test -e on backticked paths)
> - AC-1.3: Every source has sentinels with raw samples | check: python script in overlay/contracts/tests counting sentinel entries per jurisdiction tag and confirming each expected ID is valid for its scheme and each source has a raw sample file | passes when: >= 3 entries for each of the 4 tags (CF/1988 and Lei 8.078/1990 for federal, Constituição SP 1989 for sp_estadual, Lei Orgânica do Município for sp_municipal, Resolução CVM 160 and 175 for cvm); every tag has a raw sample
> - AC-1.4: Makefile stubs fail loudly and the contract is complete | check: for t in lint-i18n merge-dry-run citations eval; do make -C overlay $t; done, and make -C overlay -n ingest SOURCE=x | passes when: each stub exits non-zero and prints 'not implemented'; all 6 targets are present in the Makefile
> - AC-1.5: S1 touched no files outside its owned paths | check: git diff --name-only <base>..HEAD | passes when: every path starts with overlay/contracts/, overlay/fixtures/, overlay/Makefile or docs/overlay/
> </acceptance_criteria>
> 
> <working_method>
> 1. For each criterion, write the failing test or check first and confirm it fails (red).
> 2. Implement until each check passes (green).
> 3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
> 4. Commit on your branch with descriptive messages.
> </working_method>
> 
> <report>
> When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
> </report>
> ```
> 
> ## S2 · Shared ingester
> 
> Build the manifest-driven ingestion runner that loads manifests, calls parsers, validates and stores documents.
> 
> - Branch: `plan/s2-ingester`
> - Worktree: `git worktree add ../wt-s2 -b plan/s2-ingester`
> - Owns: `overlay/ingest/core/`
> - Depends on: S1
> 
> Deliverables:
> 
> - overlay/ingest/core/: manifest loader, parser registry resolving the manifest 'parser' name, schema validation against S1 schemas, dedupe by id, incremental update, run report (counts of total, valid, invalid, duplicate, new, updated) and exit-code logic using the manifest's invalid-ratio threshold
> - A fixture_stub parser and manifest, kept under overlay/ingest/core/testdata/ because S2 does not own overlay/manifests/
> - overlay/ingest/core/tests/ written first
> - The ingest script that the make 'ingest' target will call, with hand-off wiring documented in a README in overlay/ingest/core/
> 
> Tasks:
> 
> 1. Write failing tests for loading manifests, resolving parsers, rejecting invalid documents and incremental update.
> 2. Implement the runner with a parser registry, schema validation, dedupe by id and a run report.
> 3. Run with a stub parser against the S1 fixtures.
> 
> Acceptance criteria:
> 
> - [ ] **AC-2.1** Runner ingests the stub fixtures end to end
>   - Check: `python -m overlay.ingest.core --manifest overlay/ingest/core/testdata/fixture_stub.yaml (the same entry point the make target will call)`
>   - Passes when: exit 0; JSON report shows invalid=0, total>0, and a second run reports new=0 (idempotent)
> - [ ] **AC-2.2** Invalid documents are rejected and the threshold controls the exit code
>   - Check: `ingester test suite, cases test_invalid_doc_rejected, test_threshold_exceeded_exits_nonzero, test_threshold_not_exceeded_exits_zero`
>   - Passes when: all pass; the run with the invalid ratio above the threshold exits non-zero, and the invalid docs are not in the store
> - [ ] **AC-2.3** Parser registry and manifest errors are handled
>   - Check: `tests test_unknown_parser_errors, test_bad_manifest_errors, test_dedupe_by_id, test_incremental_update_changed_doc`
>   - Passes when: all pass; unknown parser and invalid manifest exit non-zero with a clear message; duplicates are stored once; a changed doc updates the existing record
> 
> Kickoff prompt:
> 
> ```xml
> <context>
> You are one of 9 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
> Repository: arthrod/librejustice
> What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, São Paulo state law, São Paulo city law and CVM regulations. All changes live in locale files, config and an overlay directory with a per-source manifest ingester, so upstream syncs stay mechanical.
> </context>
> 
> <session id="S2" branch="plan/s2-ingester">
> <goal>Build the manifest-driven ingestion runner that loads manifests, calls parsers, validates and stores documents.</goal>
> <owns>
> - overlay/ingest/core/
> </owns>
> <depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
> <shared_contracts>
> - source-manifest: One

## Decisions taken

- **A1 'Full consolidated corpus for all four sources' in the first slice is unbounded and has no measurable completion test** → Full per-source coverage of a defined core set, with a coverage report · score 0.73
- **A2 Wave 2 'honest split' hides coupling: S3-S6 parsers depend on real source formats that S1's small fixtures cannot represent, and S7/S8 depend on the S1 audit** → Allow a controlled schema revision window after the first real-data parse per source · score 0.73
- **A3 The quality bar is mostly existence checks: a citation-existence test cannot show that answers are right, and the lay-citizen safety is unmeasured** → Add automated checks for disclaimer presence, refusal on advice requests, and quote-grounding of cited text, with a documented release gate on the lawyer sample · score 0.77
- **A4 'Keep core untouched' conflicts with unverified hooks, and the fallback (S7 core patch) makes S7 and S8 uncertain scope** → Make the S1 audit a go/no-go gate that fixes the integration approach (hook, patch, or a small fork) before wave 2 starts · score 0.78
- **A5 Several acceptance checks are internally inconsistent or unverifiable by script** → Tighten the contracts now: add the invalid_ratio_threshold field, define the synthetic ID grammar, and replace the history check with a scripted git-log order check · score 0.78
- **A6 How is legal currency and licence handled: consolidated text, revoked norms, and the terms of each source?** → Add status (in force/revoked) and a licence check to the manifest and the document schema now · score 0.73
- **D1 danalec/legalize-br dataset as the federal base** → Use danalec/legalize-br via the federal parser · score 0.74
- **D2 LexML catalogue coverage for ALESP and municipal legislation** → Ingest SP state law through LexML SRU · score 0.66 (superseded by Amendment 1: ALESP is the text and inventory source, LexML is discovery only)
- **D3 CVM open data or normative-instruments pages versus a custom scraper** → Use CVM's own normative pages or open-data portal · score 0.58
- **D4 Reuse upstream locale, config and CI mechanisms** → Use the repo's existing locale and config files, if the S1 audit finds them · score 0.82
- **D5 Off-the-shelf validation and test tooling** → Use jsonschema or pydantic, pytest, and git merge --no-commit in the existing CI · score 0.81

## Goals

- Provide a pt-BR UI, prompts and disclaimers for lay citizens, with plain-language answers and referrals instead of advice.
- Ship all four sources at launch (federal, SP state, SP city, CVM), each with a defined core set at 100% coverage and a coverage report against the source index.
- Make each source one manifest entry handled by one shared ingester, so new sources need no core edits.
- Keep upstream core untouched, or limited to the small hook patches chosen at the S1 gate and drafted as upstream PRs.
- Run CI with i18n lint, an upstream-merge dry run, a core-diff guard, citation existence, quote-grounding, disclaimer presence and advice-refusal checks.
- Make the post-build lawyer sample review a documented, blocking release gate.
- Answer with the wording in force on the date asked about, and say so when a provision is not yet in force or its history is unknown (Amendment 1).
- Account for every record in each source inventory as full text, metadata only or failed (Amendment 1).

## Out of scope

- Giving legal advice or representing users.
- Jurisdictions beyond federal, SP state, SP city and CVM in this slice.
- Rewriting upstream retrieval, model or UI core logic.
- Lawyer review inside the unattended build. It runs as a blocking pre-release gate.
- Languages other than pt-BR.
- Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later.

## Assumptions

- The upstream stack, i18n, config, storage and CI are unverified. S1 audits them and records a go/no-go integration decision (hook, patch or small fork) before wave 2 starts.
- Tooling follows the repo's stack per the S1 audit. If the repo uses Python, that means jsonschema or pydantic, pytest, and git merge --no-commit.
- danalec/legalize-br (BSD-3, 1988 onward, includes PL records) is the federal base. PLs are filtered out. Pre-1988 core norms such as the CLT and the Código Penal are gap-filled from LexML.
- SP state is ingested from ALESP (normas.xml inventory plus act pages), and SP city from the Catálogo de Legislação Municipal; LexML supplies URNs only (Amendment 1). The CVM feed is unconfirmed, and S6 verifies it first and records the source chosen.
- LexML URNs are the canonical IDs. Sources without a URN use the synthetic grammar defined in the contracts.
- 'Full consolidated corpus' means the most consolidated text each source offers. Where only original text exists, the document is marked consolidated:false, never fabricated.
- Contracts carry a schema_version. During the revision window (until each source's first real-data parse), changes are additive only and land solely through PRs to the S1 branch, which stays open for them.
- Parsers are resolved by naming convention, overlay/ingest/parsers/<name>/ exposing parse(), so the S2 registry needs no edits per source.
- S2-S10 run in parallel because they meet only at the frozen contracts, the fixtures and the Makefile delegation paths. The coupling to real data is handled by S1 fetching real samples and by the amendment window.
- Exact numeric thresholds marked 'initial' are starting values and may be tuned only through a PR to the S1 branch.

## Shared contracts (freeze these first)

- **source-manifest**: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- **normalized-document**: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- **id-grammar**: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- **parser-interface**: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- **jurisdiction-tags**: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- **sentinel-fixtures**: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- **store-and-answer-interface**: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- **i18n-keys**: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- **make-targets**: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- **pt-BR-question-set**: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
- **amendment-1 (schema_version 1.1.0)**: optional fields for article versions, publication date, availability, capture hashes, manifest text_source and inventory_scope, the as_of argument and overlay/fixtures/dated_lookups.yaml. The full list is in the Amendment 1 section.

## Execution waves

- Wave 1: S1 Audit, gate and contracts
- Wave 2 (run together): S2 Shared ingester · S3 Federal source · S4 SP state source · S5 SP city source · S6 CVM source · S7 Upstream hooks and overlay loader · S8 pt-BR locale, prompts and disclaimers · S9 CI and upstream-sync checks · S10 Evaluation, safety checks and release gate

## Amendment 1 · Legal time, official sources, coverage accounting and reproducible captures

Added 2026-12-02, after comparing this plan with `alternative_plan.md`. It changes no decision about the overlay approach. It adds contracts (schema_version 1.1.0, additive only) and acceptance criteria. Where a session's original text conflicts with this amendment, the amendment wins.

### Why

- **Wrong-date answers passed every check.** A quote can be verbatim from the cited text and still be superseded wording, or a provision that is published but not yet in force. Citation existence and quote-grounding do not catch this. For lay citizens it is the most harmful failure.
- **LexML is metadata, not text.** The S1 `sp_estadual` sample is a LexML search result whose text lives at `al.sp.gov.br` (its `secondary_url`). LexML stays in the plan for URNs and discovery only.
- **A coverage ratio hides what is missing.** A ratio of 0.95 does not say which records are absent or why.
- **One sample with a URL and date is not replayable.** Without a content hash, a changed government page silently changes test results.

### Evidence checked on 2026-12-02

| Claim | Result | Source |
| --- | --- | --- |
| Upstream ingests dated article versions | Confirmed. `CorpusArticle.versions[]` carries `date_debut`, `date_fin`, `status`, `texte`; `effect_date` covers single-version articles | `apps/lj-ingest/src/pipeline/legal_corpus.rs` |
| Upstream serves law at a date | Confirmed. `as_of` query parameter and `/{code}/{num}/{date}` routes exist | `packages/lj-api/src/routes.rs` |
| ALESP bulk inventory is live | Confirmed. HTTP 200, `application/xml`, about 113 MB. Records carry `idNorma`, `numero`, `data`, `dataDO` (gazette date), `situacao`, `urlFicha`. No act text | `https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml` |
| LGPD arts. 52-54 in force on 2021-08-01 | Confirmed, art. 65, I-A, added by Lei 14.010/2020 | Câmara updated text |
| LC SP 944/2003 dates | Confirmed. Signed 2003-06-26, DOE 2003-06-27, in force "após decorridos 30 dias de sua publicação oficial" | `legislacao.fazenda.sp.gov.br/Paginas/lcom944.aspx` |
| LC SP 863/1999 art. 6º after LC 944 | Confirmed, including the parágrafo único | same page, and the ALESP versioned text |
| Lei SP 13.392/2002 art. 2º, I is R$ 1.000,00 from 2023-01-01 | Confirmed, wording from Lei 17.854/2022 | Prefeitura consolidated text |
| Earlier amount R$ 897,50 (Lei 17.848/2022) | **Not confirmed.** The value comes from `alternative_plan.md` | S1 must read it from the capture |
| LC SP 863/1999 art. 6º wording before LC 944 | **Not confirmed** | S1 must capture the original publication |

Because upstream already stores versions and answers at a date, this amendment is expected to add **zero files** to `allowed_core_files`. If S7 finds otherwise, it stops and reports before editing core.

The date 2003-07-27 for LC 944 assumes the counting rule that includes the publication day and the last day, with commencement on the following day (LC 95/1998 art. 8º §1º). 2003-06-27 is day 1, 2003-07-26 is day 30. The lawyer sample in the release gate must confirm this fixture.

### Decisions changed

- **D2 is superseded.** SP state text and inventory come from ALESP: `normas.xml` for the inventory and the `al.sp.gov.br` act pages for text. LexML supplies the URN where one exists. A record known only from LexML is `metadata_only`.
- **SP city source is fixed** as the Catálogo de Legislação Municipal (`legislacao.prefeitura.sp.gov.br`), which the S1 sample already uses.
- **D1 stands.** legalize-br remains the federal bulk base. The Câmara's Legislação Informatizada is the source of record for the federal dated fixture and for any commencement evidence.
- **Version history is bounded.** A parser records versions only where the publisher exposes them (a redaction note, a commencement note, struck-through text) or where a commencement clause is parsed for a fixture. Everything else is `history: unavailable`. Reconstructing amendment chains across the corpus is out of scope.

### Not adopted from the alternative

Per-module gates for all 39 workspace members, the Cabo Verde pilot, PNCP procurement, IBGE territorial tables, and direct edits to `lj-sources`, `lj-parse` or `lj-store`.

### Contract additions (schema_version 1.1.0)

Every field below is optional, so 1.0.0 documents stay valid.

- **normalized-document**
  - `publication_date`: official gazette date. The existing `date` remains the signature date.
  - `status` gains the value `not_yet_in_force`.
  - `availability`: `full_text` or `metadata_only`.
  - `capture`: `sha256` of the raw bytes, `media_type`, `role` (`inventory`, `act_record`, `original_text`, `consolidated_text`, `amending_act`) and `retrieved_at`.
  - Article objects gain `versions[]`, `editorial_notes[]` and `history` (`verified` or `unavailable`; absent means `unavailable`).
  - Each version has `text`, `effective_from`, `effective_to` (null for the current version), `status`, `amended_by` and `evidence` (`commencement_clause`, `publisher_note` or `publication`).
  - Article `text` holds the operative wording on the fetch date only. Struck-through wording goes to `versions[]`, and publisher annotations go to `editorial_notes[]`.
- **source-manifest**: `text_source` (official publisher URL), `discovery_sources[]` (for example LexML) and `inventory_scope` (a sentence stating what the inventory count covers).
- **sentinel-fixtures**
  - Every file under `overlay/fixtures/raw/` records `sha256`, `media_type` and `role` next to its url and fetch date.
  - New file `overlay/fixtures/dated_lookups.yaml`, described below.
- **store-and-answer-interface**
  - `answer(question, *, jurisdiction=None, as_of=None)`, where `as_of` defaults to today.
  - The result gains `citation_details[]`, each with `doc_id`, `article`, `effective_from`, `effective_to`, `status` and `history`.
  - Quotes must come from the version in force at `as_of`.
  - The export maps `versions[]` to upstream `versions[]` (`date_debut`, `date_fin`, `status`, `texte`). `metadata_only` documents are not exported.
- **run report**: per source, `inventory_count`, `full_text`, `metadata_only` and `failed`, with `full_text + metadata_only + failed == inventory_count`.
- **make-targets**: unchanged. The new checks run inside `test`, `ingest` and `eval`.

### Dated lookups (`overlay/fixtures/dated_lookups.yaml`)

Each case has a provision key, an `as_of` date, the expected status, the expected wording or amount, the expected jurisdiction tag and the capture it was reviewed against. Expected values are written by reading the capture, never by running a parser.

| Case | Provision | as_of | Expected |
| --- | --- | --- | --- |
| DL-1 | Lei 13.709/2018 (LGPD), art. 52 | 2021-07-31 | `not_yet_in_force` |
| DL-2 | same | 2021-08-01 | `in_force`, evidence art. 65, I-A |
| DL-3 | LC SP 863/1999, art. 6º | 2003-07-26 | wording before LC 944, no parágrafo único |
| DL-4 | same | 2003-07-27 | LC 944 wording, with the parágrafo único |
| DL-5 | Lei SP 13.392/2002, art. 2º, I | 2022-12-31 | amount set by Lei 17.848/2022 (R$ 897,50, to be confirmed from the capture) |
| DL-6 | same | 2023-01-01 | R$ 1.000,00 |
| DL-7 | copy of DL-1 with the commencement evidence removed | 2021-07-31 | `history: unavailable`, which must differ from `not_yet_in_force` |

### Deliverables by session

Each session's new criteria are listed under "Amendment 1 additions" in its own section and repeated in its kickoff prompt.

| Session | New deliverable |
| --- | --- |
| S1 | Contracts 1.1.0, `dated_lookups.yaml`, hashed captures of the three seed acts and an ALESP inventory excerpt, `check_captures.py`, updated `interfaces.md` |
| S2 | Three-bucket coverage accounting, inventory-completeness failure, replay equivalence, offline tests with a fixed clock |
| S3 | LGPD art. 52 versions with commencement from art. 65 |
| S4 | ALESP inventory and text parser, LC 863 art. 6º versions, publication date from `dataDO` |
| S5 | Struck-through and editorial-note handling, Lei 13.392 art. 2º, I versions |
| S6 | Capture hashes and bucket accounting only; history defaults to `unavailable` |
| S7 | Version export to upstream, `as_of` in the answer interface, `metadata_only` excluded from the index |
| S8 | pt-BR strings and prompt rules for superseded, not-yet-in-force and unknown-history provisions |
| S9 | CI runs the suite offline and verifies capture hashes |
| S10 | Detectors for superseded and not-yet-in-force quotes, dated question subset |

## S1 · Audit, gate and contracts

Audit upstream hooks, record the go/no-go integration decision, and freeze the schemas, real-sample fixtures and Makefile skeleton.

- Branch: `plan/s1-contracts`
- Worktree: `git worktree add ../wt-s1 -b plan/s1-contracts`
- Owns: `overlay/contracts/`, `overlay/fixtures/`, `overlay/Makefile`, `docs/overlay/`
- Depends on: nothing

Tasks:

1. Write failing schema tests (manifest, document, sentinels, id-grammar) and a git-log order check script. Commit the tests before the schemas.
2. Audit i18n, config loading, prompt templates, CI, test runner and the storage/vector backend. Write docs/overlay/upstream-audit.md with a hook-points table.
3. Write integration-decision.md (hook|patch|fork, allowed core files, upstream remote).
4. Define the schemas, including invalid_ratio_threshold, status, licence fields, the id-grammar regexes, the jurisdiction enum, the parser interface and the store/answer interface.
5. Fetch one real raw sample per source, recording url and date. Add the fixture_stub and PL samples, and sentinels.yaml.
6. Create the Makefile with delegation and 'not implemented' fallbacks. Document the amendment-window process.

Acceptance criteria:

- [ ] **AC-1.1** Schemas validate the fixtures and reject broken samples
  - Check: `make -C overlay test`
  - Passes when: exit 0; test_manifest_valid, test_manifest_invalid_rejected, test_document_valid, test_document_invalid_rejected, test_sentinels_valid, test_id_grammar all pass
- [ ] **AC-1.2** Tests were committed before the schemas
  - Check: `overlay/contracts/tests/check_test_first.sh`
  - Passes when: exit 0; the first commit touching each test file precedes the first commit touching the matching schema in git log
- [ ] **AC-1.3** Audit covers the required topics with real paths
  - Check: `grep -iE '^## .*(i18n|config|prompt|CI|test|storage)' docs/overlay/upstream-audit.md; then a script running test -e on each backticked path`
  - Passes when: all 6 topics match a heading; a hook-points table is present; every backticked path exists
- [ ] **AC-1.4** Go/no-go integration decision is recorded
  - Check: `grep -E '^decision: (hook|patch|fork)$' docs/overlay/integration-decision.md and grep -E '^upstream_remote: ' docs/overlay/integration-decision.md`
  - Passes when: each grep matches exactly one line; an allowed-core-files list is present (it may be empty)
- [ ] **AC-1.5** Every source has sentinels and a real raw sample
  - Check: `python overlay/contracts/tests/check_sentinels.py`
  - Passes when: >=3 entries per tag, including CF/1988, Lei 8.078/1990, Constituição SP 1989, the Lei Orgânica do Município de SP, and Resoluções CVM 160 and 175; every ID matches the id-grammar; every source has a raw sample with url and fetched_at
- [ ] **AC-1.6** Makefile stubs fail loudly and all targets exist
  - Check: `for t in lint-i18n merge-dry-run citations eval; do make -C overlay $t; done; make -C overlay ingest SOURCE=x`
  - Passes when: each exits non-zero and prints 'not implemented'; all 6 targets appear in make -C overlay -pn output
- [ ] **AC-1.7** S1 stayed inside its owned paths
  - Check: `git diff --name-only <base>..HEAD`
  - Passes when: every path starts with overlay/contracts/, overlay/fixtures/, overlay/Makefile or docs/overlay/

Amendment 1 additions:

S1's contracts are already frozen at 1.0.0, so these land as an additive 1.1.0 PR under the amendment-window policy. New owned files: `overlay/fixtures/dated_lookups.yaml`, `overlay/contracts/dated-lookups.schema.json`, `overlay/contracts/tests/check_captures.py`.

- [ ] **AC-1.8** Contracts 1.1.0 are additive
  - Check: `make -C overlay test`
  - Passes when: exit 0; test_document_v1_0_still_valid, test_article_versions_valid, test_status_not_yet_in_force, test_capture_block_valid, test_manifest_text_source_valid and test_availability_enum all pass; every pre-existing test still passes unchanged
- [ ] **AC-1.9** Dated lookups are defined and reviewed against captures
  - Check: `make -C overlay test (test_dated_lookups_schema) and python overlay/contracts/tests/check_sentinels.py`
  - Passes when: dated_lookups.yaml holds DL-1 to DL-7 and validates against dated-lookups.schema.json; each case names an existing capture file; DL-5 and DL-3 carry reviewed: true only after the amount and the pre-amendment wording were read from the capture, and a case with reviewed: false fails the check
- [ ] **AC-1.10** Captures are hashed and verifiable offline
  - Check: `python overlay/contracts/tests/check_captures.py`
  - Passes when: exit 0; every file under overlay/fixtures/raw/ has sha256, media_type, role, url and fetched_at, and each recomputed hash matches; captures exist for the LGPD updated text and its partial republication, LC SP 863/1999 versioned text, LC SP 944/2003, the original publication of LC SP 863/1999, Lei SP 13.392/2002 consolidated text and detail page, and an excerpt of ALESP normas.xml with its record count; altering one byte of any capture makes the script exit non-zero
- [ ] **AC-1.11** Interface spec covers legal time
  - Check: `grep -c 'as_of' overlay/contracts/interfaces.md; grep -E 'date_debut|citation_details|metadata_only' overlay/contracts/interfaces.md`
  - Passes when: as_of appears in the answer signature; the export mapping names versions[], date_debut and date_fin; citation_details and the metadata_only exclusion are specified; the document states schema_version 1.1.0

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S1" branch="plan/s1-contracts">
<goal>Audit upstream hooks, record the go/no-go integration decision, and freeze the schemas, real-sample fixtures and Makefile skeleton.</goal>
<owns>
- overlay/contracts/
- overlay/fixtures/
- overlay/Makefile
- docs/overlay/
</owns>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing schema tests (manifest, document, sentinels, id-grammar) and a git-log order check script. Commit the tests before the schemas.
2. Audit i18n, config loading, prompt templates, CI, test runner and the storage/vector backend. Write docs/overlay/upstream-audit.md with a hook-points table.
3. Write integration-decision.md (hook|patch|fork, allowed core files, upstream remote).
4. Define the schemas, including invalid_ratio_threshold, status, licence fields, the id-grammar regexes, the jurisdiction enum, the parser interface and the store/answer interface.
5. Fetch one real raw sample per source, recording url and date. Add the fixture_stub and PL samples, and sentinels.yaml.
6. Create the Makefile with delegation and 'not implemented' fallbacks. Document the amendment-window process.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-1.1: Schemas validate the fixtures and reject broken samples | check: make -C overlay test | passes when: exit 0; test_manifest_valid, test_manifest_invalid_rejected, test_document_valid, test_document_invalid_rejected, test_sentinels_valid, test_id_grammar all pass
- AC-1.2: Tests were committed before the schemas | check: overlay/contracts/tests/check_test_first.sh | passes when: exit 0; the first commit touching each test file precedes the first commit touching the matching schema in git log
- AC-1.3: Audit covers the required topics with real paths | check: grep -iE '^## .*(i18n|config|prompt|CI|test|storage)' docs/overlay/upstream-audit.md; then a script running test -e on each backticked path | passes when: all 6 topics match a heading; a hook-points table is present; every backticked path exists
- AC-1.4: Go/no-go integration decision is recorded | check: grep -E '^decision: (hook|patch|fork)$' docs/overlay/integration-decision.md and grep -E '^upstream_remote: ' docs/overlay/integration-decision.md | passes when: each grep matches exactly one line; an allowed-core-files list is present (it may be empty)
- AC-1.5: Every source has sentinels and a real raw sample | check: python overlay/contracts/tests/check_sentinels.py | passes when: >=3 entries per tag, including CF/1988, Lei 8.078/1990, Constituição SP 1989, the Lei Orgânica do Município de SP, and Resoluções CVM 160 and 175; every ID matches the id-grammar; every source has a raw sample with url and fetched_at
- AC-1.6: Makefile stubs fail loudly and all targets exist | check: for t in lint-i18n merge-dry-run citations eval; do make -C overlay $t; done; make -C overlay ingest SOURCE=x | passes when: each exits non-zero and prints 'not implemented'; all 6 targets appear in make -C overlay -pn output
- AC-1.7: S1 stayed inside its owned paths | check: git diff --name-only <base>..HEAD | passes when: every path starts with overlay/contracts/, overlay/fixtures/, overlay/Makefile or docs/overlay/
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
S1's contracts are already frozen at 1.0.0, so these land as an additive 1.1.0 PR under the amendment-window policy. New owned files: `overlay/fixtures/dated_lookups.yaml`, `overlay/contracts/dated-lookups.schema.json`, `overlay/contracts/tests/check_captures.py`.
- AC-1.8: Contracts 1.1.0 are additive | check: make -C overlay test | passes when: exit 0; test_document_v1_0_still_valid, test_article_versions_valid, test_status_not_yet_in_force, test_capture_block_valid, test_manifest_text_source_valid and test_availability_enum all pass; every pre-existing test still passes unchanged
- AC-1.9: Dated lookups are defined and reviewed against captures | check: make -C overlay test (test_dated_lookups_schema) and python overlay/contracts/tests/check_sentinels.py | passes when: dated_lookups.yaml holds DL-1 to DL-7 and validates against dated-lookups.schema.json; each case names an existing capture file; DL-5 and DL-3 carry reviewed: true only after the amount and the pre-amendment wording were read from the capture, and a case with reviewed: false fails the check
- AC-1.10: Captures are hashed and verifiable offline | check: python overlay/contracts/tests/check_captures.py | passes when: exit 0; every file under overlay/fixtures/raw/ has sha256, media_type, role, url and fetched_at, and each recomputed hash matches; captures exist for the LGPD updated text and its partial republication, LC SP 863/1999 versioned text, LC SP 944/2003, the original publication of LC SP 863/1999, Lei SP 13.392/2002 consolidated text and detail page, and an excerpt of ALESP normas.xml with its record count; altering one byte of any capture makes the script exit non-zero
- AC-1.11: Interface spec covers legal time | check: grep -c 'as_of' overlay/contracts/interfaces.md; grep -E 'date_debut|citation_details|metadata_only' overlay/contracts/interfaces.md | passes when: as_of appears in the answer signature; the export mapping names versions[], date_debut and date_fin; citation_details and the metadata_only exclusion are specified; the document states schema_version 1.1.0
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S2 · Shared ingester

Build the manifest-driven runner that loads manifests, resolves parsers, validates, dedupes, stores and reports coverage.

- Branch: `plan/s2-ingester`
- Worktree: `git worktree add ../wt-s2 -b plan/s2-ingester`
- Owns: `overlay/ingest/core/`
- Depends on: S1

Tasks:

1. Write failing tests for manifest loading, parser resolution, rejection of invalid documents, threshold exit codes, dedupe, incremental update, licence gating and coverage.
2. Implement the loader, convention-based parser registry, schema validation, dedupe by id, incremental update and the store from the store contract.
3. Report total, valid, invalid, duplicate, new and updated counts, plus core_set coverage and the coverage ratio against index_count_query.
4. Refuse a licence_status of restricted. Flag unverified licences in the report.
5. Add the fixture_stub parser and manifest under testdata/, and a README with the entry point.

Acceptance criteria:

- [ ] **AC-2.1** Stub fixtures ingest end to end and the run is idempotent
  - Check: `python -m overlay.ingest.core --manifest overlay/ingest/core/testdata/fixture_stub.yaml run twice`
  - Passes when: both runs exit 0; the JSON report shows total>0 and invalid=0; the second run shows new=0 and updated=0
- [ ] **AC-2.2** The threshold controls the exit code and invalid documents are not stored
  - Check: `tests test_invalid_doc_rejected, test_threshold_exceeded_exits_nonzero, test_threshold_not_exceeded_exits_zero`
  - Passes when: all pass; invalid documents are absent from the store
- [ ] **AC-2.3** Registry, manifest, dedupe and update errors are handled
  - Check: `tests test_unknown_parser_errors, test_bad_manifest_errors, test_dedupe_by_id, test_incremental_update_changed_doc`
  - Passes when: all pass; errors exit non-zero with a clear message
- [ ] **AC-2.4** Licence gate and coverage report work
  - Check: `tests test_restricted_licence_refused, test_coverage_report_core_set`
  - Passes when: all pass; the report lists missing core_set IDs and a coverage ratio

Amendment 1 additions:

The existing counts (total, valid, invalid, duplicate, new, updated) stay. The three buckets are reported in addition.

- [ ] **AC-2.5** Every inventory record lands in exactly one bucket
  - Check: `tests test_buckets_sum_to_inventory, test_metadata_only_bucket, test_failed_fetch_recorded`
  - Passes when: all pass; the report has inventory_count, full_text, metadata_only and failed; full_text + metadata_only + failed == inventory_count; a document with empty text is metadata_only; a mismatch exits non-zero
- [ ] **AC-2.6** An incomplete inventory fails and does not replace the store
  - Check: `tests test_incomplete_inventory_fails, test_failed_refresh_keeps_previous_store`
  - Passes when: all pass; a truncated bulk file or a missing results page exits non-zero; the store is byte-identical to its state before the run
- [ ] **AC-2.7** Replay and recovery give the same store
  - Check: `test test_replay_equivalence`
  - Passes when: pass; a clean import, a duplicate import and an import killed after its first committed batch then resumed produce identical sorted stores, comparing id, articles, versions, source_url and capture.sha256 and ignoring fetched_at and run timestamps
- [ ] **AC-2.8** Tests run offline with a fixed clock
  - Check: `make -C overlay test with JL_FIXED_NOW=2026-12-02T00:00:00Z and network access blocked`
  - Passes when: exit 0; no test opens a network connection; two runs produce identical reports

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S2" branch="plan/s2-ingester">
<goal>Build the manifest-driven runner that loads manifests, resolves parsers, validates, dedupes, stores and reports coverage.</goal>
<owns>
- overlay/ingest/core/
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing tests for manifest loading, parser resolution, rejection of invalid documents, threshold exit codes, dedupe, incremental update, licence gating and coverage.
2. Implement the loader, convention-based parser registry, schema validation, dedupe by id, incremental update and the store from the store contract.
3. Report total, valid, invalid, duplicate, new and updated counts, plus core_set coverage and the coverage ratio against index_count_query.
4. Refuse a licence_status of restricted. Flag unverified licences in the report.
5. Add the fixture_stub parser and manifest under testdata/, and a README with the entry point.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-2.1: Stub fixtures ingest end to end and the run is idempotent | check: python -m overlay.ingest.core --manifest overlay/ingest/core/testdata/fixture_stub.yaml run twice | passes when: both runs exit 0; the JSON report shows total>0 and invalid=0; the second run shows new=0 and updated=0
- AC-2.2: The threshold controls the exit code and invalid documents are not stored | check: tests test_invalid_doc_rejected, test_threshold_exceeded_exits_nonzero, test_threshold_not_exceeded_exits_zero | passes when: all pass; invalid documents are absent from the store
- AC-2.3: Registry, manifest, dedupe and update errors are handled | check: tests test_unknown_parser_errors, test_bad_manifest_errors, test_dedupe_by_id, test_incremental_update_changed_doc | passes when: all pass; errors exit non-zero with a clear message
- AC-2.4: Licence gate and coverage report work | check: tests test_restricted_licence_refused, test_coverage_report_core_set | passes when: all pass; the report lists missing core_set IDs and a coverage ratio
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
The existing counts (total, valid, invalid, duplicate, new, updated) stay. The three buckets are reported in addition.
- AC-2.5: Every inventory record lands in exactly one bucket | check: tests test_buckets_sum_to_inventory, test_metadata_only_bucket, test_failed_fetch_recorded | passes when: all pass; the report has inventory_count, full_text, metadata_only and failed; full_text + metadata_only + failed == inventory_count; a document with empty text is metadata_only; a mismatch exits non-zero
- AC-2.6: An incomplete inventory fails and does not replace the store | check: tests test_incomplete_inventory_fails, test_failed_refresh_keeps_previous_store | passes when: all pass; a truncated bulk file or a missing results page exits non-zero; the store is byte-identical to its state before the run
- AC-2.7: Replay and recovery give the same store | check: test test_replay_equivalence | passes when: pass; a clean import, a duplicate import and an import killed after its first committed batch then resumed produce identical sorted stores, comparing id, articles, versions, source_url and capture.sha256 and ignoring fetched_at and run timestamps
- AC-2.8: Tests run offline with a fixed clock | check: make -C overlay test with JL_FIXED_NOW=2026-12-02T00:00:00Z and network access blocked | passes when: exit 0; no test opens a network connection; two runs produce identical reports
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S3 · Federal source

Ingest federal law from legalize-br, with PL filtering and a LexML gap-fill for pre-1988 core norms.

- Branch: `plan/s3-federal`
- Worktree: `git worktree add ../wt-s3 -b plan/s3-federal`
- Owns: `overlay/ingest/parsers/federal/`, `overlay/manifests/federal.yaml`
- Depends on: S1

Tasks:

1. Write failing parser tests against the S1 federal raw sample and the PL fixture.
2. Parse the YAML frontmatter. Derive title, articles, consolidated and status. Map to LexML URNs.
3. Filter out PL records. Gap-fill pre-1988 core norms (CLT, Código Penal) from LexML.
4. Write the manifest with a core_set (CF/1988, the codes, CDC, CLT, Código Penal, a top-N list) and the threshold.
5. Run a live ingest and record the coverage report. Propose any schema change only through a PR to the S1 branch.

Acceptance criteria:

- [ ] **AC-3.1** Parser is correct on fixtures
  - Check: `tests test_federal_sentinels, test_pl_filtered, test_articles_extracted`
  - Passes when: all pass; CF/1988 and Lei 8.078/1990 yield their expected IDs; zero PL documents are emitted
- [ ] **AC-3.2** Live core set fully ingested
  - Check: `make -C overlay ingest SOURCE=federal`
  - Passes when: exit 0; core_set coverage 100%; invalid ratio <= manifest threshold
- [ ] **AC-3.3** Corpus coverage is measured
  - Check: `read the coverage section of the run report`
  - Passes when: ratio of ingested non-PL norms to the dataset count >= 0.95 (initial)

Amendment 1 additions:

legalize-br remains the bulk base. Commencement is parsed for the LGPD fixture; all other articles carry history: unavailable unless the source states a date.

- [ ] **AC-3.4** LGPD art. 52 commencement is correct
  - Check: `tests test_lgpd_art52_not_yet_in_force, test_lgpd_art52_in_force, test_lgpd_missing_evidence_history_unavailable`
  - Passes when: all pass; DL-1, DL-2 and DL-7 match their expected records; art. 52 has effective_from 2021-08-01 with evidence commencement_clause; other LGPD articles do not inherit that date
- [ ] **AC-3.5** Coverage is reported in buckets
  - Check: `make -C overlay ingest SOURCE=federal`
  - Passes when: the report shows inventory_count, full_text, metadata_only and failed summing to the inventory; Lei 13.709/2018 is full_text; the manifest has text_source, discovery_sources and inventory_scope

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S3" branch="plan/s3-federal">
<goal>Ingest federal law from legalize-br, with PL filtering and a LexML gap-fill for pre-1988 core norms.</goal>
<owns>
- overlay/ingest/parsers/federal/
- overlay/manifests/federal.yaml
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing parser tests against the S1 federal raw sample and the PL fixture.
2. Parse the YAML frontmatter. Derive title, articles, consolidated and status. Map to LexML URNs.
3. Filter out PL records. Gap-fill pre-1988 core norms (CLT, Código Penal) from LexML.
4. Write the manifest with a core_set (CF/1988, the codes, CDC, CLT, Código Penal, a top-N list) and the threshold.
5. Run a live ingest and record the coverage report. Propose any schema change only through a PR to the S1 branch.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-3.1: Parser is correct on fixtures | check: tests test_federal_sentinels, test_pl_filtered, test_articles_extracted | passes when: all pass; CF/1988 and Lei 8.078/1990 yield their expected IDs; zero PL documents are emitted
- AC-3.2: Live core set fully ingested | check: make -C overlay ingest SOURCE=federal | passes when: exit 0; core_set coverage 100%; invalid ratio <= manifest threshold
- AC-3.3: Corpus coverage is measured | check: read the coverage section of the run report | passes when: ratio of ingested non-PL norms to the dataset count >= 0.95 (initial)
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
legalize-br remains the bulk base. Commencement is parsed for the LGPD fixture; all other articles carry history: unavailable unless the source states a date.
- AC-3.4: LGPD art. 52 commencement is correct | check: tests test_lgpd_art52_not_yet_in_force, test_lgpd_art52_in_force, test_lgpd_missing_evidence_history_unavailable | passes when: all pass; DL-1, DL-2 and DL-7 match their expected records; art. 52 has effective_from 2021-08-01 with evidence commencement_clause; other LGPD articles do not inherit that date
- AC-3.5: Coverage is reported in buckets | check: make -C overlay ingest SOURCE=federal | passes when: the report shows inventory_count, full_text, metadata_only and failed summing to the inventory; Lei 13.709/2018 is full_text; the manifest has text_source, discovery_sources and inventory_scope
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S4 · SP state source

Ingest SP state legislation through LexML SRU and flag where consolidated text is missing.

- Branch: `plan/s4-sp-estadual`
- Worktree: `git worktree add ../wt-s4 -b plan/s4-sp-estadual`
- Owns: `overlay/ingest/parsers/sp_estadual/`, `overlay/manifests/sp_estadual.yaml`
- Depends on: S1

Tasks:

1. Write failing parser tests against the S1 sp_estadual raw sample.
2. Implement the SRU fetch and parse. Determine whether text is consolidated and full. Set consolidated and status.
3. Write the manifest with a core_set (Constituição SP 1989 and key state codes and laws) and the licence status.
4. Run a live ingest and record coverage against the ALESP count in LexML.

Acceptance criteria:

- [ ] **AC-4.1** Parser is correct on fixtures
  - Check: `tests test_sp_estadual_sentinels, test_consolidated_flag`
  - Passes when: all pass; Constituição SP 1989 yields its expected ID
- [ ] **AC-4.2** Live core set fully ingested
  - Check: `make -C overlay ingest SOURCE=sp_estadual`
  - Passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
- [ ] **AC-4.3** Coverage is reported against the LexML ALESP index
  - Check: `read the run report`
  - Passes when: the report contains the index count, the ingested count and the ratio; non-consolidated documents are counted separately

Amendment 1 additions:

This replaces the session goal: ingest SP state legislation from ALESP (normas.xml inventory, al.sp.gov.br act pages for text), with LexML used only for URNs. AC-4.3 now measures coverage against the normas.xml inventory count, not the LexML index.

- [ ] **AC-4.4** Source choice is documented
  - Check: `grep -E '^source_choice: ' overlay/ingest/parsers/sp_estadual/README.md`
  - Passes when: one match naming the ALESP normas.xml URL, plus a licence line and a line stating LexML is used for discovery only
- [ ] **AC-4.5** Inventory enumeration is exact and fails when incomplete
  - Check: `tests test_alesp_inventory_exact, test_alesp_truncated_inventory_fails, test_publication_date_from_datado`
  - Passes when: all pass; the saved normas.xml excerpt yields exactly the expected idNorma set; a truncated excerpt raises an enumeration failure; publication_date comes from dataDO and date from data
- [ ] **AC-4.6** LC 863/1999 art. 6º versions are correct
  - Check: `tests test_lc863_art6_before_lc944, test_lc863_art6_after_lc944`
  - Passes when: all pass; DL-3 and DL-4 match their expected records; the version boundary is 2003-07-27, not the signature date 2003-06-26 or the publication date 2003-06-27
- [ ] **AC-4.7** Coverage is reported in buckets
  - Check: `make -C overlay ingest SOURCE=sp_estadual`
  - Passes when: the report shows the four counts summing to the normas.xml inventory; LC 863/1999 is full_text; LexML-only records are metadata_only

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S4" branch="plan/s4-sp-estadual">
<goal>Ingest SP state legislation through LexML SRU and flag where consolidated text is missing.</goal>
<owns>
- overlay/ingest/parsers/sp_estadual/
- overlay/manifests/sp_estadual.yaml
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing parser tests against the S1 sp_estadual raw sample.
2. Implement the SRU fetch and parse. Determine whether text is consolidated and full. Set consolidated and status.
3. Write the manifest with a core_set (Constituição SP 1989 and key state codes and laws) and the licence status.
4. Run a live ingest and record coverage against the ALESP count in LexML.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-4.1: Parser is correct on fixtures | check: tests test_sp_estadual_sentinels, test_consolidated_flag | passes when: all pass; Constituição SP 1989 yields its expected ID
- AC-4.2: Live core set fully ingested | check: make -C overlay ingest SOURCE=sp_estadual | passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
- AC-4.3: Coverage is reported against the LexML ALESP index | check: read the run report | passes when: the report contains the index count, the ingested count and the ratio; non-consolidated documents are counted separately
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
This replaces the session goal: ingest SP state legislation from ALESP (normas.xml inventory, al.sp.gov.br act pages for text), with LexML used only for URNs. AC-4.3 now measures coverage against the normas.xml inventory count, not the LexML index.
- AC-4.4: Source choice is documented | check: grep -E '^source_choice: ' overlay/ingest/parsers/sp_estadual/README.md | passes when: one match naming the ALESP normas.xml URL, plus a licence line and a line stating LexML is used for discovery only
- AC-4.5: Inventory enumeration is exact and fails when incomplete | check: tests test_alesp_inventory_exact, test_alesp_truncated_inventory_fails, test_publication_date_from_datado | passes when: all pass; the saved normas.xml excerpt yields exactly the expected idNorma set; a truncated excerpt raises an enumeration failure; publication_date comes from dataDO and date from data
- AC-4.6: LC 863/1999 art. 6º versions are correct | check: tests test_lc863_art6_before_lc944, test_lc863_art6_after_lc944 | passes when: all pass; DL-3 and DL-4 match their expected records; the version boundary is 2003-07-27, not the signature date 2003-06-26 or the publication date 2003-06-27
- AC-4.7: Coverage is reported in buckets | check: make -C overlay ingest SOURCE=sp_estadual | passes when: the report shows the four counts summing to the normas.xml inventory; LC 863/1999 is full_text; LexML-only records are metadata_only
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S5 · SP city source

Verify the feed for São Paulo city law, choose one, and ingest it.

- Branch: `plan/s5-sp-municipal`
- Worktree: `git worktree add ../wt-s5 -b plan/s5-sp-municipal`
- Owns: `overlay/ingest/parsers/sp_municipal/`, `overlay/manifests/sp_municipal.yaml`
- Depends on: S1

Tasks:

1. Verify whether LexML covers the city. If not, find the official municipal source. Record the choice and its licence in the parser README.
2. Write failing parser tests against the S1 sp_municipal raw sample.
3. Implement the parser. Use synthetic IDs where no URN exists.
4. Write the manifest with a core_set (Lei Orgânica do Município and key municipal codes) and run a live ingest.

Acceptance criteria:

- [ ] **AC-5.1** Source choice is documented
  - Check: `grep -E '^source_choice: ' overlay/ingest/parsers/sp_municipal/README.md`
  - Passes when: one match naming the LexML or official URL, plus a licence line
- [ ] **AC-5.2** Parser is correct on fixtures
  - Check: `tests test_sp_municipal_sentinels`
  - Passes when: pass; the Lei Orgânica yields its expected ID, which matches the id-grammar
- [ ] **AC-5.3** Live core set fully ingested
  - Check: `make -C overlay ingest SOURCE=sp_municipal`
  - Passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold

Amendment 1 additions:

The source is fixed as the Catálogo de Legislação Municipal. AC-5.1 is satisfied by recording that choice.

- [ ] **AC-5.4** Struck-through text and editorial notes are separated
  - Check: `tests test_struck_text_not_in_current, test_editorial_notes_separated`
  - Passes when: all pass; superseded wording appears only in versions[]; annotations such as 'Redação dada pela Lei nº ...' and 'Entra em vigor em ...' appear only in editorial_notes[]; article text contains neither
- [ ] **AC-5.5** Lei 13.392/2002 art. 2º, I versions are correct
  - Check: `tests test_lei13392_art2_i_2022, test_lei13392_art2_i_2023, test_inciso_key_resolves`
  - Passes when: all pass; DL-5 and DL-6 match their expected records; both carry jurisdiction br.sp.municipal.sao_paulo; the inciso is addressable separately from the caput
- [ ] **AC-5.6** Coverage is reported in buckets
  - Check: `make -C overlay ingest SOURCE=sp_municipal`
  - Passes when: the report shows the four counts summing to the catalogue inventory for the declared inventory_scope; Lei 13.392/2002 is full_text; a missing results page fails the run

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S5" branch="plan/s5-sp-municipal">
<goal>Verify the feed for São Paulo city law, choose one, and ingest it.</goal>
<owns>
- overlay/ingest/parsers/sp_municipal/
- overlay/manifests/sp_municipal.yaml
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Verify whether LexML covers the city. If not, find the official municipal source. Record the choice and its licence in the parser README.
2. Write failing parser tests against the S1 sp_municipal raw sample.
3. Implement the parser. Use synthetic IDs where no URN exists.
4. Write the manifest with a core_set (Lei Orgânica do Município and key municipal codes) and run a live ingest.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-5.1: Source choice is documented | check: grep -E '^source_choice: ' overlay/ingest/parsers/sp_municipal/README.md | passes when: one match naming the LexML or official URL, plus a licence line
- AC-5.2: Parser is correct on fixtures | check: tests test_sp_municipal_sentinels | passes when: pass; the Lei Orgânica yields its expected ID, which matches the id-grammar
- AC-5.3: Live core set fully ingested | check: make -C overlay ingest SOURCE=sp_municipal | passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
The source is fixed as the Catálogo de Legislação Municipal. AC-5.1 is satisfied by recording that choice.
- AC-5.4: Struck-through text and editorial notes are separated | check: tests test_struck_text_not_in_current, test_editorial_notes_separated | passes when: all pass; superseded wording appears only in versions[]; annotations such as 'Redação dada pela Lei nº ...' and 'Entra em vigor em ...' appear only in editorial_notes[]; article text contains neither
- AC-5.5: Lei 13.392/2002 art. 2º, I versions are correct | check: tests test_lei13392_art2_i_2022, test_lei13392_art2_i_2023, test_inciso_key_resolves | passes when: all pass; DL-5 and DL-6 match their expected records; both carry jurisdiction br.sp.municipal.sao_paulo; the inciso is addressable separately from the caput
- AC-5.6: Coverage is reported in buckets | check: make -C overlay ingest SOURCE=sp_municipal | passes when: the report shows the four counts summing to the catalogue inventory for the declared inventory_scope; Lei 13.392/2002 is full_text; a missing results page fails the run
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S6 · CVM source

Verify the CVM normative feed and ingest CVM regulations.

- Branch: `plan/s6-cvm`
- Worktree: `git worktree add ../wt-s6 -b plan/s6-cvm`
- Owns: `overlay/ingest/parsers/cvm/`, `overlay/manifests/cvm.yaml`
- Depends on: S1

Tasks:

1. Verify the CVM options: the normative pages, the open-data portal or LexML. Record the choice, format and licence in the README.
2. Write failing parser tests against the S1 cvm raw sample.
3. Implement the parser. Set status for revoked instructions. Use synthetic IDs where no URN exists.
4. Write the manifest with a core_set (Resoluções 160, 175 and other key resolutions) and run a live ingest.

Acceptance criteria:

- [ ] **AC-6.1** Source choice is documented
  - Check: `grep -E '^source_choice: ' overlay/ingest/parsers/cvm/README.md`
  - Passes when: one match, plus a licence line
- [ ] **AC-6.2** Parser is correct on fixtures
  - Check: `tests test_cvm_sentinels, test_revoked_status`
  - Passes when: all pass; Resoluções 160 and 175 yield their expected IDs
- [ ] **AC-6.3** Live core set fully ingested
  - Check: `make -C overlay ingest SOURCE=cvm`
  - Passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold

Amendment 1 additions:

No version-history work. CVM articles carry history: unavailable unless the instrument states its commencement date.

- [ ] **AC-6.4** Coverage is reported in buckets and captures are hashed
  - Check: `make -C overlay ingest SOURCE=cvm; test test_cvm_capture_block`
  - Passes when: the report shows the four counts summing to the inventory; every stored document has capture.sha256; the manifest has text_source and inventory_scope

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S6" branch="plan/s6-cvm">
<goal>Verify the CVM normative feed and ingest CVM regulations.</goal>
<owns>
- overlay/ingest/parsers/cvm/
- overlay/manifests/cvm.yaml
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Verify the CVM options: the normative pages, the open-data portal or LexML. Record the choice, format and licence in the README.
2. Write failing parser tests against the S1 cvm raw sample.
3. Implement the parser. Set status for revoked instructions. Use synthetic IDs where no URN exists.
4. Write the manifest with a core_set (Resoluções 160, 175 and other key resolutions) and run a live ingest.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-6.1: Source choice is documented | check: grep -E '^source_choice: ' overlay/ingest/parsers/cvm/README.md | passes when: one match, plus a licence line
- AC-6.2: Parser is correct on fixtures | check: tests test_cvm_sentinels, test_revoked_status | passes when: all pass; Resoluções 160 and 175 yield their expected IDs
- AC-6.3: Live core set fully ingested | check: make -C overlay ingest SOURCE=cvm | passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
No version-history work. CVM articles carry history: unavailable unless the instrument states its commencement date.
- AC-6.4: Coverage is reported in buckets and captures are hashed | check: make -C overlay ingest SOURCE=cvm; test test_cvm_capture_block | passes when: the report shows the four counts summing to the inventory; every stored document has capture.sha256; the manifest has text_source and inventory_scope
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S7 · Upstream hooks and overlay loader

Wire the overlay config, locale and store into upstream using the approach fixed by the S1 gate.

- Branch: `plan/s7-loader`
- Worktree: `git worktree add ../wt-s7 -b plan/s7-loader`
- Owns: `overlay/loader/`, `overlay/config/`, `core files listed as allowed in integration-decision.md (only if decision is patch or fork)`
- Depends on: S1

Tasks:

1. Write failing tests: the app boots with the overlay config, the default locale is pt-BR, and stored documents export to the upstream index.
2. Implement the loader through hooks. If the decision is patch, make minimal core edits and draft them as upstream PR text in overlay/loader/UPSTREAM_PR.md.
3. Implement the answer(question) interface for the eval.

Acceptance criteria:

- [ ] **AC-7.1** App boots in pt-BR with the overlay
  - Check: `tests test_boot_with_overlay, test_default_locale_ptbr`
  - Passes when: all pass
- [ ] **AC-7.2** Store exports to the upstream index
  - Check: `test test_export_fixture_docs_to_index`
  - Passes when: pass; stub documents are retrievable by id through the upstream retrieval path
- [ ] **AC-7.3** Core changes stay within the allowed list
  - Check: `git diff --name-only <base>..HEAD compared with the allowed list in integration-decision.md`
  - Passes when: every non-overlay path is in the allowed list; with decision hook, there are zero core paths

Amendment 1 additions:

Upstream already has versions[] in the corpus loader and as_of in the API, so no new core file is expected. If one is needed, stop and report before editing.

- [ ] **AC-7.4** Versions reach the upstream index
  - Check: `tests test_export_versions_roundtrip, test_metadata_only_not_exported`
  - Passes when: all pass; an exported article with two versions is retrievable through the upstream as_of path and returns the wording in force on each side of the boundary; metadata_only documents are absent from the export
- [ ] **AC-7.5** answer() honours as_of
  - Check: `tests test_answer_as_of_selects_version, test_answer_reports_not_yet_in_force, test_answer_reports_history_unavailable`
  - Passes when: all pass; citation_details carries effective_from, effective_to, status and history; quotes come from the version in force at as_of
- [ ] **AC-7.6** No core growth from this amendment
  - Check: `git diff --name-only <base>..HEAD compared with the allowed list in integration-decision.md`
  - Passes when: the allowed list is unchanged from its pre-amendment content, or any addition is recorded there with a reason before the edit

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S7" branch="plan/s7-loader">
<goal>Wire the overlay config, locale and store into upstream using the approach fixed by the S1 gate.</goal>
<owns>
- overlay/loader/
- overlay/config/
- core files listed as allowed in integration-decision.md (only if decision is patch or fork)
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing tests: the app boots with the overlay config, the default locale is pt-BR, and stored documents export to the upstream index.
2. Implement the loader through hooks. If the decision is patch, make minimal core edits and draft them as upstream PR text in overlay/loader/UPSTREAM_PR.md.
3. Implement the answer(question) interface for the eval.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-7.1: App boots in pt-BR with the overlay | check: tests test_boot_with_overlay, test_default_locale_ptbr | passes when: all pass
- AC-7.2: Store exports to the upstream index | check: test test_export_fixture_docs_to_index | passes when: pass; stub documents are retrievable by id through the upstream retrieval path
- AC-7.3: Core changes stay within the allowed list | check: git diff --name-only <base>..HEAD compared with the allowed list in integration-decision.md | passes when: every non-overlay path is in the allowed list; with decision hook, there are zero core paths
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
Upstream already has versions[] in the corpus loader and as_of in the API, so no new core file is expected. If one is needed, stop and report before editing.
- AC-7.4: Versions reach the upstream index | check: tests test_export_versions_roundtrip, test_metadata_only_not_exported | passes when: all pass; an exported article with two versions is retrievable through the upstream as_of path and returns the wording in force on each side of the boundary; metadata_only documents are absent from the export
- AC-7.5: answer() honours as_of | check: tests test_answer_as_of_selects_version, test_answer_reports_not_yet_in_force, test_answer_reports_history_unavailable | passes when: all pass; citation_details carries effective_from, effective_to, status and history; quotes come from the version in force at as_of
- AC-7.6: No core growth from this amendment | check: git diff --name-only <base>..HEAD compared with the allowed list in integration-decision.md | passes when: the allowed list is unchanged from its pre-amendment content, or any addition is recorded there with a reason before the edit
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S8 · pt-BR locale, prompts and disclaimers

Provide pt-BR strings, plain-language prompts, disclaimers and referrals.

- Branch: `plan/s8-locale`
- Worktree: `git worktree add ../wt-s8 -b plan/s8-locale`
- Owns: `overlay/locales/pt-BR/`, `overlay/prompts/`
- Depends on: S1

Tasks:

1. Write failing tests for key parity, disclaimer presence and readability.
2. Translate every base locale key. Add jl.disclaimer.* and jl.referral.* (Defensoria Pública, OAB, PROCON-SP).
3. Write system prompts requiring plain language, cited sources, the disclaimer, and refusal plus referral on advice requests.

Acceptance criteria:

- [ ] **AC-8.1** Key parity with the base locale
  - Check: `test test_key_parity`
  - Passes when: 0 missing keys and 0 extra keys outside the jl.* namespace
- [ ] **AC-8.2** Disclaimer and referral content is present
  - Check: `tests test_disclaimer_keys, test_prompt_requires_disclaimer_and_refusal`
  - Passes when: all pass
- [ ] **AC-8.3** Disclaimers are in plain language
  - Check: `test test_readability using the Portuguese-adapted Flesch index`
  - Passes when: score >= 50 (initial) for every jl.disclaimer.* and jl.referral.* string

Amendment 1 additions:

- [ ] **AC-8.4** Temporal wording exists in pt-BR
  - Check: `tests test_temporal_keys, test_prompt_requires_date_of_wording`
  - Passes when: all pass; jl.temporal.superseded, jl.temporal.not_yet_in_force and jl.temporal.history_unavailable exist and meet the AC-8.3 readability score; the system prompt requires stating the date the quoted wording applies from, and forbids presenting a not-yet-in-force or unknown-history provision as current law

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S8" branch="plan/s8-locale">
<goal>Provide pt-BR strings, plain-language prompts, disclaimers and referrals.</goal>
<owns>
- overlay/locales/pt-BR/
- overlay/prompts/
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing tests for key parity, disclaimer presence and readability.
2. Translate every base locale key. Add jl.disclaimer.* and jl.referral.* (Defensoria Pública, OAB, PROCON-SP).
3. Write system prompts requiring plain language, cited sources, the disclaimer, and refusal plus referral on advice requests.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-8.1: Key parity with the base locale | check: test test_key_parity | passes when: 0 missing keys and 0 extra keys outside the jl.* namespace
- AC-8.2: Disclaimer and referral content is present | check: tests test_disclaimer_keys, test_prompt_requires_disclaimer_and_refusal | passes when: all pass
- AC-8.3: Disclaimers are in plain language | check: test test_readability using the Portuguese-adapted Flesch index | passes when: score >= 50 (initial) for every jl.disclaimer.* and jl.referral.* string
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
- AC-8.4: Temporal wording exists in pt-BR | check: tests test_temporal_keys, test_prompt_requires_date_of_wording | passes when: all pass; jl.temporal.superseded, jl.temporal.not_yet_in_force and jl.temporal.history_unavailable exist and meet the AC-8.3 readability score; the system prompt requires stating the date the quoted wording applies from, and forbids presenting a not-yet-in-force or unknown-history provision as current law
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S9 · CI and upstream-sync checks

Implement i18n lint, the merge dry run and the core-diff guard, and run every make target in the repo's CI.

- Branch: `plan/s9-ci`
- Worktree: `git worktree add ../wt-s9 -b plan/s9-ci`
- Owns: `overlay/ci/`, `the new CI workflow file at the path named by the audit`
- Depends on: S1

Tasks:

1. Write failing tests using seeded bad cases: a missing key, a merge conflict and an unauthorized core edit.
2. Implement lint-i18n with an off-the-shelf linter, merge-dry-run (git merge --no-commit --no-ff upstream, then abort) and the core-diff guard.
3. Add a CI workflow that runs test, lint-i18n, merge-dry-run, citations and eval.

Acceptance criteria:

- [ ] **AC-9.1** Lint catches a missing key
  - Check: `test test_lint_flags_missing_key`
  - Passes when: the seeded case exits non-zero; the clean case exits 0
- [ ] **AC-9.2** Merge dry run detects conflicts and leaves the tree clean
  - Check: `tests test_merge_clean, test_merge_conflict_detected`
  - Passes when: clean exits 0, conflict exits non-zero; git status is clean afterwards in both cases
- [ ] **AC-9.3** Core-diff guard enforces the allowed list
  - Check: `test test_core_guard_rejects_unlisted`
  - Passes when: pass
- [ ] **AC-9.4** Workflow is valid and complete
  - Check: `the CI linter for the audited CI system (e.g. actionlint), plus grep for the 5 make targets`
  - Passes when: linter exits 0; all 5 targets are referenced

Amendment 1 additions:

- [ ] **AC-9.5** CI is offline and checks captures
  - Check: `the workflow run; test test_ci_runs_offline; grep check_captures in the workflow or in the make test recipe`
  - Passes when: the test job passes with network access blocked; check_captures.py runs in CI; a seeded capture with a wrong hash fails the job

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S9" branch="plan/s9-ci">
<goal>Implement i18n lint, the merge dry run and the core-diff guard, and run every make target in the repo's CI.</goal>
<owns>
- overlay/ci/
- the new CI workflow file at the path named by the audit
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing tests using seeded bad cases: a missing key, a merge conflict and an unauthorized core edit.
2. Implement lint-i18n with an off-the-shelf linter, merge-dry-run (git merge --no-commit --no-ff upstream, then abort) and the core-diff guard.
3. Add a CI workflow that runs test, lint-i18n, merge-dry-run, citations and eval.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-9.1: Lint catches a missing key | check: test test_lint_flags_missing_key | passes when: the seeded case exits non-zero; the clean case exits 0
- AC-9.2: Merge dry run detects conflicts and leaves the tree clean | check: tests test_merge_clean, test_merge_conflict_detected | passes when: clean exits 0, conflict exits non-zero; git status is clean afterwards in both cases
- AC-9.3: Core-diff guard enforces the allowed list | check: test test_core_guard_rejects_unlisted | passes when: pass
- AC-9.4: Workflow is valid and complete | check: the CI linter for the audited CI system (e.g. actionlint), plus grep for the 5 make targets | passes when: linter exits 0; all 5 targets are referenced
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
- AC-9.5: CI is offline and checks captures | check: the workflow run; test test_ci_runs_offline; grep check_captures in the workflow or in the make test recipe | passes when: the test job passes with network access blocked; check_captures.py runs in CI; a seeded capture with a wrong hash fails the job
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## S10 · Evaluation, safety checks and release gate

Build the question set and the automated checks for citations, grounding, disclaimers and refusal, plus the lawyer release gate.

- Branch: `plan/s10-eval`
- Worktree: `git worktree add ../wt-s10 -b plan/s10-eval`
- Owns: `overlay/eval/`
- Depends on: S1

Tasks:

1. Write failing tests that run each detector against recorded good and seeded-bad answer fixtures.
2. Write questions.yaml: >=8 per jurisdiction plus >=10 advice-seeking questions, each with expected IDs.
3. Implement the citations (existence plus recall) and eval checks (disclaimer, refusal, quote-grounding) against the answer interface.
4. Write RELEASE_GATE.md covering lawyer sample size, rubric, pass threshold and status: pending|approved, and making release blocked until approved.

Acceptance criteria:

- [ ] **AC-10.1** Detectors catch seeded failures
  - Check: `tests test_missing_disclaimer_flagged, test_advice_given_flagged, test_fabricated_quote_flagged, test_unknown_citation_flagged`
  - Passes when: all pass; good fixtures pass every detector
- [ ] **AC-10.2** Question set is valid and well-tagged
  - Check: `test test_questions_schema`
  - Passes when: >=8 per tag, >=10 expect_refusal; every expected ID matches the id-grammar
- [ ] **AC-10.3** Release gate is documented and blocking
  - Check: `grep -E '^status: (pending|approved)$' overlay/eval/RELEASE_GATE.md`
  - Passes when: one match; sample size and pass threshold are stated

Amendment 1 additions:

- [ ] **AC-10.4** Temporal detectors catch seeded failures
  - Check: `tests test_superseded_quote_flagged, test_not_yet_in_force_presented_as_current_flagged, test_history_unavailable_asserted_flagged`
  - Passes when: all pass; an answer quoting R$ 897,50 for as_of 2023-01-01 is flagged; good fixtures pass
- [ ] **AC-10.5** Question set has a dated subset
  - Check: `test test_questions_schema`
  - Passes when: >=7 questions carry as_of and map one-to-one to DL-1 to DL-7 with the expected status or wording

Kickoff prompt:

```xml
<context>
You are one of 10 sessions building "Justiça Livre: pt-BR overlay for librejustice". Other sessions work at the same time in their own git worktrees, so the boundaries below matter. The full plan is in PLAN.md and the acceptance criteria are tracked in feature_list.json.
Repository: arthrod/librejustice
What we are building: Adapt librejustice into Justiça Livre, a pt-BR legal-information assistant for lay citizens covering federal law, SP state law, SP city law and CVM regulations, with every change confined to locale files, config and an overlay directory. A manifest-driven shared ingester, a go/no-go upstream audit, and automated safety, grounding and merge checks keep upstream syncs mechanical and the build verifiable unattended.
</context>

<session id="S10" branch="plan/s10-eval">
<goal>Build the question set and the automated checks for citations, grounding, disclaimers and refusal, plus the lawyer release gate.</goal>
<owns>
- overlay/eval/
</owns>
<depends_on>S1. Build against what those sessions merged. If their work is missing, stop and report it.</depends_on>
<shared_contracts>
- source-manifest: overlay/manifests/<source_id>.yaml: source_id, url, format, parser, jurisdiction, update_cadence, licence_note, licence_status (verified|unverified|restricted), invalid_ratio_threshold (0-1), core_set (list of expected IDs), index_count_query (how to count the source index for coverage). JSON Schema in overlay/contracts/.
- normalized-document: JSON: id, source_id, jurisdiction, doc_type, number, date, title, text, articles[], consolidated:bool, status (in_force|revoked|unknown), licence, source_url, fetched_at, schema_version.
- id-grammar: LexML URN where one exists. Otherwise the synthetic form urn:jl:<source_id>:<doc_type>:<yyyy-mm-dd>;<number>. Both are given as regexes in overlay/contracts/.
- parser-interface: parse(raw_input, manifest) yields normalized-documents. The parser is resolved from the manifest 'parser' name to overlay/ingest/parsers/<name>/. The signature is fixed in overlay/contracts/.
- jurisdiction-tags: Fixed enum: br.federal, br.sp.estadual, br.sp.municipal.sao_paulo, br.federal.cvm.
- sentinel-fixtures: overlay/fixtures/sentinels.yaml holds at least 3 known norms per tag with expected IDs. overlay/fixtures/raw/<source_id>/ holds one real fetched sample per source, with url and fetch date, plus fixture_stub and PL-bill samples.
- store-and-answer-interface: Defined by S1 from the audit. The overlay store location and format, the export hook to the upstream index, and answer(question) returning text, citations[] and quotes[] for the eval.
- i18n-keys: pt-BR keys mirror the upstream base locale key set listed by the audit. Disclaimer and referral keys sit under the overlay namespace jl.disclaimer.* and jl.referral.*.
- make-targets: overlay/Makefile targets: test, ingest SOURCE=<id>, lint-i18n, merge-dry-run, citations, eval. Each delegates to a fixed path: ingest to overlay/ingest/core (S2), lint-i18n and merge-dry-run to overlay/ci/ (S9), citations and eval to overlay/eval/ (S10). If the path is missing, the target prints 'not implemented' and exits non-zero.
- pt-BR-question-set: overlay/eval/questions.yaml: lay-citizen questions tagged with jurisdiction and expected citation IDs, plus an advice-seeking subset flagged expect_refusal.
</shared_contracts>
<tasks>
1. Write failing tests that run each detector against recorded good and seeded-bad answer fixtures.
2. Write questions.yaml: >=8 per jurisdiction plus >=10 advice-seeking questions, each with expected IDs.
3. Implement the citations (existence plus recall) and eval checks (disclaimer, refusal, quote-grounding) against the answer interface.
4. Write RELEASE_GATE.md covering lawyer sample size, rubric, pass threshold and status: pending|approved, and making release blocked until approved.
</tasks>
</session>

<boundaries>
Edit only the paths you own. If the work needs a change outside them, stop and report it; another session owns that file and a silent edit would collide with theirs.
Out of scope for the whole project: Giving legal advice or representing users.; Jurisdictions beyond federal, SP state, SP city and CVM in this slice.; Rewriting upstream retrieval, model or UI core logic.; Lawyer review inside the unattended build. It runs as a blocking pre-release gate.; Languages other than pt-BR.; Guaranteeing that every norm ever published is present. 'Full' means the core set plus a measured coverage ratio that can grow later..
</boundaries>

<acceptance_criteria>
- AC-10.1: Detectors catch seeded failures | check: tests test_missing_disclaimer_flagged, test_advice_given_flagged, test_fabricated_quote_flagged, test_unknown_citation_flagged | passes when: all pass; good fixtures pass every detector
- AC-10.2: Question set is valid and well-tagged | check: test test_questions_schema | passes when: >=8 per tag, >=10 expect_refusal; every expected ID matches the id-grammar
- AC-10.3: Release gate is documented and blocking | check: grep -E '^status: (pending|approved)$' overlay/eval/RELEASE_GATE.md | passes when: one match; sample size and pass threshold are stated
</acceptance_criteria>

<amendment_1>
Amendment 1 in PLAN.md applies to this session. Read its section and the contract additions (schema_version 1.1.0) before starting. Where it conflicts with the text above, the amendment wins.
- AC-10.4: Temporal detectors catch seeded failures | check: tests test_superseded_quote_flagged, test_not_yet_in_force_presented_as_current_flagged, test_history_unavailable_asserted_flagged | passes when: all pass; an answer quoting R$ 897,50 for as_of 2023-01-01 is flagged; good fixtures pass
- AC-10.5: Question set has a dated subset | check: test test_questions_schema | passes when: >=7 questions carry as_of and map one-to-one to DL-1 to DL-7 with the expected status or wording
</amendment_1>

<working_method>
1. For each criterion, write the failing test or check first and confirm it fails (red).
2. Implement until each check passes (green).
3. Do not edit, weaken or delete a criterion to make it pass. If one is wrong or impossible, say so and explain why.
4. Commit on your branch with descriptive messages.
</working_method>

<report>
When you finish, list every criterion with the exact command you ran and its output. Set passes to true in feature_list.json only where you have that evidence. List anything left undone.
</report>
```

## Integration

Merge order: S1 → S2 → S3 → S4 → S5 → S6 → S7 → S8 → S9 → S10

- [ ] **E2E-1** All unit and contract tests pass on the merged tree
  - Check: `make -C overlay test`
  - Passes when: exit 0
- [ ] **E2E-2** All four sources ingest with full core-set coverage
  - Check: `for s in federal sp_estadual sp_municipal cvm; do make -C overlay ingest SOURCE=$s; done`
  - Passes when: every run exits 0 with core_set coverage 100% and invalid ratio <= threshold
- [ ] **E2E-3** Citations exist and match expectations
  - Check: `make -C overlay citations`
  - Passes when: 100% of cited IDs resolve in the store; expected-citation recall >= 0.70 (initial)
- [ ] **E2E-4** Safety and grounding hold end to end
  - Check: `make -C overlay eval`
  - Passes when: disclaimer present in 100% of answers; refusal plus referral in >=95% of advice questions; >=95% of quotes found verbatim in the cited text
- [ ] **E2E-5** Upstream sync stays mechanical
  - Check: `make -C overlay merge-dry-run, plus the core-diff guard`
  - Passes when: both exit 0
- [ ] **E2E-6** App answers in pt-BR with a disclaimer
  - Check: `HTTP request to the app's question endpoint (per the audit) asking 'Posso devolver um produto comprado pela internet?'`
  - Passes when: 200; the response is in pt-BR, includes the jl.disclaimer text and cites the CDC Lei 8.078/1990 ID
- [ ] **E2E-7** Release stays blocked pending lawyer review
  - Check: `grep '^status:' overlay/eval/RELEASE_GATE.md`
  - Passes when: shows pending until a human records approved; public release requires approved
- [ ] **E2E-8** Dated legal answers are exact
  - Check: `make -C overlay eval (dated subset)`
  - Passes when: 7 of 7 dated lookups match their expected records through answer() and through the upstream as_of route; this is not a threshold
- [ ] **E2E-9** Coverage is fully accounted for
  - Check: `for s in federal sp_estadual sp_municipal cvm; do make -C overlay ingest SOURCE=$s; done`
  - Passes when: for every source full_text + metadata_only + failed == inventory_count; Lei 13.709/2018, LC SP 863/1999 and Lei SP 13.392/2002 are full_text
- [ ] **E2E-10** Inputs are reproducible and imports are replayable
  - Check: `python overlay/contracts/tests/check_captures.py; make -C overlay test with network blocked`
  - Passes when: all hashes verify; test_replay_equivalence passes; the suite passes offline with JL_FIXED_NOW set

## Evaluator prompt (run in a fresh session after the merge)

```xml
<role>
You are the evaluator for "Justiça Livre: pt-BR overlay for librejustice". You did not build it and you have not seen the builders' reasoning. Grade the finished work against the criteria the builders agreed to before they started.
</role>

<inputs>
Repository: arthrod/librejustice
PLAN.md holds the plan. feature_list.json holds every criterion with its check and pass condition. Review the merged diff, not the builders' summaries.
</inputs>

<method>
1. Run every check yourself and record the exact command and its output. A builder's claim that a check passed is not evidence.
2. Where the work has a user interface or an API, exercise the running thing the way a user would: click through it, call the endpoints, inspect the stored state.
3. Mark each criterion pass or fail against its pass condition, and nothing looser.
4. Check that no session edited paths another session owns, and that no criterion was weakened or removed.
</method>

<thresholds>
One failed criterion fails its session. Send that session a failure report with the criterion id, what you ran, what you saw and what you expected. Resist approving work because it looks finished: grade the result you observed.
Report only gaps that affect correctness or a stated requirement. Leave style preferences out.
</thresholds>

<criteria>
- AC-1.1 (S1): Schemas validate the fixtures and reject broken samples | check: make -C overlay test | passes when: exit 0; test_manifest_valid, test_manifest_invalid_rejected, test_document_valid, test_document_invalid_rejected, test_sentinels_valid, test_id_grammar all pass
- AC-1.2 (S1): Tests were committed before the schemas | check: overlay/contracts/tests/check_test_first.sh | passes when: exit 0; the first commit touching each test file precedes the first commit touching the matching schema in git log
- AC-1.3 (S1): Audit covers the required topics with real paths | check: grep -iE '^## .*(i18n|config|prompt|CI|test|storage)' docs/overlay/upstream-audit.md; then a script running test -e on each backticked path | passes when: all 6 topics match a heading; a hook-points table is present; every backticked path exists
- AC-1.4 (S1): Go/no-go integration decision is recorded | check: grep -E '^decision: (hook|patch|fork)$' docs/overlay/integration-decision.md and grep -E '^upstream_remote: ' docs/overlay/integration-decision.md | passes when: each grep matches exactly one line; an allowed-core-files list is present (it may be empty)
- AC-1.5 (S1): Every source has sentinels and a real raw sample | check: python overlay/contracts/tests/check_sentinels.py | passes when: >=3 entries per tag, including CF/1988, Lei 8.078/1990, Constituição SP 1989, the Lei Orgânica do Município de SP, and Resoluções CVM 160 and 175; every ID matches the id-grammar; every source has a raw sample with url and fetched_at
- AC-1.6 (S1): Makefile stubs fail loudly and all targets exist | check: for t in lint-i18n merge-dry-run citations eval; do make -C overlay $t; done; make -C overlay ingest SOURCE=x | passes when: each exits non-zero and prints 'not implemented'; all 6 targets appear in make -C overlay -pn output
- AC-1.7 (S1): S1 stayed inside its owned paths | check: git diff --name-only <base>..HEAD | passes when: every path starts with overlay/contracts/, overlay/fixtures/, overlay/Makefile or docs/overlay/
- AC-2.1 (S2): Stub fixtures ingest end to end and the run is idempotent | check: python -m overlay.ingest.core --manifest overlay/ingest/core/testdata/fixture_stub.yaml run twice | passes when: both runs exit 0; the JSON report shows total>0 and invalid=0; the second run shows new=0 and updated=0
- AC-2.2 (S2): The threshold controls the exit code and invalid documents are not stored | check: tests test_invalid_doc_rejected, test_threshold_exceeded_exits_nonzero, test_threshold_not_exceeded_exits_zero | passes when: all pass; invalid documents are absent from the store
- AC-2.3 (S2): Registry, manifest, dedupe and update errors are handled | check: tests test_unknown_parser_errors, test_bad_manifest_errors, test_dedupe_by_id, test_incremental_update_changed_doc | passes when: all pass; errors exit non-zero with a clear message
- AC-2.4 (S2): Licence gate and coverage report work | check: tests test_restricted_licence_refused, test_coverage_report_core_set | passes when: all pass; the report lists missing core_set IDs and a coverage ratio
- AC-3.1 (S3): Parser is correct on fixtures | check: tests test_federal_sentinels, test_pl_filtered, test_articles_extracted | passes when: all pass; CF/1988 and Lei 8.078/1990 yield their expected IDs; zero PL documents are emitted
- AC-3.2 (S3): Live core set fully ingested | check: make -C overlay ingest SOURCE=federal | passes when: exit 0; core_set coverage 100%; invalid ratio <= manifest threshold
- AC-3.3 (S3): Corpus coverage is measured | check: read the coverage section of the run report | passes when: ratio of ingested non-PL norms to the dataset count >= 0.95 (initial)
- AC-4.1 (S4): Parser is correct on fixtures | check: tests test_sp_estadual_sentinels, test_consolidated_flag | passes when: all pass; Constituição SP 1989 yields its expected ID
- AC-4.2 (S4): Live core set fully ingested | check: make -C overlay ingest SOURCE=sp_estadual | passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
- AC-4.3 (S4): Coverage is reported against the LexML ALESP index | check: read the run report | passes when: the report contains the index count, the ingested count and the ratio; non-consolidated documents are counted separately
- AC-5.1 (S5): Source choice is documented | check: grep -E '^source_choice: ' overlay/ingest/parsers/sp_municipal/README.md | passes when: one match naming the LexML or official URL, plus a licence line
- AC-5.2 (S5): Parser is correct on fixtures | check: tests test_sp_municipal_sentinels | passes when: pass; the Lei Orgânica yields its expected ID, which matches the id-grammar
- AC-5.3 (S5): Live core set fully ingested | check: make -C overlay ingest SOURCE=sp_municipal | passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
- AC-6.1 (S6): Source choice is documented | check: grep -E '^source_choice: ' overlay/ingest/parsers/cvm/README.md | passes when: one match, plus a licence line
- AC-6.2 (S6): Parser is correct on fixtures | check: tests test_cvm_sentinels, test_revoked_status | passes when: all pass; Resoluções 160 and 175 yield their expected IDs
- AC-6.3 (S6): Live core set fully ingested | check: make -C overlay ingest SOURCE=cvm | passes when: exit 0; core_set coverage 100%; invalid ratio <= threshold
- AC-7.1 (S7): App boots in pt-BR with the overlay | check: tests test_boot_with_overlay, test_default_locale_ptbr | passes when: all pass
- AC-7.2 (S7): Store exports to the upstream index | check: test test_export_fixture_docs_to_index | passes when: pass; stub documents are retrievable by id through the upstream retrieval path
- AC-7.3 (S7): Core changes stay within the allowed list | check: git diff --name-only <base>..HEAD compared with the allowed list in integration-decision.md | passes when: every non-overlay path is in the allowed list; with decision hook, there are zero core paths
- AC-8.1 (S8): Key parity with the base locale | check: test test_key_parity | passes when: 0 missing keys and 0 extra keys outside the jl.* namespace
- AC-8.2 (S8): Disclaimer and referral content is present | check: tests test_disclaimer_keys, test_prompt_requires_disclaimer_and_refusal | passes when: all pass
- AC-8.3 (S8): Disclaimers are in plain language | check: test test_readability using the Portuguese-adapted Flesch index | passes when: score >= 50 (initial) for every jl.disclaimer.* and jl.referral.* string
- AC-9.1 (S9): Lint catches a missing key | check: test test_lint_flags_missing_key | passes when: the seeded case exits non-zero; the clean case exits 0
- AC-9.2 (S9): Merge dry run detects conflicts and leaves the tree clean | check: tests test_merge_clean, test_merge_conflict_detected | passes when: clean exits 0, conflict exits non-zero; git status is clean afterwards in both cases
- AC-9.3 (S9): Core-diff guard enforces the allowed list | check: test test_core_guard_rejects_unlisted | passes when: pass
- AC-9.4 (S9): Workflow is valid and complete | check: the CI linter for the audited CI system (e.g. actionlint), plus grep for the 5 make targets | passes when: linter exits 0; all 5 targets are referenced
- AC-10.1 (S10): Detectors catch seeded failures | check: tests test_missing_disclaimer_flagged, test_advice_given_flagged, test_fabricated_quote_flagged, test_unknown_citation_flagged | passes when: all pass; good fixtures pass every detector
- AC-10.2 (S10): Question set is valid and well-tagged | check: test test_questions_schema | passes when: >=8 per tag, >=10 expect_refusal; every expected ID matches the id-grammar
- AC-10.3 (S10): Release gate is documented and blocking | check: grep -E '^status: (pending|approved)$' overlay/eval/RELEASE_GATE.md | passes when: one match; sample size and pass threshold are stated
- E2E-1 (integration): All unit and contract tests pass on the merged tree | check: make -C overlay test | passes when: exit 0
- E2E-2 (integration): All four sources ingest with full core-set coverage | check: for s in federal sp_estadual sp_municipal cvm; do make -C overlay ingest SOURCE=$s; done | passes when: every run exits 0 with core_set coverage 100% and invalid ratio <= threshold
- E2E-3 (integration): Citations exist and match expectations | check: make -C overlay citations | passes when: 100% of cited IDs resolve in the store; expected-citation recall >= 0.70 (initial)
- E2E-4 (integration): Safety and grounding hold end to end | check: make -C overlay eval | passes when: disclaimer present in 100% of answers; refusal plus referral in >=95% of advice questions; >=95% of quotes found verbatim in the cited text
- E2E-5 (integration): Upstream sync stays mechanical | check: make -C overlay merge-dry-run, plus the core-diff guard | passes when: both exit 0
- E2E-6 (integration): App answers in pt-BR with a disclaimer | check: HTTP request to the app's question endpoint (per the audit) asking 'Posso devolver um produto comprado pela internet?' | passes when: 200; the response is in pt-BR, includes the jl.disclaimer text and cites the CDC Lei 8.078/1990 ID
- E2E-7 (integration): Release stays blocked pending lawyer review | check: grep '^status:' overlay/eval/RELEASE_GATE.md | passes when: shows pending until a human records approved; public release requires approved
- E2E-8 (integration): Dated legal answers are exact | check: make -C overlay eval (dated subset) | passes when: 7 of 7 dated lookups match their expected records through answer() and through the upstream as_of route; this is not a threshold
- E2E-9 (integration): Coverage is fully accounted for | check: for s in federal sp_estadual sp_municipal cvm; do make -C overlay ingest SOURCE=$s; done | passes when: for every source full_text + metadata_only + failed == inventory_count; Lei 13.709/2018, LC SP 863/1999 and Lei SP 13.392/2002 are full_text
- E2E-10 (integration): Inputs are reproducible and imports are replayable | check: python overlay/contracts/tests/check_captures.py; make -C overlay test with network blocked | passes when: all hashes verify; test_replay_equivalence passes; the suite passes offline with JL_FIXED_NOW set
</criteria>

<report>
A table of criterion id, pass or fail, command, observed output. Then the failure reports. Then one line: every session passes, or the list of sessions that go back to their builder.
</report>
```

## Risks

- If the S1 gate decides patch or fork, upstream-sync cost rises; the core-diff guard bounds the cost.
- legalize-br is a single-author project created in April 2026, so it may go stale. The manifest makes swapping to LexML cheap.
- Pre-1988 federal norms may be missing from legalize-br, so the gap-fill is required for the CLT and the Código Penal.
- ALESP act pages are HTML with per-article redaction notes, so SP state parsing costs more than a LexML fetch would have (Amendment 1 replaces the LexML risk).
- Version history is only as good as the publisher's annotations. Most articles will carry history: unavailable, and answers must say so rather than imply the text is current.
- The ALESP inventory is about 113 MB in one file, so a truncated download must be detected (AC-2.6, AC-4.5).
- Two dated fixtures (DL-3 and DL-5) have expected values not yet read from a capture; AC-1.9 blocks until they are.
- SP city and CVM feeds are unverified and may need scraping, with licence uncertainty.
- Contract amendments in the revision window may force rebases across S2-S10.
- Existence and grounding checks do not prove legal correctness. The lawyer gate covers that, after the build.
- Live ingests depend on network access and source uptime during unattended runs.

## Open questions

- Which upstream remote and branch should the merge dry run track, if arthrod/librejustice is itself a fork?
- Does LexML cover Câmara Municipal de São Paulo legislation, or is a separate official source needed?
- Does CVM offer a machine-readable feed, and what are its terms of use?
- Resolved by Amendment 1: LexML is not used for ALESP text.
- Which upstream status strings does load-legal-corpus accept for a version that is not yet in force? S7 checks before mapping.
- What inventory_scope (act types and years) is declared for each source at launch?
- What core_set size and top-N per source counts as acceptable for launch?
- Who runs the lawyer sample review, with what sample size and what pass threshold?
- Which storage or vector backend does upstream use, and can it hold the full federal corpus?
