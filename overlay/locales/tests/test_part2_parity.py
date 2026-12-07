"""Parity, schema, and semantic validation tests for Part 2 pt-BR locales."""

from __future__ import annotations

import copy
import json
from typing import Any

import jsonschema
import pytest

from overlay.locales import (
    PART_2_MODULES,
    PT_BR_DIR,
    build_module_json_schema,
    load_base_schema,
    load_jl,
    load_locale,
    validate_module_locale,
)

EXPECTED_PART_2_FIELD_COUNTS = {
    "legal": 9,
    "mcp_guide": 39,
    "norm": 168,
    "notices": 77,
    "numbers": 4,
    "open_source": 15,
    "profile": 35,
    "provenance": 12,
    "quantum": 72,
    "redact": 92,
}


def _iter_translated_strings(obj: Any, *, _in_match_arms: bool = False) -> list[str]:
    """Collect translated UI strings, excluding match keys and Run href/path targets."""
    strings: list[str] = []
    if isinstance(obj, str):
        strings.append(obj)
    elif isinstance(obj, list):
        for item in obj:
            strings.extend(_iter_translated_strings(item))
    elif isinstance(obj, dict):
        # Run objects: skip href/path URLs or route strings
        run_type = obj.get("type")
        if run_type in ("Link", "Local", "Download") and "label" in obj and "href" in obj:
            strings.extend(_iter_translated_strings(obj["label"]))
            return strings
        if run_type == "File" and "label" in obj and "path" in obj:
            strings.extend(_iter_translated_strings(obj["label"]))
            return strings

        # Match objects: keys of "arms" are source/protocol keys, values are translated
        if obj.get("kind") == "match" and isinstance(obj.get("arms"), dict):
            for arm_val in obj["arms"].values():
                strings.extend(_iter_translated_strings(arm_val))
            if obj.get("default") is not None:
                strings.extend(_iter_translated_strings(obj["default"]))
            return strings

        for key, val in obj.items():
            if key in ("kind", "params", "returns_option"):
                continue
            strings.extend(_iter_translated_strings(val))
    return strings


def test_part2_field_and_struct_counts() -> None:
    schema = load_base_schema()
    assert len(PART_2_MODULES) == 10
    assert set(PART_2_MODULES) == set(EXPECTED_PART_2_FIELD_COUNTS.keys())

    total_fields = 0
    total_structs = 0
    for module in PART_2_MODULES:
        mod_info = schema["modules"][module]
        assert mod_info["part"] == 2
        assert mod_info["pub_field_count"] == EXPECTED_PART_2_FIELD_COUNTS[module]
        total_fields += mod_info["pub_field_count"]
        total_structs += len(mod_info["structs"])

    assert total_fields == 523
    assert total_structs == 14
    assert schema["summary"]["part_counts"]["2"] == 523


@pytest.mark.parametrize("module", PART_2_MODULES)
def test_part2_module_parity_and_jsonschema(module: str) -> None:
    raw = (PT_BR_DIR / f"{module}.json").read_bytes()
    assert not raw.startswith(b"\xef\xbb\xbf"), f"{module}.json must not contain a UTF-8 BOM"
    json.loads(raw.decode("utf-8"))

    schema = load_base_schema()
    data = load_locale(module, lang="pt-BR")

    errors = validate_module_locale(module, data, schema)
    assert errors == [], f"{module}.json failed parity validation: {errors}"

    module_json_schema = build_module_json_schema(module, schema)
    jsonschema.Draft202012Validator.check_schema(module_json_schema)
    jsonschema.validate(instance=data, schema=module_json_schema)


def test_part2_legal_semantic_checks() -> None:
    legal = load_locale("legal", lang="pt-BR")
    assert set(legal.keys()) == {"terms", "privacy", "notice"}
    for page_key in ("terms", "privacy", "notice"):
        page = legal[page_key]
        assert page["title"].endswith(" - Justiça Livre")
        assert page["heading"]
        assert page["in_force"]
        assert len(page["sections"]) >= 4

    block_types = {
        blk["type"]
        for page in legal.values()
        for sec in page["sections"]
        for blk in sec["blocks"]
    }
    assert block_types == {"Para", "List", "Address"}

    hrefs = {
        run["href"]
        for page in legal.values()
        for sec in page["sections"]
        for blk in sec["blocks"]
        for runs in (blk["runs"] if blk["type"] == "Para" else [r for item in blk["items"] for r in item])
        for run in ([runs] if isinstance(runs, dict) else runs)
        if run.get("type") in ("Local", "Link")
    }
    assert "/profile" in hrefs
    assert "/sources" in hrefs
    assert "/privacy" in hrefs
    assert "/open-source" in hrefs
    assert "https://github.com/librejustice/librejustice" in hrefs


