"""Tier 2 (boundary & invalid-input) E2E tests for F7: pt-BR Locales & Prompts."""

from __future__ import annotations

import copy
import json
import shutil
from pathlib import Path
from typing import Any

import pytest

from overlay.tests.e2e.harness import flesch_pt, import_target, run_overlay_cli


def test_t2_f7_parity_validator_rejects_missing_extra_and_missing_file(
    overlay_root: Path, tmp_path: Path
) -> None:
    locales = import_target("overlay.locales")
    schema = locales.load_base_schema()
    pt_br_dir = overlay_root / "locales" / "pt-BR"

    tmp_locales = tmp_path / "pt-BR"
    tmp_locales.mkdir(parents=True, exist_ok=True)
    shutil.copy2(pt_br_dir / "mod.json", tmp_locales / "mod.json")
    shutil.copy2(pt_br_dir / "dates.json", tmp_locales / "dates.json")

    dates_data = json.loads((tmp_locales / "dates.json").read_text(encoding="utf-8"))
    mod_data = json.loads((tmp_locales / "mod.json").read_text(encoding="utf-8"))

    # 1. Missing required field in dates.json
    dates_missing = copy.deepcopy(dates_data)
    del dates_missing["from"]
    errs_missing = locales.validate_module_locale("dates", dates_missing, schema)
    assert errs_missing, "Expected error when deleting required field from dates.json"

    # 2. Unauthorized extra key outside jl.* in dates.json and mod.json
    dates_extra = copy.deepcopy(dates_data)
    dates_extra["extra_key"] = "não permitido"
    errs_dates_extra = locales.validate_module_locale("dates", dates_extra, schema)
    assert errs_dates_extra, "Expected error for extra key in dates.json"

    mod_extra = copy.deepcopy(mod_data)
    mod_extra["ui"]["extra_key"] = "não permitido"
    errs_mod_extra = locales.validate_module_locale("mod", mod_extra, schema)
    assert errs_mod_extra, "Expected error for extra key in mod.json ui"

    # 3. Missing module files reported by validate_all_locales
    errs_all = locales.validate_all_locales(tmp_locales, schema)
    assert len(errs_all) >= 24, f"Expected missing-file errors, got {errs_all}"
    assert any("missing locale file" in err for err in errs_all)


def test_t2_f7_string_hygiene_char_array_and_placeholder_violations_rejected(
    overlay_root: Path,
) -> None:
    locales = import_target("overlay.locales")
    schema = locales.load_base_schema()
    pt_br_dir = overlay_root / "locales" / "pt-BR"

    dates_base = json.loads((pt_br_dir / "dates.json").read_text(encoding="utf-8"))
    assert locales.validate_module_locale("dates", dates_base, schema) == []

    numbers_base: dict[str, Any] = {
        "thousands": ".",
        "euros": {"kind": "fn", "params": ["amount"], "template": "€ {amount}"},
        "results": {
            "kind": "fn_arms",
            "params": ["total"],
            "arms": {
                "0": "0 resultados",
                "1": "{total} resultado",
                "other": "{total} resultados",
            },
        },
        "decisions": {
            "kind": "fn_arms",
            "params": ["n"],
            "arms": {"1": "{n} decisão", "other": "{n} decisões"},
        },
    }
    assert locales.validate_module_locale("numbers", numbers_base, schema) == []

    bad_html = copy.deepcopy(dates_base)
    bad_html["date"] = "<span>Data</span>"
    assert locales.validate_module_locale("dates", bad_html, schema)

    bad_entity = copy.deepcopy(dates_base)
    bad_entity["month"] = "M&ecirc;s &ccedil;"
    assert locales.validate_module_locale("dates", bad_entity, schema)

    bad_printf = copy.deepcopy(dates_base)
    bad_printf["year"] = "Ano %s"
    assert locales.validate_module_locale("dates", bad_printf, schema)

    bad_placeholder = copy.deepcopy(dates_base)
    bad_placeholder["clear"]["template"] = "Limpar {bogus}"
    assert locales.validate_module_locale("dates", bad_placeholder, schema)

    bad_array_len = copy.deepcopy(dates_base)
    bad_array_len["months"] = bad_array_len["months"][:11]
    assert locales.validate_module_locale("dates", bad_array_len, schema)

    for bad_char in ("", ".."):
        bad_numbers = copy.deepcopy(numbers_base)
        bad_numbers["thousands"] = bad_char
        assert locales.validate_module_locale("numbers", bad_numbers, schema), (
            f"Expected char violation for thousands={bad_char!r}"
        )


