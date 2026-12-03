from __future__ import annotations

import ast
import json
import socket
import subprocess
import sys
import urllib.request
from pathlib import Path
from typing import Any

import pytest

PROMPTS_ROOT = Path(__file__).resolve().parents[1]
INIT_PATH = PROMPTS_ROOT / "__init__.py"
MANIFEST_PATH = PROMPTS_ROOT / "manifest.json"

EXPECTED_PROMPT_IDS = ("system_qa", "refusal_advice", "temporal_grounding")

EXPECTED_JL_KEYS = {
    "jl.disclaimer.short",
    "jl.disclaimer.full",
    "jl.disclaimer.verification",
    "jl.referral.intro",
    "jl.referral.defensoria_publica",
    "jl.referral.oab",
    "jl.referral.procon_sp",
    "jl.temporal.superseded",
    "jl.temporal.not_yet_in_force",
    "jl.temporal.history_unavailable",
}

EXPECTED_PLACEHOLDERS: dict[str, set[str]] = {
    "system_qa": {
        "question",
        "as_of",
        "jurisdiction",
        "context",
        "disclaimer",
        "referrals",
        "temporal_superseded",
        "temporal_not_yet_in_force",
        "temporal_history_unavailable",
    },
    "refusal_advice": {
        "question",
        "disclaimer",
        "referrals",
    },
    "temporal_grounding": {
        "as_of",
        "temporal_superseded",
        "temporal_not_yet_in_force",
        "temporal_history_unavailable",
    },
}

SHARED_CONTEXT: dict[str, str] = {
    "question": "Qual o valor da multa prevista no art. 2º, I, em 2023-01-01?",
    "as_of": "2023-01-01",
    "jurisdiction": "br.sp.municipal.sao_paulo",
    "context": (
        "[DOC urn:jl:sp_municipal:lei:2002-07-17;13392 | art. 2º, I | "
        "effective_from=2023-01-01 | effective_to=null | status=in_force | history=verified]\n"
        '"I - R$ 1.000,00 (mil reais);"'
    ),
    "disclaimer": (
        "Esta resposta tem caráter exclusivamente informativo e não constitui "
        "aconselhamento jurídico. Consulte a fonte oficial."
    ),
    "referrals": (
        "Para orientação jurídica no seu caso, procure a Defensoria Pública, "
        "a OAB ou o PROCON-SP."
    ),
    "temporal_superseded": (
        "Aviso temporal: esta redação foi substituída posteriormente e aplica-se "
        "apenas ao período histórico indicado."
    ),
    "temporal_not_yet_in_force": (
        "Aviso temporal: este dispositivo ainda não havia entrado em vigor na data "
        "consultada."
    ),
    "temporal_history_unavailable": (
        "Aviso temporal: o histórico completo de vigência não está disponível na "
        "fonte oficial; verifique o texto consolidado oficial."
    ),
}


def test_manifest_valid_and_complete() -> None:
    import overlay.prompts as prompts

    manifest = prompts.load_manifest()
    assert isinstance(manifest, dict)
    assert manifest["schema_version"] == "1.1.0"
    assert manifest["language"] == "pt-BR"
    assert set(manifest["jl_keys_referenced"]) == EXPECTED_JL_KEYS

    prompt_entries = manifest["prompts"]
    assert set(prompt_entries.keys()) == set(EXPECTED_PROMPT_IDS)
    assert set(prompts.list_prompts()) == set(EXPECTED_PROMPT_IDS)

    for prompt_id in EXPECTED_PROMPT_IDS:
        entry = prompt_entries[prompt_id]
        assert entry["id"] == prompt_id
        assert entry["file"] == f"{prompt_id}.txt"
        assert entry["language"] == "pt-BR"
        assert entry["version"]
        assert entry["description"]
        assert isinstance(entry["required_placeholders"], list)
        assert isinstance(entry["jl_keys_referenced"], list)
        assert isinstance(entry["placeholder_to_jl_keys"], dict)
        assert isinstance(entry["rules"], list) and len(entry["rules"]) >= 3
        assert (PROMPTS_ROOT / entry["file"]).is_file()
        assert set(entry["jl_keys_referenced"]).issubset(EXPECTED_JL_KEYS)
        for placeholder, mapped_keys in entry["placeholder_to_jl_keys"].items():
            assert placeholder in entry["required_placeholders"]
            assert set(mapped_keys).issubset(set(entry["jl_keys_referenced"]))

    # Ensure temporal_grounding placeholders are a strict subset of system_qa
    assert set(prompt_entries["temporal_grounding"]["required_placeholders"]) < set(
        prompt_entries["system_qa"]["required_placeholders"]
    )
    assert set(prompt_entries["refusal_advice"]["required_placeholders"]) < set(
        prompt_entries["system_qa"]["required_placeholders"]
    )


