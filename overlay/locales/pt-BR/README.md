# Localização `pt-BR` — Justiça Livre (`overlay/locales/pt-BR/`)

Este diretório contém o catálogo completo em português brasileiro (`pt-BR`) da interface do Justiça Livre (`packages/lj-web/src/i18n/`) e os avisos legais e temporais do namespace `jl.*`.

## Estrutura dos Arquivos

- `base_schema.json` — Esquema canônico extraído dinamicamente de `packages/lj-web/src/i18n/{mod.rs,*.rs,fr/*.rs,de/*.rs,nl/*.rs}` por `overlay/locales/schema_extract.py` (**34 structs públicas**, **1.260 campos `pub`** em 26 módulos não vazios; `places.rs` possui 0 campos `pub`).
- `jl.json` — Namespace exclusivo do overlay (`jl.disclaimer.*`, `jl.referral.*`, `jl.temporal.*`, `jl.account_delete_word`). Todas as mensagens de aviso legal, encaminhamento e estado temporal devem atingir pontuação **>= 50** no índice de legibilidade Flesch adaptado ao português (Martins et al., 1996).
- `mod.json` — Campos de `HeldIn` (`held_in`) e `Ui` (`ui`: `lang_name`, `law_adjective`, `list` e referências `{"$ref": "<module>.json"}` para os 24 submódulos).
- `seat.json` — Campos de `SeatWords` (`packages/lj-web/src/i18n/seat.rs`), utilizados por `ReferentialUi::seat` via `seat::compose(&SEAT, parts)`.
- `<module>.json` (24 arquivos de submódulo) — Um arquivo JSON UTF-8 por módulo Rust de `Ui` (Parte 1: `account`..`hubs`; Parte 2: `legal`..`redact`; Parte 3: `referential`..`tools`).

## Convenções de Codificação JSON

1. **Higiene de strings**: UTF-8 puro; **zero** tags HTML (`<...>`), **zero** entidades HTML (`&...;`) e **zero** tokens `printf` (`%s`, `%d`).
2. **Strings, `char` e coleções**:
   - `&'static str` e `String` → string JSON simples.
   - `char` → string JSON de 1 caractere (ex.: `"."` para separador de milhares em `pt-BR`).
   - `[&'static str; N]` e `&'static [&'static str]` → array JSON de strings (com tamanho fixo `N` quando aplicável).
   - `&'static [(&'static str, &'static str)]` → array JSON de pares `[chave, valor]`.
3. **Rich text (`Run` e `Block`)**:
   - Em `packages/lj-web/src/i18n/mod.rs:273-282`, `Run` define 8 variantes em tupla:
     - `Text|Strong|Em|Code` (`1` argumento) → `{"type": "Text"|"Strong"|"Em"|"Code", "text": "..."}`
     - `Link|Local|Download` (`2` argumentos `(href, label)`) → `{"type": "Link"|"Local"|"Download", "label": "...", "href": "..."}`
     - `File` (`2` argumentos `(path, label)` — índice `0` é `path`, índice `1` é `label`) → `{"type": "File", "label": "...", "path": "..."}`
   - `Block` (`packages/lj-web/src/i18n/legal.rs:22-26`):
     - `Para` → `{"type": "Para", "runs": [...]}`
     - `List` / `Address` → `{"type": "List"|"Address", "items": [[...], ...]}`
4. **Funções e tabelas de `match`**:
   - `fn(...) -> String` simples → `{"kind": "fn", "params": [...], "template": "... {param} ..."}`.
   - `fn(...) -> String` com pluralização ou ramificação (`0`/`1`/`other`, `some`/`none`, `page_gt_1`/`default`) → `{"kind": "fn_arms", "params": [...], "arms": {"...": "..."}}`.
   - `fn(&str | Enum) -> ...` (tabelas de lookup) → `{"kind": "match", "params": [...], "returns_option": true|false, "arms": {"CHAVE": "..."}, "default": "..." | null}`, cobrindo a união completa das chaves de `fr/`, `de/` e `nl/`.

## Verificação

```bash
PYTHONPATH=. UV_OFFLINE=1 uv run --offline --python 3.12 --with pytest --with pyyaml --with jsonschema \
  python -m overlay.locales.schema_extract --check
```
