"""Parity and schema validation tests for Part 1 pt-BR locales and schema_extract.py."""

from __future__ import annotations

import copy
import json

import jsonschema
import pytest

from overlay.locales import (
    DEFAULT_BASE_SCHEMA_PATH,
    DEFAULT_I18N_DIR,
    PART_1_MODULES,
    PT_BR_DIR,
    build_locale_json_schema,
    build_module_json_schema,
    extract_schema,
    load_base_schema,
    load_locale,
    validate_all_locales,
    validate_module_locale,
)
from overlay.locales.schema_extract import _validate_field


def test_schema_extract_matches_rust_and_base_schema() -> None:
    extracted = extract_schema(DEFAULT_I18N_DIR)
    on_disk = load_base_schema(DEFAULT_BASE_SCHEMA_PATH)

    assert extracted == on_disk

    summary = extracted["summary"]
    assert summary["top_level_files"] == 27
    assert summary["modules_with_fields"] == 26
    assert summary["zero_field_modules"] == ["places"]
    assert summary["total_structs"] == 34
    assert summary["total_pub_fields"] == 1260
    assert summary["part_counts"] == {"1": 405, "2": 523, "3": 332}


def test_schema_extract_unions_match_keys_across_fr_de_nl() -> None:
    schema = load_base_schema()
    structs = schema["structs"]

    juris_keys = structs["ReferentialUi"]["fields"]["jurisdiction_type"]["match_keys"]
    assert len(juris_keys) == 45
    assert {
        "NL.COUR_ADMINISTRATIVE",
        "NL.COUR_APPEL",
        "NL.COUR_SUPREME",
        "NL.TRIBUNAL_PREMIERE_INSTANCE",
    }.issubset(juris_keys)

    texts_queries = structs["HomeUi"]["fields"]["examples_texts_queries"]["match_keys"]
    assert len(texts_queries) == 33
    assert "nl" in texts_queries and "fr" in texts_queries

    case_law_queries = structs["HomeUi"]["fields"]["examples_case_law_queries"]["match_keys"]
    assert case_law_queries == ["dj", "nl"]

    assert len(structs["NormUi"]["fields"]["journal_name"]["match_keys"]) == 11

    place_keys = structs["ShellUi"]["fields"]["place_name"]["match_keys"]
    assert len(place_keys) == 114
    assert "EU" in place_keys and "INTL" in place_keys

    assert len(structs["OpenSourceUi"]["fields"]["named"]["match_keys"]) == 5
    assert len(structs["ProvenanceUi"]["fields"]["authority_value"]["match_keys"]) == 6


def test_run_file_encoding_in_base_schema() -> None:
    schema = load_base_schema()
    run_variants = schema["enums"]["Run"]["variants"]
    assert run_variants["Text"] == ["text"]
    assert run_variants["Link"] == ["label", "href"]
    assert run_variants["Local"] == ["label", "href"]
    assert run_variants["Download"] == ["label", "href"]
    assert run_variants["File"] == ["label", "path"]
    assert schema["enums"]["Run"]["rust_tuple_mapping"]["File"] == ["path", "label"]


def test_build_locale_json_schema_is_valid_draft_2020_12() -> None:
    schema = load_base_schema()
    full_json_schema = build_locale_json_schema(schema)
    jsonschema.Draft202012Validator.check_schema(full_json_schema)


@pytest.mark.parametrize("module", PART_1_MODULES)
def test_part1_module_parity_and_jsonschema(module: str) -> None:
    schema = load_base_schema()
    data = load_locale(module, lang="pt-BR")

    errors = validate_module_locale(module, data, schema)
    assert errors == [], f"{module}.json failed parity validation: {errors}"

    module_json_schema = build_module_json_schema(module, schema)
    jsonschema.Draft202012Validator.check_schema(module_json_schema)
    jsonschema.validate(instance=data, schema=module_json_schema)


def test_part1_semantic_spot_checks() -> None:
    mod_data = load_locale("mod", lang="pt-BR")
    assert set(mod_data.keys()) == {"held_in", "ui"}
    ui = mod_data["ui"]
    for submod in (
        "shell",
        "home",
        "search",
        "notices",
        "norm",
        "hubs",
        "sources",
        "legal",
        "open_source",
        "api_guide",
        "mcp_guide",
        "account",
        "profile",
        "decision",
        "tools",
        "quantum",
        "feedback",
        "dates",
        "directory",
        "entity",
        "redact",
        "provenance",
        "numbers",
        "referential",
    ):
        assert ui[submod] == {"$ref": f"{submod}.json"}

    dates = load_locale("dates", lang="pt-BR")
    assert dates["date_format"] == "dd/mm/aaaa"
    assert dates["numeric_date"]["template"] == "{day}/{month}/{year}"

    account = load_locale("account", lang="pt-BR")
    assert "EXCLUIR" in account["auth_error"]["arms"]["confirmation_suppression"]

    api_guide = load_locale("api_guide", lang="pt-BR")
    file_runs = [r for r in api_guide["beta"] if r.get("type") == "File"]
    assert file_runs == [{"type": "File", "label": "openapi.json", "path": "/openapi.json"}]