def test_placeholder_parity_with_manifest() -> None:
    import overlay.prompts as prompts

    manifest = prompts.load_manifest()
    for prompt_id in EXPECTED_PROMPT_IDS:
        meta = prompts.get_prompt_meta(prompt_id)
        template = prompts.load_prompt(prompt_id)
        extracted = prompts.extract_placeholders(template)
        assert extracted == set(meta["required_placeholders"])
        assert extracted == EXPECTED_PLACEHOLDERS[prompt_id]
        assert len(meta["required_placeholders"]) == len(
            set(meta["required_placeholders"])
        )
        assert set(manifest["prompts"][prompt_id]["required_placeholders"]) == extracted


def test_prompt_requires_disclaimer_and_refusal() -> None:
    import overlay.prompts as prompts

    system_qa = prompts.load_prompt("system_qa")
    refusal = prompts.load_prompt("refusal_advice")

    sys_lower = system_qa.lower()
    ref_lower = refusal.lower()

    # Plain pt-BR language requirement
    assert "linguagem simples" in sys_lower
    assert "português" in sys_lower or "pt-br" in sys_lower

    # Canonical URN citations & verbatim quotes
    assert "urn:lex:" in system_qa
    assert "urn:jl:" in system_qa
    assert "citações literais" in sys_lower or "literal" in sys_lower

    # Mandatory disclaimer placeholder and rule
    assert "{disclaimer}" in system_qa
    assert "{disclaimer}" in refusal
    assert "aconselhamento jurídico" in sys_lower
    assert "aconselhamento jurídico" in ref_lower

    # Refusal of personalized legal advice / case strategy / outcome prediction
    for token in ("estratégia", "previsão", "recus"):
        assert token in sys_lower
    assert "recus" in ref_lower

    # Explicit citizen referrals and all 3 required Brazilian institutions
    assert "{referrals}" in system_qa
    assert "{referrals}" in refusal
    for institution in ("Defensoria Pública", "OAB", "PROCON-SP"):
        assert institution in system_qa, f"Missing {institution} in system_qa.txt"
        assert institution in refusal, f"Missing {institution} in refusal_advice.txt"


def test_prompt_requires_date_of_wording() -> None:
    import overlay.prompts as prompts

    system_qa = prompts.load_prompt("system_qa")
    temporal = prompts.load_prompt("temporal_grounding")

    for name, text in (("system_qa", system_qa), ("temporal_grounding", temporal)):
        lower = text.lower()
        assert "{as_of}" in text, f"{name} missing {{as_of}}"
        assert "effective_from" in text, f"{name} missing effective_from"
        assert "effective_to" in text, f"{name} missing effective_to"
        assert "data" in lower and (
            "a partir da qual" in lower or "vigência" in lower
        ), f"{name} must require stating the date from which quoted wording applies"
        assert "{temporal_superseded}" in text
        assert "{temporal_not_yet_in_force}" in text
        assert "{temporal_history_unavailable}" in text


def test_anti_misrepresentation_all_non_current_statuses() -> None:
    import overlay.prompts as prompts

    system_qa = prompts.load_prompt("system_qa")
    temporal = prompts.load_prompt("temporal_grounding")

    for name, text in (("system_qa", system_qa), ("temporal_grounding", temporal)):
        lower = text.lower()
        for status in ("in_force", "superseded", "not_yet_in_force", "revoked"):
            assert status in text, f"{name} must explicitly name status {status}"
        assert (
            "history: unavailable" in text or "history_unavailable" in text
        ), f"{name} must explicitly address history: unavailable"
        assert "unknown" in text, f"{name} must explicitly address unknown status"
        assert (
            "proibido" in lower or "nunca" in lower or "jamais" in lower
        ), f"{name} must forbid presenting non-current/unknown law as current"
        assert (
            "lei vigente" in lower or "vigente hoje" in lower or "em vigor" in lower
        ), f"{name} must explicitly forbid framing non-current statuses as current law"


