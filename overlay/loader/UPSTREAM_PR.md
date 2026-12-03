# Brazilian corpus and reader support

Register BR in the jurisdiction catalog to allow imports through
`lj-ingest load-legal-corpus`. The overlay exports one Portuguese CorpusDoc
per full-text record, including dated versions when available. Run the index
refresh and embedding commands after export.

Expose the pt-BR locale through the upstream language selector. The overlay
answer interface at `POST /api/overlay/answer` accepts a question and optional
jurisdiction and ISO date. The response includes citations, version bounds,
verbatim excerpts and a Portuguese disclaimer.
