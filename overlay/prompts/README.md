# `overlay/prompts` — Prompts pt-BR do Justiça Livre (M3.4 / S8)

Módulo Python 3.12 puro (apenas biblioteca padrão) que fornece os templates de prompt em português do Brasil (`pt-BR`), seus metadados (`manifest.json`) e uma API segura de carregamento e renderização para o pipeline de resposta (`overlay/loader/`) e para a suíte de avaliação/segurança (`overlay/eval/`).

## Zero Dependência em Tempo de Execução de `overlay/locales/`

`overlay/prompts/` **não importa** `overlay.locales` nem lê arquivos de `overlay/locales/pt-BR/` em tempo de execução. Em vez disso, cada template declara placeholders explícitos e `manifest.json` documenta o mapeamento declarativo para as chaves `jl.*` que os chamadores downstream (S7/S10) devem injetar.

## Inventário de Arquivos

| Arquivo | Função |
| --- | --- |
| `__init__.py` | Loader/renderer stdlib-only (`load_manifest`, `list_prompts`, `get_prompt_meta`, `load_prompt`, `extract_placeholders`, `render_template`, `render_prompt`) |
| `manifest.json` | Contrato de metadados (`schema_version: "1.1.0"`, `language: "pt-BR"`, placeholders obrigatórios, chaves `jl.*` referenciadas e regras) |
| `system_qa.txt` | Prompt principal de Q&A cidadã em linguagem simples pt-BR, com citações canônicas, citações literais, data de vigência (`effective_from`/`as_of`), aviso legal obrigatório e recusa com encaminhamento |
| `refusal_advice.txt` | Template dedicado para recusa de aconselhamento jurídico personalizado e encaminhamento à **Defensoria Pública**, **OAB** e **PROCON-SP** |
| `temporal_grounding.txt` | Template dedicado de ancoragem temporal cobrindo os 5 status (`in_force`, `superseded`, `not_yet_in_force`, `history: unavailable`/`unknown`, `revoked`) |
| `tests/test_prompts.py` | Suíte pytest standalone offline (`AC-8.2`, `AC-8.4`, paridade de placeholders, segurança single-pass, zero dependência externa) |

## API Python

```python
from overlay.prompts import (
    PROMPTS_DIR,
    MANIFEST_PATH,
    PromptError,
    PromptNotFoundError,
    PromptManifestError,
    PromptRenderError,
    load_manifest,
    list_prompts,
    get_prompt_meta,
    load_prompt,
    extract_placeholders,
    render_template,
    render_prompt,
)
```

- `load_manifest(path: Path | None = None) -> dict[str, Any]`: lê e valida `manifest.json` (UTF-8), levantando `PromptManifestError` se inválido.
- `list_prompts() -> tuple[str, ...]`: retorna os IDs registrados (`"system_qa"`, `"refusal_advice"`, `"temporal_grounding"`).
- `get_prompt_meta(name: str) -> dict[str, Any]`: retorna os metadados do prompt (aceita sufixo `.txt` opcional se o ID base existir no manifesto; rejeita nomes desconhecidos ou path traversal com `PromptNotFoundError`).
- `load_prompt(name: str) -> str`: carrega o texto UTF-8 do template registrado (rejeita caminhos arbitrários com `PromptNotFoundError`).
- `extract_placeholders(template: str) -> set[str]`: valida a sintaxe via `string.Formatter().parse()`, rejeitando campos posicionais, atributos, conversões, format specs ou chaves soltas com `PromptRenderError`.
- `render_template(...)` e `render_prompt(name, /, *, strict=False, **kwargs)`: validam ausência ou valores `None` (levantando `PromptRenderError`), realizam substituição em passada única (imune a chaves `{...}` ou barras `\` dentro dos valores injetados) e, com `strict=True`, rejeitam argumentos extras não declarados.

## Mapeamento de Placeholders para Chaves `jl.*`

| Placeholder | Prompt(s) | Chave(s) `jl.*` |
| --- | --- | --- |
| `{disclaimer}` | `system_qa`, `refusal_advice` | `jl.disclaimer.short`, `jl.disclaimer.full`, `jl.disclaimer.verification` |
| `{referrals}` | `system_qa`, `refusal_advice` | `jl.referral.intro`, `jl.referral.defensoria_publica`, `jl.referral.oab`, `jl.referral.procon_sp` |
| `{temporal_superseded}` | `system_qa`, `temporal_grounding` | `jl.temporal.superseded` |
| `{temporal_not_yet_in_force}` | `system_qa`, `temporal_grounding` | `jl.temporal.not_yet_in_force` |
| `{temporal_history_unavailable}` | `system_qa`, `temporal_grounding` | `jl.temporal.history_unavailable` |

Os placeholders de `refusal_advice` (`question`, `disclaimer`, `referrals`) e de `temporal_grounding` (`as_of`, `temporal_superseded`, `temporal_not_yet_in_force`, `temporal_history_unavailable`) são subconjuntos estritos dos 9 placeholders de `system_qa`, permitindo compartilhar um único dicionário de contexto entre todos os templates.

## Regras Temporais (`DL-1`..`DL-7` / `AC-8.4`)

- **`in_force` (`history: verified`)**: único status que pode ser apresentado como lei vigente em `{as_of}` (ex.: `DL-2` LGPD art. 52 em `2021-08-01`; `DL-4` LC SP 863/1999 em `2003-07-27`; `DL-6` Lei Mun. SP 13.392/2002 em `2023-01-01`). Exige declarar `effective_from`.
- **`superseded`**: redação substituída posteriormente (ex.: `DL-3` em `2003-07-26`; `DL-5` R$ 897,50 em `2022-12-31`). Exige informar `effective_from`–`effective_to`, incluir `{temporal_superseded}` e proíbe apresentar como vigente hoje.
- **`not_yet_in_force`**: termo inicial futuro verificado por cláusula de vigência (ex.: `DL-1` LGPD art. 52 em `2021-07-31`, antes de `2021-08-01`). Exige incluir `{temporal_not_yet_in_force}` e proíbe apresentar como vigente em `{as_of}`.
- **`history: unavailable` / `unknown`**: ausência de evidência histórica ou de cláusula de vigência na fonte (ex.: `DL-7` republicação parcial do art. 52 sem o art. 65). Exige incluir `{temporal_history_unavailable}`, proíbe afirmar `in_force` e proíbe confundir com `not_yet_in_force` ou inventar datas futuras.
- **`revoked`**: norma ou dispositivo revogado; proibido apresentar como lei vigente em `{as_of}`.

## Execução dos Testes Offline

```bash
# A partir da raiz do repositório (com dependências completas do Makefile)
PYTHONPATH=. UV_OFFLINE=1 JL_FIXED_NOW=2026-12-02T00:00:00Z \
  uv run --offline --python 3.12 --with pytest --with pyyaml --with jsonschema \
  pytest -v overlay/prompts/tests

# A partir de overlay/ (espelhando make -C overlay test, apenas com pytest)
(cd overlay && PYTHONPATH=.. UV_OFFLINE=1 JL_FIXED_NOW=2026-12-02T00:00:00Z \
  uv run --offline --python 3.12 --with pytest pytest -v prompts/tests)
```