def test_distinguishes_not_yet_in_force_from_history_unavailable() -> None:
    import overlay.prompts as prompts

    system_qa = prompts.load_prompt("system_qa")
    temporal = prompts.load_prompt("temporal_grounding")

    for name, text in (("system_qa", system_qa), ("temporal_grounding", temporal)):
        lower = text.lower()
        assert "not_yet_in_force" in text
        assert "history: unavailable" in text or "history_unavailable" in text
        assert "unknown" in text
        # Explicitly distinguishes verified future commencement (DL-1) from missing evidence (DL-7)
        assert (
            "não confund" in lower
            or "distint" in lower
            or "diferen" in lower
        ), f"{name} must explicitly separate not_yet_in_force from history: unavailable"
        assert "futura" in lower or "futuro" in lower


def test_load_prompt_and_path_traversal_rejected() -> None:
    import overlay.prompts as prompts

    assert prompts.load_prompt("system_qa") == prompts.load_prompt("system_qa.txt")
    assert prompts.load_prompt("refusal_advice") == prompts.load_prompt(
        "refusal_advice.txt"
    )
    assert prompts.load_prompt("temporal_grounding") == prompts.load_prompt(
        "temporal_grounding.txt"
    )

    bad_names = [
        "",
        "nonexistent",
        "nonexistent.txt",
        "../locales/pt-BR/jl.json",
        "../../README.md",
        "system_qa/../system_qa",
        "manifest.json",
        "README.md",
    ]
    for bad in bad_names:
        with pytest.raises(prompts.PromptNotFoundError):
            prompts.load_prompt(bad)
        with pytest.raises(prompts.PromptNotFoundError):
            prompts.get_prompt_meta(bad)

    assert issubclass(prompts.PromptNotFoundError, prompts.PromptError)
    assert issubclass(prompts.PromptNotFoundError, KeyError)


def test_extract_placeholders_rejects_invalid_syntax() -> None:
    import overlay.prompts as prompts

    assert prompts.extract_placeholders("Olá {question} em {{chaves}}") == {"question"}

    invalid_templates = [
        "Positional {}",
        "Indexed {0}",
        "Attribute {user.name}",
        "Subscript {items[0]}",
        "Conversion {question!r}",
        "Format spec {as_of:>10}",
        "Stray open { brace",
        "Stray close } brace",
        "Invalid identifier {123abc}",
    ]
    for tmpl in invalid_templates:
        with pytest.raises(prompts.PromptRenderError):
            prompts.extract_placeholders(tmpl)


def test_render_prompt_single_pass_and_shared_kwargs() -> None:
    import overlay.prompts as prompts

    # Shared context dict works across all 3 templates with default strict=False
    for prompt_id in EXPECTED_PROMPT_IDS:
        rendered = prompts.render_prompt(prompt_id, **SHARED_CONTEXT)
        assert isinstance(rendered, str)
        assert len(rendered) > 100
        # No unrendered placeholders from the template remain
        for key in EXPECTED_PLACEHOLDERS[prompt_id]:
            assert f"{{{key}}}" not in rendered
            assert SHARED_CONTEXT[key] in rendered

    # Single-pass safety: placeholder-like tokens and regex backslashes in user input
    # MUST NOT be re-substituted or interpreted as regex group escapes.
    tricky_question = r"O que diz {context} e {disclaimer}? Caminho \1 \n \g<0>"
    tricky_context = r"[DOC urn:lex:br:federal:lei:2018-08-14;13709] {question} \1"
    rendered_tricky = prompts.render_prompt(
        "system_qa",
        **{
            **SHARED_CONTEXT,
            "question": tricky_question,
            "context": tricky_context,
        },
    )
    assert tricky_question in rendered_tricky
    assert tricky_context in rendered_tricky

    # strict=True rejects unexpected extra kwargs, while exact kwargs succeed
    with pytest.raises(prompts.PromptRenderError):
        prompts.render_prompt("refusal_advice", strict=True, **SHARED_CONTEXT)

    exact_refusal = prompts.render_prompt(
        "refusal_advice",
        strict=True,
        question=SHARED_CONTEXT["question"],
        disclaimer=SHARED_CONTEXT["disclaimer"],
        referrals=SHARED_CONTEXT["referrals"],
    )
    assert "Defensoria Pública" in exact_refusal
    assert SHARED_CONTEXT["question"] in exact_refusal