def test_part2_mcp_guide_semantic_checks() -> None:
    mcp = load_locale("mcp_guide", lang="pt-BR")
    assert mcp["title"].endswith(" - Justiça Livre")
    assert "Justiça Livre" in mcp["install_prompt"]
    assert "https://github.com/librejustice/librejustice/blob/main/llms-install.md" in mcp["install_prompt"]
    assert any(
        run.get("type") == "Download"
        and run.get("href") == "/skills/legal-research.zip"
        and run.get("label") == "legal-research.zip"
        for run in mcp["claude_web_steps"][0]
    )
    assert any(
        run.get("type") == "Link"
        and run.get("href") == "https://github.com/librejustice/librejustice/blob/main/llms-install.md"
        for run in mcp["desktop_note"]
    )
    assert len(mcp["prompts"]) >= 5
    assert all("Justiça Livre" in p for p in mcp["prompts"])


def test_part2_norm_semantic_checks() -> None:
    norm = load_locale("norm", lang="pt-BR")
    assert norm["not_found_title"].endswith(" - Justiça Livre")
    assert norm["code_not_found_title"].endswith(" - Justiça Livre")
    assert norm["section_not_found_title"].endswith(" - Justiça Livre")
    assert norm["compare_not_found_title"].endswith(" - Justiça Livre")
    assert norm["compare_title"]["template"].endswith(" - Justiça Livre")
    assert "{num}" in norm["compare_title"]["template"]
    assert "{text}" in norm["compare_title"]["template"]

    # Match fields
    assert len(norm["article_status"]["arms"]) == 13
    assert norm["article_status"]["default"] is None
    assert len(norm["action_verb"]["arms"]) == 3
    assert norm["action_verb"]["default"] is None
    assert len(norm["journal_name"]["arms"]) == 11
    assert norm["journal_name"]["default"] == "{label}"

    # 4-arm section_count
    sc_arms = norm["section_count"]["arms"]
    assert set(sc_arms.keys()) == {"1_0", "other_0", "other_1", "other_other"}
    assert sc_arms["other_0"].format(in_force=3, n=3)
    assert sc_arms["other_1"].format(in_force=3, n=3)
    assert sc_arms["other_other"].format(in_force=3, repealed=2, n=3, m=2)

    # Inline concatenation spacing & preposition-safe place composition
    assert norm["applies_elsewhere"].startswith(" ") and norm["applies_elsewhere"].endswith(" ")
    assert norm["by"].endswith(" ")
    assert norm["in_force_text"].endswith(" ")
    assert norm["removed_from"].startswith(" ")
    assert norm["added_in"].startswith(" ")
    assert norm["start_undated"].startswith(" ")
    assert norm["end_computed"].startswith(" ")
    assert norm["preparatory_work"].startswith(",")
    assert norm["since_clause"]["template"].startswith(" ")
    assert norm["stops_on"]["template"].startswith(",")
    assert norm["read_from_place"]["template"].endswith(" ")
    assert norm["competing"]["template"].endswith(" ")
    assert "em {place}" not in norm["outside_window"]["template"]


def test_part2_notices_and_numbers_semantic_checks() -> None:
    notices = load_locale("notices", lang="pt-BR")
    assert notices["title"].endswith(" - Justiça Livre")
    assert notices["index_title"].endswith(" - Justiça Livre")
    assert notices["public_markets"] == "Licitações públicas"
    assert set(notices["department_title"]["arms"].keys()) == {"page_gt_1", "default"}
    assert notices["department_title"]["arms"]["default"].endswith(" - Justiça Livre")
    assert notices["department_title"]["arms"]["page_gt_1"].endswith(" - Justiça Livre")
    assert set(notices["lots"]["arms"].keys()) == {"1", "other"}
    assert set(notices["offers_received"]["arms"].keys()) == {"1", "other"}

    numbers = load_locale("numbers", lang="pt-BR")
    assert numbers["thousands"] == "."
    assert len(numbers["thousands"]) == 1
    assert numbers["euros"]["template"] == "€ {amount}"
    assert set(numbers["results"]["arms"].keys()) == {"0", "1", "other"}
    assert set(numbers["decisions"]["arms"].keys()) == {"1", "other"}


def test_part2_open_source_profile_and_provenance_semantic_checks() -> None:
    os_data = load_locale("open_source", lang="pt-BR")
    assert os_data["title"].endswith(" - Justiça Livre")
    assert os_data["and"] == " e "
    assert os_data["font_sources"].endswith(" ")
    assert os_data["named"]["default"] is None
    assert len(os_data["named"]["arms"]) == 5
    assert any(
        run.get("type") == "Link"
        and run.get("href") == "https://github.com/librejustice/librejustice"
        and "Justiça Livre" in run.get("label", "")
        for run in os_data["intro"]
    )

    profile = load_locale("profile", lang="pt-BR")
    jl = load_jl("pt-BR")
    assert profile["title"].endswith(" - Justiça Livre")
    assert profile["delete_word"] == jl["account_delete_word"] == "EXCLUIR"
    assert profile["delete_type"].endswith(" ")
    assert profile["delete_to_confirm"].startswith(" ")
    assert profile["key_failed"].endswith(" ")
    assert profile["new_email_placeholder"].endswith(".com.br")
    assert profile["default_key_label"]["template"].format(day="05", month="11", year="2026")
    assert "{day}/{month}/{year}" in profile["default_key_label"]["template"]
    assert isinstance(profile["done"]["default"], str) and profile["done"]["default"].strip()
    assert isinstance(profile["sent"]["default"], str) and profile["sent"]["default"].strip()

    prov = load_locale("provenance", lang="pt-BR")
    assert prov["authority_value"]["default"] is None
    assert len(prov["authority_value"]["arms"]) == 6


