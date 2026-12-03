# Brazilian corpus and reader support

Register BR in the jurisdiction catalog to allow imports through
`lj-ingest load-legal-corpus`. The overlay exports one Portuguese CorpusDoc
per full-text record, including dated versions when available. Run the index
refresh and embedding commands after export.

Expose the pt-BR locale through the upstream language selector. The overlay
answer interface at `POST /api/overlay/answer` accepts a question and optional
jurisdiction and ISO date. The response includes citations, version bounds,
verbatim excerpts and a Portuguese disclaimer.

## Build and run the overlay

Build the server and its hydration assets with `JL_OVERLAY=1`. The web build
compiles the pt-BR catalog from `overlay/locales/pt-BR`. Keep the overlay
package on the server's Python module path and install Python 3.12, PyYAML
and jsonschema in the interpreter available as `python3` on the server PATH.
Point `JL_OVERLAY_STORE_DIR` at the populated JSONL store. Export to the same
`LIBREJUSTICE_STATE_DIR` used by the upstream importer:

```sh
python3 -c 'from overlay.loader import export_corpus; export_corpus()'
lj-ingest load-legal-corpus
```

The answer route resolves the Brazilian provision and requested day using
the store. When PostgreSQL is available, it reads the native dated article,
checks the wording, and verifies the bounds and status of dated versions.
A disagreement requires re-export and re-import before serving that quote.
For a verified, in-force article with several paragraphs, the configured
Mistral pool can select a source paragraph as an extractive summary. The
response retains the full verbatim quote and temporal citation metadata.
Absent provider credentials, the whole source excerpt is returned.

For a local offline run, set `JL_OVERLAY_OFFLINE=1` to serve answers from the
JSONL store. Both modes return advice refusals and their referrals directly.