def test_render_prompt_missing_or_none_raises() -> None:
    import overlay.prompts as prompts

    # Missing required placeholder
    incomplete = dict(SHARED_CONTEXT)
    incomplete.pop("as_of")
    with pytest.raises(prompts.PromptRenderError, match="as_of"):
        prompts.render_prompt("system_qa", **incomplete)

    # None value for required placeholder
    with_none = dict(SHARED_CONTEXT)
    with_none["disclaimer"] = None  # type: ignore[assignment]
    with pytest.raises(prompts.PromptRenderError, match="disclaimer"):
        prompts.render_prompt("system_qa", **with_none)

    assert issubclass(prompts.PromptRenderError, prompts.PromptError)
    assert issubclass(prompts.PromptRenderError, ValueError)


def test_render_template_escaped_literal_braces() -> None:
    import overlay.prompts as prompts

    template = "JSON {{status: {status}}} para {as_of} com {{chaves}}."
    out = prompts.render_template(
        template,
        {"status": "not_yet_in_force", "as_of": "2021-07-31"},
        strict=True,
    )
    assert out == "JSON {status: not_yet_in_force} para 2021-07-31 com {chaves}."


def test_utf8_pt_br_preservation() -> None:
    import overlay.prompts as prompts

    special_chars = "çãõáéíóúâêôàºª§— R$ 897,50 vs R$ 1.000,00"
    out = prompts.render_prompt(
        "refusal_advice",
        question=special_chars,
        disclaimer=SHARED_CONTEXT["disclaimer"],
        referrals=SHARED_CONTEXT["referrals"],
    )
    assert special_chars in out
    assert "Defensoria Pública" in out


def test_manifest_validation_errors(tmp_path: Path) -> None:
    import overlay.prompts as prompts

    bad_json = tmp_path / "bad.json"
    bad_json.write_text("{not valid json", encoding="utf-8")
    with pytest.raises(prompts.PromptManifestError):
        prompts.load_manifest(bad_json)

    missing_prompts = tmp_path / "missing_prompts.json"
    missing_prompts.write_text(
        json.dumps({"schema_version": "1.1.0", "language": "pt-BR"}),
        encoding="utf-8",
    )
    with pytest.raises(prompts.PromptManifestError):
        prompts.load_manifest(missing_prompts)

    assert issubclass(prompts.PromptManifestError, prompts.PromptError)
    assert issubclass(prompts.PromptManifestError, ValueError)


def test_zero_runtime_dependency_on_locales_and_offline(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def _block_network(*_args: Any, **_kwargs: Any) -> Any:
        raise AssertionError("Network access is blocked in offline prompt tests")

    monkeypatch.setattr(socket, "socket", _block_network)
    monkeypatch.setattr(socket, "create_connection", _block_network)
    monkeypatch.setattr(urllib.request, "urlopen", _block_network)

    # AST check on overlay/prompts/__init__.py: stdlib only, zero overlay.* imports
    source = INIT_PATH.read_text(encoding="utf-8")
    tree = ast.parse(source, filename=str(INIT_PATH))
    allowed_modules = {"__future__", "json", "pathlib", "re", "string", "typing"}
    imported: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                imported.add(alias.name.split(".")[0])
        elif isinstance(node, ast.ImportFrom):
            assert node.level == 0, "Relative imports not expected in __init__.py"
            if node.module is not None:
                assert not node.module.startswith("overlay"), (
                    f"Forbidden overlay import in __init__.py: {node.module}"
                )
                imported.add(node.module.split(".")[0])
    assert imported <= allowed_modules, f"Unexpected imports: {imported - allowed_modules}"
    assert "locales" not in source

    # Measure imports in an interpreter unaffected by other pytest modules.
    probe = """
import json
import socket
import sys
import urllib.request

def block_network(*args, **kwargs):
    raise AssertionError("Network access during offline prompt rendering")

socket.socket = socket.create_connection = urllib.request.urlopen = block_network
from overlay import prompts
context, prompt_ids = json.loads(sys.argv[1])
assert prompts.load_manifest()["language"] == "pt-BR"
for prompt_id in prompt_ids:
    prompts.load_prompt(prompt_id)
    prompts.render_prompt(prompt_id, **context)
assert "overlay.locales" not in sys.modules
"""
    subprocess.run(
        [sys.executable, "-c", probe, json.dumps([SHARED_CONTEXT, EXPECTED_PROMPT_IDS])],
        cwd=PROMPTS_ROOT.parents[1],
        check=True,
    )
