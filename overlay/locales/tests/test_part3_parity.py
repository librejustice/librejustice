"""Parity and schema validation tests for Part 3 pt-BR locales."""

from __future__ import annotations

import copy
import json
from typing import Any

import jsonschema
import pytest

from overlay.locales import (
    PART_3_MODULES,
    PT_BR_DIR,
    build_module_json_schema,
    load_base_schema,
    load_locale,
    validate_module_locale,
)

EXPECTED_EMPTY_REUSE_SOURCES = frozenset(
    {
        "contribution",
        "canada_treaties",
        "algeria_journal",
        "benin_laws",
        "cnlegis",
        "adala",
        "morocco_bulletin",
        "senegallii",
        "togo_journal",
        "tunisia_codes",
        "tunisia_journal",
        "legimonaco",
        "algeria_courts",
        "benin_courts",
        "cote_divoire_courts",
        "djibouti_courts",
        "madagascar_courts",
        "morocco_courts",
        "tunisia_courts",
        "ccja",
        "african_court",
        "djibouti_journal",
        "legalis",
        "rgd",
        "buyer_platforms",
        "company_search",
    }
)

EXPECTED_TWO_PARA_SOURCES = frozenset({"ddd", "amf", "juricaf"})


def _iter_strings(node: Any) -> list[str]:
    strings: list[str] = []
    if isinstance(node, str):
        strings.append(node)
    elif isinstance(node, list):
        for item in node:
            strings.extend(_iter_strings(item))
    elif isinstance(node, dict):
        for key, value in node.items():
            if key in {"href", "path", "type", "kind", "params"}:
                continue
            strings.extend(_iter_strings(value))
    return strings


def test_part3_modules_and_field_counts() -> None:
    schema = load_base_schema()
    assert PART_3_MODULES == ("referential", "search", "shell", "sources", "tools")

    counts = {mod: schema["modules"][mod]["pub_field_count"] for mod in PART_3_MODULES}
    assert counts == {
        "referential": 9,
        "search": 149,
        "shell": 55,
        "sources": 98,
        "tools": 21,
    }
    assert sum(counts.values()) == 332


@pytest.mark.parametrize("module", PART_3_MODULES)
def test_part3_module_parity_jsonschema_encoding_and_brand(module: str) -> None:
    raw = (PT_BR_DIR / f"{module}.json").read_bytes()
    assert not raw.startswith(b"\xef\xbb\xbf"), f"{module}.json must be UTF-8 without BOM"
    data = json.loads(raw.decode("utf-8"))

    schema = load_base_schema()
    errors = validate_module_locale(module, data, schema)
    assert errors == [], f"{module}.json failed parity validation: {errors}"

    module_json_schema = build_module_json_schema(module, schema)
    jsonschema.Draft202012Validator.check_schema(module_json_schema)
    jsonschema.validate(instance=data, schema=module_json_schema)

    for text in _iter_strings(data):
        assert "\u00a0" not in text, f"{module}.json contains non-breaking space in {text!r}"
        assert "LibreJustice" not in text, f"{module}.json has untranslated brand in {text!r}"
        assert "..." not in text, f"{module}.json uses ASCII '...' instead of '…' in {text!r}"


def test_referential_parity_seat_ref_and_match_tables() -> None:
    data = load_locale("referential", lang="pt-BR")
    assert data["seat"] == {"$ref": "seat.json"}

    expected_sizes = {
        "formation": 29,
        "jurisdiction_type": 45,
        "legal_domain": 54,
        "nature": 121,
        "norm_scope": 9,
        "norm_source": 25,
        "publication": 8,
        "solution": 33,
    }
    for field_name, size in expected_sizes.items():
        field = data[field_name]
        assert field["kind"] == "match"
        assert field["returns_option"] is True
        assert field["default"] is None
        expected_params = ["code"] if field_name == "nature" else ["key"]
        assert field["params"] == expected_params
        assert len(field["arms"]) == size
        assert all(isinstance(v, str) and v.strip() for v in field["arms"].values())

    juris = data["jurisdiction_type"]["arms"]
    assert juris["NL.COUR_APPEL"] != juris["COUR_APPEL"]
    assert juris["NL.COUR_SUPREME"] != juris["COUR_SUPREME"]
    assert juris["NL.COUR_ADMINISTRATIVE"] != juris["COUR_ADMINISTRATIVE"]
    assert juris["NL.TRIBUNAL_PREMIERE_INSTANCE"] != juris["TRIBUNAL_PREMIERE_INSTANCE"]

    nature = data["nature"]["arms"]
    assert "" in nature and nature[""]
    assert "EU.REGULATION" in nature
    assert nature["ARRETEEURO"] != nature["ARRETEURO"]


