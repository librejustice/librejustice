# Local semantic search

The upstream embedding service runs the Qwen3 embedding model against both queries and indexed articles. Install the model with `overlay/docker/fetch-embedding-model`, using the same `LIBREJUSTICE_STATE_DIR` as the upstream Compose file. The installer pins the publisher revision and checks the GGUF digest before publishing the file.

Add `-f overlay/docker/embed.yml --profile embed` to the deployment's Compose arguments, start the embed service, and recreate the app and cron services with those arguments. Both use the same local HTTP embedder. The service uses a 32,768-token context and an 8,192-token batch. Native indexing encountered a 4,394-token input after headings and section prefixes were included. Keep the model context and batch sizes aligned with the longest indexed input.

After corpus import, run `lj-ingest embed-norms --stock --whole` in the cron service. Use `lj-ingest embed-missing` for decisions. The native queues select versions whose indexed passages are missing or stale. Check the number of completed passages and exercise semantic search through the reader. A healthy model endpoint alone does not establish indexed coverage.