def test_part2_quantum_and_redact_semantic_checks() -> None:
    quantum = load_locale("quantum", lang="pt-BR")
    assert quantum["title"].endswith(" - Justiça Livre")
    assert len(quantum["rate_bands"]) == 4
    assert len(quantum["orders"]) == 2
    assert len(quantum["columns"]) == 8
    assert len(quantum["method"]) >= 4
    assert isinstance(quantum["head"]["default"], dict)
    assert set(quantum["head"]["default"].keys()) == {"label", "axis", "unit"}
    assert isinstance(quantum["level"]["default"], list) and len(quantum["level"]["default"]) == 2
    assert isinstance(quantum["regime_name"]["default"], str) and quantum["regime_name"]["default"]
    assert isinstance(quantum["reading"]["default"], str) and quantum["reading"]["default"]
    assert set(quantum["age"]["group"]["arms"].keys()) == {"0", "8", "other"}
    assert set(quantum["rate"]["group"]["arms"].keys()) == {str(i) for i in range(7)}
    assert "{half}" in quantum["cotation"]["group"]["template"]
    assert "{year}" in quantum["year"]["group"]["template"]
    cov_other = quantum["coverage"]["arms"]["other"].format(
        total="100", t="100", placed="80", missing="20", pct="80", named=quantum["age"]["named"]
    )
    assert "80" in cov_other and "20" in cov_other

    redact = load_locale("redact", lang="pt-BR")
    assert redact["page_title"].endswith(" - Justiça Livre")
    assert redact["redacted"] and redact["redacted"].isascii() and " " not in redact["redacted"]
    assert redact["neutral_name"] and redact["neutral_name"].isascii() and " " not in redact["neutral_name"]
    assert len(redact["families"]) == 9
    assert redact["fault"]["default"] is None
    assert len(redact["fault"]["arms"]) == 43
    assert "{drawn}" in redact["tally"]["arms"]["1"]
    assert "{share}" in redact["downloading"]["template"]
    assert ":.0" not in redact["downloading"]["template"]


@pytest.mark.parametrize("module", PART_2_MODULES)
def test_part2_hygiene_and_no_untranslated_foreign_markers(module: str) -> None:
    data = load_locale(module, lang="pt-BR")
    all_strings = _iter_translated_strings(data)
    assert all_strings, f"{module}.json produced no translated strings"

    forbidden_markers = (
        "LibreJustice",
        "SUPPRIMER",
        "VERWIJDEREN",
        "LÖSCHEN",
        "Télécharger",
        "Exporter",
        "Anonymiser",
        "Composant",
        "Anmelden",
        "Suchen",
        "Datenschutz",
        "Nutzungsbedingungen",
        "Gebruikersvoorwaarden",
        "Privacybeleid",
    )
    for text in all_strings:
        for marker in forbidden_markers:
            assert marker not in text, (
                f"{module}.json contains untranslated marker {marker!r} in {text!r}"
            )


def test_part2_validator_rejects_fault_and_axis_violations() -> None:
    schema = load_base_schema()

    redact_no_default = copy.deepcopy(load_locale("redact", lang="pt-BR"))
    del redact_no_default["fault"]["default"]
    errs = validate_module_locale("redact", redact_no_default, schema)
    assert any("default" in e for e in errs)

    norm_null_default = copy.deepcopy(load_locale("norm", lang="pt-BR"))
    norm_null_default["journal_name"]["default"] = None
    errs = validate_module_locale("norm", norm_null_default, schema)
    assert any("default" in e for e in errs)

    redact_bad_zero_arg = copy.deepcopy(load_locale("redact", lang="pt-BR"))
    redact_bad_zero_arg["fault"]["arms"]["NoWindow"] = "sem janela {extra}"
    errs = validate_module_locale("redact", redact_bad_zero_arg, schema)
    assert any("unknown placeholder" in e for e in errs)

    redact_missing_payload = copy.deepcopy(load_locale("redact", lang="pt-BR"))
    redact_missing_payload["fault"]["arms"]["NotServed"] = "erro sem parâmetros"
    errs = validate_module_locale("redact", redact_missing_payload, schema)
    assert any("missing required placeholder" in e for e in errs)

    quantum_bad_cols = copy.deepcopy(load_locale("quantum", lang="pt-BR"))
    quantum_bad_cols["columns"] = quantum_bad_cols["columns"][:7]
    errs = validate_module_locale("quantum", quantum_bad_cols, schema)
    assert any("expected 8 items" in e for e in errs)