def test_search_parity_operators_concatenation_and_templates() -> None:
    data = load_locale("search", lang="pt-BR")

    assert data["op_and"] == "AND"
    assert data["op_or"] == "OR"
    assert data["op_not"] == "NOT"
    assert "AND" in data["mode_lexical_help"]
    assert "OR" in data["mode_lexical_help"]
    assert "NOT" in data["mode_lexical_help"]

    ops = data["help_operators"]
    assert len(ops) == 6
    op_tokens = [pair[0] for pair in ops]
    assert op_tokens[:4] == ["AND", "OR", "NOT", "NEAR5"]
    assert len(data["help_designations"]) >= 4

    assert data["rephrase_before"].endswith(" (")
    assert data["rephrase_after"].startswith("). ")
    rephrase_full = (
        f"{data['rephrase_before']}{data['op_and']}, {data['op_or']}, "
        f"{data['op_not']}{data['rephrase_after']}"
    )
    assert "(AND, OR, NOT). " in rephrase_full
    assert data["also_docket"].endswith(" ")

    assert "Justiça Livre" in data["decisions_title"]
    assert "Justiça Livre" in data["texts_title"]
    assert "Justiça Livre" in data["texts_title_for"]["template"]

    assert data["article_of"]["template"].format(text="Código Civil", num="12") == "Código Civil, artigo 12"
    assert data["texts_stats"]["template"].format(texts="10", articles="200") == "10 normas · 200 artigos vigentes"
    assert data["query_too_long"]["template"].format(n=500, max=200)
    assert data["too_long"]["template"].format(chars=500, max=200)


def test_shell_parity_located_composition_and_arms() -> None:
    shell = load_locale("shell", lang="pt-BR")
    hubs = load_locale("hubs", lang="pt-BR")
    mod = load_locale("mod", lang="pt-BR")

    assert shell["located"] == {"kind": "fn", "params": ["code", "name"], "template": "{name}"}
    place_rendered = shell["located"]["template"].format(code="BR", name="Brasil")
    corpus_title = hubs["corpus_title"]["template"].format(place=place_rendered)
    corpus_heading = hubs["corpus_heading"]["template"].format(place=place_rendered)
    assert "em Brasil" in corpus_title
    assert "em em " not in corpus_title
    assert corpus_heading == "O que se aplica em Brasil"

    site_desc = shell["site_description"]
    assert site_desc["kind"] == "fn_arms"
    assert site_desc["params"] == ["code"]
    assert set(site_desc["arms"].keys()) == {"fr", "some", "none"}
    adj = mod["ui"]["law_adjective"]["arms"]["ch"]
    rendered_some = site_desc["arms"]["some"].format(code="ch", adjective=adj)
    assert f"direito {adj}" in rendered_some

    missing = shell["missing"]
    assert missing["returns_option"] is False
    assert missing["default"] is None
    assert len(missing["arms"]) == 10

    assert shell["state_name"]["default"] is None
    assert len(shell["state_name"]["arms"]) == 30

    assert shell["place_name"]["default"] is None
    assert len(shell["place_name"]["arms"]) == 114
    assert "EU" in shell["place_name"]["arms"]
    assert "INTL" in shell["place_name"]["arms"]
    assert "Justiça Livre" in shell["not_found_title"]


