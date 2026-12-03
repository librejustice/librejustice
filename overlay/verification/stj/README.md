The STJ publishes daily metadata and text files separately. The 12 June 2026 delivery contains 2,893 distinct metadata records and one supplied document, 375365688 (AREsp 3183530). Its publication date is 12 June. The metadata does not give a judgment date. The portal attributes this dataset to the Superior Tribunal de Justiça.

Reproduce from the repository root with the following command. The compressed metadata expands to the original JSON bytes.

```sh
dir=overlay/verification/stj
base=https://dadosabertos.web.stj.jus.br/dataset/a2cd85cc-1391-4ebc-aeed-a45dd75a7987/resource
python3 overlay/ingest/judiciary/replay.py "$dir/metadados20260612.json.gz" "$dir/textos20260612.zip" \
  "$base/61f54da4-ea50-4629-9223-80fb3bd0749d/download/textos20260612.zip" > stj.jsonl
```

Original downloads and SHA-256 checksums

- [metadados20260612.json](https://dadosabertos.web.stj.jus.br/dataset/a2cd85cc-1391-4ebc-aeed-a45dd75a7987/resource/16d52cc4-c952-44c1-a9e6-aab95c344eb8/download/metadados20260612.json) — `5577f5651ec959e53cf5f6b25e5a70fc1006ec7c7f40c27fa238dbe423022a96`

- [textos20260612.zip](https://dadosabertos.web.stj.jus.br/dataset/a2cd85cc-1391-4ebc-aeed-a45dd75a7987/resource/61f54da4-ea50-4629-9223-80fb3bd0749d/download/textos20260612.zip) — `33fe34b136dd10657377ac0ea31fffdeffdf8a2361cdcfebc29b759a1a661dc1`

Load the resulting file with `lj-ingest load-stj stj.jsonl`. For the packaged Brazilian cron container, set `LIBREJUSTICE_STJ_DELIVERY` to a file under its ingest mount. Publish a complete replacement by renaming it into place. The 04:15 job uses the same importer. Fetching new deliveries and preparing the two metadata CSVs are separate operations.

The compressed CNJ court directory page came from the [CNJ directory](https://www.cnj.jus.br/poder-judiciario/tribunais/). The parser reads the page’s 65 CNJ detail links to identify courts and councils by their stable detail-page slugs. Directory coverage is limited to those links. The original HTML SHA-256 is
d58b875d55197bc04e62a8c706d6d00d6db35338f32758ebba8ee08c2ceda2c9

Set `LIBREJUSTICE_STJ_SINCE` on the cron service to enable official acquisition starting on that ISO date. At 04:45 the worker lists available paired publications, captures each day and the current CNJ directory, commits journal and directory updates, and calls the native decision loader. It retains source manifests under the ingest mount and records completed dates in the receiving database. Rebuilding a database can therefore reuse the existing captured bytes. A failed day is retried before later days. The default bound is seven publication dates per invocation.
