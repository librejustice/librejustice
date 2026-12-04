# Full corpus and upstream functionality

[Issue 104](https://github.com/arthrod/librejustice/issues/104) extends the pilot acceptance criteria in `PLAN(1).md`. The earlier [pilot ledger](feature_list.json) records the 71 checks on that candidate. The new deployment must still pass them.

## Source completeness

Reconcile each publisher's complete inventory to its captured documents. Preserve duplicate publisher entries and compare distinct act IDs separately. For each act retain the source URL, exact acquired bytes, digest and retrieval time. Check the identity of the act against the publication before accepting the body. Keep articles, unnumbered operative provisions, amendments and published annexes. A summary, index page, blank scan or cross-reference leaves the act outstanding. A successful fetch establishes acquisition; extraction and native indexing each require a separate check.

The baseline contains 268,629 distinct acts. Of these, 266,818 lacked full text. Two municipal index entries were duplicates. The four baseline inventories must be retained separately from subsequent imports so missing IDs can be detected after a refresh.

| Source | Publisher entries | Distinct acts | Initially metadata only |
| --- | ---: | ---: | ---: |
| Federal | 790 | 790 | 778 |
| São Paulo state | 181,360 | 181,360 | 181,354 |
| São Paulo city | 84,693 | 84,691 | 84,686 |
| CVM | 1,788 | 1,788 | 0 |

Run the following against the current stores and the independently preserved inventory before accepting an import. Both directories contain one JSONL file per source and ingestion reports in `reports/`. Use a fresh output path for every run. The command exits nonzero if coverage is incomplete. It checks identities, body presence, capture declarations and counts. Compare stored hashes with the original acquired bytes and inspect extraction separately.

```sh
python3 -m overlay.ci.full_content "$CURRENT_STORE" "$BASELINE_STORE" \
  --gaps "$RUN_DIRECTORY/full-content-gaps.jsonl"
```

## Native deployment and feature checks

Import the accepted corpus into the native PostgreSQL deployment. Reconcile native document IDs, complete bodies and article versions to the normalized store. Repeat the import and verify replacements, additions and stable identities. Verify actual results through the browser, authenticated REST and remote MCP on the deployed image. Load and exercise the shipped browser assets after recreating its container.

Use the upstream README, reader navigation, published API and MCP tool lists, CLI commands, and deployment tasks as the feature inventory. Exercise the original search modes and filters, dated articles, case law, journals and notices, entity directory, citation links, redaction and document tools, summaries, authentication and synchronization. Record the exact feature, input, source data, expected result, observed result and deployment revision. A route returning an empty result or a credential prompt is insufficient evidence for an operation that requires a matching document or an authenticated user. Keep provider-dependent checks outstanding until exercised with the appropriate backend.

The Brazilian lawyer review remains the public release gate.