def test_sources_parity_paragraphs_reuse_and_links() -> None:
    schema = load_base_schema()
    sources = load_locale("sources", lang="pt-BR")

    assert sources["reuse"].endswith(": ")
    assert "Justiça Livre" in sources["title"]
    assert "Justiça Livre" in sources["intro"]

    source_keys = [
        k for k, v in schema["structs"]["SourcesUi"]["fields"].items() if v["kind"] == "struct"
    ]
    assert len(source_keys) == 86

    empty_reuse = {k for k in source_keys if sources[k]["reuse"] == []}
    assert empty_reuse == EXPECTED_EMPTY_REUSE_SOURCES
    assert len(empty_reuse) == 26
    assert len(source_keys) - len(empty_reuse) == 60

    two_para = {k for k in source_keys if len(sources[k]["body"]) == 2}
    assert two_para == EXPECTED_TWO_PARA_SOURCES
    assert all(len(sources[k]["body"]) in (1, 2) for k in source_keys)

    contrib_locals = [r["href"] for p in sources["contribution"]["body"] for r in p if r["type"] == "Local"]
    assert contrib_locals == ["/decision/contribute"]

    bulletins_body_locals = [
        r["href"] for p in sources["bulletins"]["body"] for r in p if r["type"] == "Local"
    ]
    assert bulletins_body_locals == [
        "/norm/fr/code-des-relations-entre-le-public-et-l-administration/d312-11"
    ]

    bulletins_reuse_locals = [
        r["href"] for r in sources["bulletins"]["reuse"] if r["type"] == "Local"
    ]
    acpr_reuse_locals = [r["href"] for r in sources["acpr"]["reuse"] if r["type"] == "Local"]
    assert bulletins_reuse_locals == [
        "/norm/fr/code-des-relations-entre-le-public-et-l-administration/l321-1"
    ]
    assert acpr_reuse_locals == [
        "/norm/fr/code-des-relations-entre-le-public-et-l-administration/l321-1"
    ]

    amf_reuse_text = "".join(r.get("text", "") for r in sources["amf"]["reuse"])
    assert "©" in amf_reuse_text


def test_tools_parity_and_contribute_error() -> None:
    tools = load_locale("tools", lang="pt-BR")

    assert tools["heading_lead"].endswith(" ")
    assert f"{tools['heading_lead']}{tools['heading_em']}" == "O que o Justiça Livre faz além da busca."
    assert "Justiça Livre" in tools["title"]
    assert "Justiça Livre" in tools["contribute_title"]
    assert "Justiça Livre" in tools["description"]
    assert "Justiça Livre" in tools["contribute"]["body"]

    local_runs = [r for r in tools["contribute_intro"] if r["type"] == "Local"]
    assert len(local_runs) == 1
    assert local_runs[0]["href"] == "/redact"
    assert local_runs[0]["label"]

    err = tools["contribute_error"]
    assert err["kind"] == "match"
    assert err["params"] == ["code"]
    assert err["returns_option"] is False
    assert set(err["arms"].keys()) == {"case", "format", "trop", "trop_lourd"}
    assert isinstance(err["default"], str) and len(err["default"]) > 0
    assert "5 MB" in err["arms"]["trop_lourd"]


def test_part3_validator_rejects_regressions() -> None:
    schema = load_base_schema()

    bad_ref = copy.deepcopy(load_locale("referential"))
    bad_ref["seat"] = {"wrong": "seat.json"}
    assert any("$ref" in e for e in validate_module_locale("referential", bad_ref, schema))

    bad_nl = copy.deepcopy(load_locale("referential"))
    del bad_nl["jurisdiction_type"]["arms"]["NL.COUR_APPEL"]
    assert any("missing match key" in e for e in validate_module_locale("referential", bad_nl, schema))

    bad_ops = copy.deepcopy(load_locale("search"))
    bad_ops["help_operators"] = bad_ops["help_operators"][:5]
    assert any("expected 6 pairs" in e for e in validate_module_locale("search", bad_ops, schema))

    bad_located = copy.deepcopy(load_locale("shell"))
    bad_located["located"]["template"] = "em todo lugar"
    assert any(
        "missing required placeholder" in e and "name" in e
        for e in validate_module_locale("shell", bad_located, schema)
    )

    bad_site_desc = copy.deepcopy(load_locale("shell"))
    bad_site_desc["site_description"]["arms"]["some"] = "Mecanismo de busca jurídica."
    assert any(
        "missing required placeholder (one of" in e
        for e in validate_module_locale("shell", bad_site_desc, schema)
    )

    bad_sources_run = copy.deepcopy(load_locale("sources"))
    bad_sources_run["amf"]["reuse"][0]["text"] = "&copy; AMF"
    assert any(
        "HTML entity" in e for e in validate_module_locale("sources", bad_sources_run, schema)
    )

    bad_tools_default = copy.deepcopy(load_locale("tools"))
    bad_tools_default["contribute_error"]["default"] = None
    assert any(
        "requires a default value" in e
        for e in validate_module_locale("tools", bad_tools_default, schema)
    )
