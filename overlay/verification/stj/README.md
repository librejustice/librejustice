The STJ publishes daily metadata and text files separately. The 12 June 2026 delivery contains 2,893 distinct metadata records and one supplied document, 375365688 (AREsp 3183530). Its publication date is 12 June. The metadata does not give a judgment date. The portal attributes this dataset to the Superior Tribunal de Justiça.

Reproduce from the repository root with the following command. The compressed metadata expands to the original JSON bytes.

```sh
dir=overlay/verification/stj
base=https://dadosabertos.web.stj.jus.br/dataset/a2cd85cc-1391-4ebc-aeed-a45dd75a7987/resource
python3 "$dir/replay.py" "$dir/metadados20260612.json.gz" "$dir/textos20260612.zip" \
  "$base/61f54da4-ea50-4629-9223-80fb3bd0749d/download/textos20260612.zip" > stj.jsonl
```

Original downloads and SHA-256 checksums

- [metadados20260612.json](https://dadosabertos.web.stj.jus.br/dataset/a2cd85cc-1391-4ebc-aeed-a45dd75a7987/resource/16d52cc4-c952-44c1-a9e6-aab95c344eb8/download/metadados20260612.json) — `5577f5651ec959e53cf5f6b25e5a70fc1006ec7c7f40c27fa238dbe423022a96`

- [textos20260612.zip](https://dadosabertos.web.stj.jus.br/dataset/a2cd85cc-1391-4ebc-aeed-a45dd75a7987/resource/61f54da4-ea50-4629-9223-80fb3bd0749d/download/textos20260612.zip) — `33fe34b136dd10657377ac0ea31fffdeffdf8a2361cdcfebc29b759a1a661dc1`