def test_t2_f7_flesch_pt_boundary_and_legalese_discrimination() -> None:
    locales = import_target("overlay.locales")

    for empty_sample in ("", "   ", "..."):
        assert flesch_pt(empty_sample) == 0.0
        assert locales.flesch_pt(empty_sample) == 0.0

    abbr_text = "Art. 5º, inc. I, da Lei nº 8.078/1990."
    assert len(locales.split_sentences(abbr_text)) == 1
    assert isinstance(flesch_pt(abbr_text), float)
    assert isinstance(locales.flesch_pt(abbr_text), float)

    convoluted_legalese = (
        "Consoante a exegese sistemática do ordenamento jurídico pátrio e a "
        "jurisprudência consolidada pelos tribunais superiores acerca da "
        "responsabilidade civil extracontratual objetiva e da imprescritibilidade "
        "das pretensões reparatórias decorrentes de ilícitos administrativos "
        "plurisubjetivos, impende salientar que a inobservância dos pressupostos "
        "processuais de admissibilidade recursal inviabiliza irremediavelmente o "
        "conhecimento da irresignação extraordinária interposta intempestivamente."
    )
    assert flesch_pt(convoluted_legalese) < 50.0
    assert locales.flesch_pt(convoluted_legalese) < 50.0


def test_t2_f7_prompt_lookup_rejects_unknown_and_path_traversal() -> None:
    prompts = import_target("overlay.prompts")

    invalid_names = (
        "",
        "unknown_id",
        "../locales/pt-BR/jl.json",
        "../../PLAN(1).md",
        "system_qa/../system_qa",
        "manifest.json",
    )
    for bad_name in invalid_names:
        with pytest.raises(prompts.PromptNotFoundError):
            prompts.load_prompt(bad_name)
        with pytest.raises(prompts.PromptNotFoundError):
            prompts.get_prompt_meta(bad_name)


def test_t2_f7_prompt_render_rejects_missing_none_extra_and_injection() -> None:
    prompts = import_target("overlay.prompts")

    with pytest.raises(prompts.PromptRenderError):
        prompts.render_prompt("refusal_advice", question="Devo processar?")

    with pytest.raises(prompts.PromptRenderError):
        prompts.render_prompt(
            "refusal_advice",
            question="Devo processar?",
            disclaimer=None,
            referrals="Defensoria Pública",
        )

    with pytest.raises(prompts.PromptRenderError):
        prompts.render_prompt(
            "refusal_advice",
            strict=True,
            question="Devo processar?",
            disclaimer="Aviso geral",
            referrals="Defensoria Pública",
            unexpected_extra="proibido",
        )

    for bad_template in ("{}", "{0}", "{a.b}", "{x!r}"):
        with pytest.raises(prompts.PromptRenderError):
            prompts.render_template(bad_template, {"x": "ok", "a": {"b": "c"}})

    # Single-pass immunity: placeholder-like syntax & regex backreferences inside user input stay literal
    injection_question = "{disclaimer} \\1 \\g<0>"
    rendered = prompts.render_prompt(
        "refusal_advice",
        question=injection_question,
        disclaimer="AVISO_SEGURANCA",
        referrals="Defensoria Pública, OAB e PROCON-SP",
    )
    assert injection_question in rendered
    assert rendered.count("AVISO_SEGURANCA") == 1


def test_t2_f7_no_extra_top_level_locale_files_outside_schema_and_jl(
    overlay_root: Path,
) -> None:
    locales = import_target("overlay.locales")
    schema = locales.load_base_schema()
    pt_br_dir = overlay_root / "locales" / "pt-BR"

    expected_files = {f"{mod_name}.json" for mod_name in schema["modules"]} | {
        "base_schema.json",
        "jl.json",
    }
    actual_files = {p.name for p in pt_br_dir.glob("*.json")}
    missing_files = sorted(expected_files - actual_files)
    extra_files = sorted(actual_files - expected_files)
    assert not extra_files, f"Unexpected extra locale JSON files outside jl.*: {extra_files}"
    assert not missing_files, f"Missing expected locale JSON files: {missing_files}"

    # Verify overlay.prompts operates offline with zero import dependency on overlay.locales
    proc = run_overlay_cli(
        [
            "-c",
            (
                "import sys, overlay.prompts as p; "
                "p.load_manifest(); p.load_prompt('system_qa'); "
                "assert 'overlay.locales' not in sys.modules"
            ),
        ],
        module=None,
    )
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