def test_validator_rejects_missing_extra_html_printf_and_bad_placeholders() -> None:
    schema = load_base_schema()

    bad_missing = copy.deepcopy(load_locale("feedback"))
    del bad_missing["send"]
    assert any("missing field" in e for e in validate_module_locale("feedback", bad_missing, schema))

    bad_extra = copy.deepcopy(load_locale("feedback"))
    bad_extra["extra_key"] = "oops"
    assert any("extra field" in e for e in validate_module_locale("feedback", bad_extra, schema))

    bad_html = copy.deepcopy(load_locale("feedback"))
    bad_html["send"] = "<b>Enviar</b>"
    assert any("HTML tag" in e for e in validate_module_locale("feedback", bad_html, schema))

    bad_entity = copy.deepcopy(load_locale("feedback"))
    bad_entity["send"] = "Enviar &amp; voltar"
    assert any("HTML entity" in e for e in validate_module_locale("feedback", bad_entity, schema))

    bad_printf = copy.deepcopy(load_locale("feedback"))
    bad_printf["send"] = "Enviar %s"
    assert any("printf" in e for e in validate_module_locale("feedback", bad_printf, schema))

    bad_placeholder = copy.deepcopy(load_locale("dates"))
    bad_placeholder["clear"]["template"] = "Limpar {bogus}"
    errs = validate_module_locale("dates", bad_placeholder, schema)
    assert any("unknown placeholder" in e for e in errs)

    bad_match = copy.deepcopy(load_locale("home"))
    del bad_match["examples_texts_queries"]["arms"]["nl"]
    assert any("missing match key" in e for e in validate_module_locale("home", bad_match, schema))

    # Ensure raw JSON file encoding is UTF-8 without BOM
    raw = (PT_BR_DIR / "hubs.json").read_bytes()
    assert not raw.startswith(b"\xef\xbb\xbf")
    json.loads(raw.decode("utf-8"))


def test_validator_handles_fn_or_fn_arms_and_validate_all_locales(tmp_path) -> None:
    schema = load_base_schema()
    group_schema = schema["structs"]["AxisCopy"]["fields"]["group"]
    structs = schema["structs"]

    ok_fn_errs: list[str] = []
    _validate_field(
        {"kind": "fn", "params": ["year"], "template": "{year}"},
        group_schema,
        structs,
        "quantum.year.group",
        ok_fn_errs,
    )
    assert ok_fn_errs == []

    ok_arms_errs: list[str] = []
    _validate_field(
        {
            "kind": "fn_arms",
            "params": ["band"],
            "arms": {"0": "sem idade", "8": "80+", "other": "{min_age}-{max_age}"},
        },
        group_schema,
        structs,
        "quantum.age.group",
        ok_arms_errs,
    )
    assert ok_arms_errs == []

    bad_errs: list[str] = []
    _validate_field(
        {"kind": "fn", "params": ["year"], "template": "{unknown_var}"},
        group_schema,
        structs,
        "quantum.year.group",
        bad_errs,
    )
    assert any("unknown placeholder" in e for e in bad_errs)

    # Partial directory (missing Part 2/3 files) must report missing locale files cleanly
    missing_errs = validate_all_locales(tmp_path, schema)
    assert len(missing_errs) == 26
    assert all("missing locale file" in e for e in missing_errs)


def test_hubs_corpus_intro_no_duplicate_noun_when_composed_with_n_texts() -> None:
    hubs = load_locale("hubs", lang="pt-BR")
    n_texts_arms = hubs["n_texts"]["arms"]
    intro_tmpl = hubs["corpus_intro"]["template"]

    count_1 = n_texts_arms["1"].format(count="1")
    rendered_1 = intro_tmpl.format(day="01/12/2026", count=count_1)
    assert count_1 == "1 norma"
    assert "1 norma em vigor" in rendered_1
    assert "norma norma" not in rendered_1
    assert "normas" not in rendered_1.split(".")[0]

    count_5 = n_texts_arms["other"].format(count="5")
    rendered_5 = intro_tmpl.format(day="01/12/2026", count=count_5)
    assert count_5 == "5 normas"
    assert "5 normas em vigor" in rendered_5
    assert "normas normas" not in rendered_5
    assert rendered_5.split(".")[0].count("normas") == 1


def test_validator_rejects_omitted_default_extra_keys_and_dropped_arm_placeholders() -> None:
    schema = load_base_schema()

    # 1. Omitted "default" key on optional and non-optional match fields
    no_default_opt = copy.deepcopy(load_locale("account"))
    del no_default_opt["auth_error"]["default"]
    errs = validate_module_locale("account", no_default_opt, schema)
    assert any("default" in e for e in errs)

    no_default_req = copy.deepcopy(load_locale("feedback"))
    del no_default_req["error"]["default"]
    errs = validate_module_locale("feedback", no_default_req, schema)
    assert any("default" in e for e in errs)

    # 2. Extra unexpected keys on match and fn_arms objects
    extra_match = copy.deepcopy(load_locale("account"))
    extra_match["auth_error"]["extra_prop"] = 1
    errs = validate_module_locale("account", extra_match, schema)
    assert any("unexpected keys" in e for e in errs)

    extra_fn_arms = copy.deepcopy(load_locale("hubs"))
    extra_fn_arms["n_texts"]["extra_prop"] = 1
    errs = validate_module_locale("hubs", extra_fn_arms, schema)
    assert any("unexpected keys" in e for e in errs)

    # 3. Dropped required placeholders in fn_arms
    bad_list_one = copy.deepcopy(load_locale("mod"))
    bad_list_one["ui"]["list"]["arms"]["1"] = "um item"
    errs = validate_module_locale("mod", bad_list_one, schema)
    assert any("missing required placeholder" in e and "only" in e for e in errs)

    bad_list_other = copy.deepcopy(load_locale("mod"))
    bad_list_other["ui"]["list"]["arms"]["other"] = "vários"
    errs = validate_module_locale("mod", bad_list_other, schema)
    assert any("missing required placeholder" in e and "head" in e for e in errs)

    bad_n_texts_one = copy.deepcopy(load_locale("hubs"))
    bad_n_texts_one["n_texts"]["arms"]["1"] = "uma norma"
    errs = validate_module_locale("hubs", bad_n_texts_one, schema)
    assert any("missing required placeholder" in e and "count" in e for e in errs)

    bad_n_texts_other = copy.deepcopy(load_locale("hubs"))
    bad_n_texts_other["n_texts"]["arms"]["other"] = "normas"
    errs = validate_module_locale("hubs", bad_n_texts_other, schema)
    assert any("missing required placeholder" in e and "count" in e for e in errs)

    bad_hits = copy.deepcopy(load_locale("decision"))
    bad_hits["hits_in_section"]["arms"]["other"] = "ocorrências"
    errs = validate_module_locale("decision", bad_hits, schema)
    assert any("missing required placeholder" in e and "n" in e for e in errs)

    bad_year_desc = copy.deepcopy(load_locale("hubs"))
    bad_year_desc["year_description"]["arms"]["some"] = "As {count} normas de {fond}."
    errs = validate_module_locale("hubs", bad_year_desc, schema)
    assert any("missing required placeholder" in e and "year" in e for e in errs)

    # 4. Dropped required placeholders in enum match arms
    bad_seat_pole = copy.deepcopy(load_locale("seat"))
    bad_seat_pole["container"]["arms"]["Pole"] = "Polo"
    errs = validate_module_locale("seat", bad_seat_pole, schema)
    assert any("missing required placeholder" in e and "n" in e for e in errs)

    bad_seat_chamber = copy.deepcopy(load_locale("seat"))
    bad_seat_chamber["chamber"]["arms"]["Number_matters"] = "{n}ª Câmara"
    errs = validate_module_locale("seat", bad_seat_chamber, schema)
    assert any("missing required placeholder" in e and "matters" in e for e in errs)

    bad_seat_joined = copy.deepcopy(load_locale("seat"))
    bad_seat_joined["joined"]["arms"]["Chambers"] = "Câmaras Reunidas"
    errs = validate_module_locale("seat", bad_seat_joined, schema)
    assert any("missing required placeholder" in e and "numbers" in e for e in errs)

    bad_seat_unit = copy.deepcopy(load_locale("seat"))
    bad_seat_unit["container"]["arms"]["Tribunal"] = "Tribunal {bogus}"
    errs = validate_module_locale("seat", bad_seat_unit, schema)
    assert any("unknown placeholder" in e for e in errs)
