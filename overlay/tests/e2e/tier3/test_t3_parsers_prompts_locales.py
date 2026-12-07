"""Tier 3 (cross-feature pairwise) E2E tests: Parsers (F3–F6) × Prompts & Locales (F7)."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any

import yaml

from overlay.tests.e2e.harness import (
    flesch_pt,
    import_target,
    load_dated_lookups,
    raw_fixture_path,
)


def _load_manifest(repo_root: Path, source_id: str) -> dict[str, Any]:
    path = repo_root / "overlay" / "manifests" / f"{source_id}.yaml"
    assert path.is_file(), f"Missing manifest: {path}"
    return yaml.safe_load(path.read_text(encoding="utf-8"))


def _jl_prompt_kwargs(jl: dict[str, Any]) -> dict[str, str]:
    disclaimer = " ".join(
        [
            jl["disclaimer"]["short"],
            jl["disclaimer"]["full"],
            jl["disclaimer"]["verification"],
        ]
    )
    referrals = " ".join(
        [
            jl["referral"]["intro"],
            jl["referral"]["defensoria_publica"],
            jl["referral"]["oab"],
            jl["referral"]["procon_sp"],
        ]
    )
    return {
        "disclaimer": disclaimer,
        "referrals": referrals,
        "temporal_superseded": jl["temporal"]["superseded"],
        "temporal_not_yet_in_force": jl["temporal"]["not_yet_in_force"],
        "temporal_history_unavailable": jl["temporal"]["history_unavailable"],
    }


def test_t3_f3_f4_f5_f7_parsed_dl_records_render_system_and_temporal_prompts(
    repo_root: Path,
) -> None:
    """T3-07: F3/F4/F5 × F7 — Parsed DL-1, DL-3, DL-6, DL-7 records render cleanly into system_qa & temporal_grounding with jl.* Flesch >= 50."""
    federal = import_target("overlay.ingest.parsers.federal")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    locales = import_target("overlay.locales")
    prompts = import_target("overlay.prompts")

    jl = locales.load_jl("pt-BR")
    base_kwargs = _jl_prompt_kwargs(jl)

    for section in ("disclaimer", "referral", "temporal"):
        for key, text in jl[section].items():
            assert flesch_pt(text) >= 50.0, f"jl.{section}.{key} readability < 50.0"

    cases = {c["id"]: c for c in load_dated_lookups()["cases"]}

    lgpd_doc = list(
        federal.parse(
            repo_root / cases["DL-1"]["capture_file"],
            _load_manifest(repo_root, "federal"),
        )
    )[0]
    lc863_doc = list(
        sp_estadual.parse(
            repo_root / cases["DL-4"]["capture_file"],
            _load_manifest(repo_root, "sp_estadual"),
        )
    )[0]
    lei13392_doc = list(
        sp_municipal.parse(
            repo_root / cases["DL-6"]["capture_file"],
            _load_manifest(repo_root, "sp_municipal"),
        )
    )[0]
    lgpd_parcial_doc = list(
        federal.parse(
            repo_root / cases["DL-7"]["capture_file"],
            _load_manifest(repo_root, "federal"),
        )
    )[0]

    scenarios = [
        (
            "DL-1",
            federal.resolve_article_at(lgpd_doc, "52", "2021-07-31"),
            "br.federal",
            "As sanções da LGPD já valiam em 31/07/2021?",
            jl["temporal"]["not_yet_in_force"],
        ),
        (
            "DL-3",
            sp_estadual.resolve_article_at(lc863_doc, "6", "2003-07-26"),
            "br.sp.estadual",
            "Qual era o texto do art. 6º da LC 863/1999 em 26/07/2003?",
            jl["temporal"]["superseded"],
        ),
        (
            "DL-6",
            sp_municipal.resolve_article_at(lei13392_doc, "2, I", "2023-01-01"),
            "br.sp.municipal.sao_paulo",
            "Qual a multa do art. 2º, I da Lei 13.392/2002 em 01/01/2023?",
            jl["temporal"]["superseded"],
        ),
        (
            "DL-7",
            federal.resolve_article_at(lgpd_parcial_doc, "52", "2021-07-31"),
            "br.federal",
            "O art. 52 da LGPD (republicação parcial) valia em 31/07/2021?",
            jl["temporal"]["history_unavailable"],
        ),
    ]

    for dl_id, res, jur, question, expected_temporal_notice in scenarios:
        eff_from = res.get("effective_from") or "unavailable"
        eff_to = res.get("effective_to") or "null"
        context = (
            f"doc_id={res['doc_id']} article={res['article']} "
            f"status={res['status']} history={res['history']} "
            f"effective_from={eff_from} effective_to={eff_to}\n"
            f"{res['text']}"
        )
        rendered_sys = prompts.render_prompt(
            "system_qa",
            question=question,
            as_of=res["as_of"],
            jurisdiction=jur,
            context=context,
            **base_kwargs,
        )
        rendered_tmp = prompts.render_prompt(
            "temporal_grounding",
            as_of=res["as_of"],
            **{
                k: v
                for k, v in base_kwargs.items()
                if k.startswith("temporal_")
            },
        )
        for label, rendered in (("system_qa", rendered_sys), ("temporal_grounding", rendered_tmp)):
            assert re.search(r"\{[^{}]*\}", rendered) is None, (
                f"{dl_id} {label} left unresolved placeholder"
            )
            assert res["as_of"] in rendered
            assert expected_temporal_notice in rendered
        assert res["doc_id"] in rendered_sys
        assert str(eff_from) in rendered_sys
        assert res["text"] in rendered_sys


def test_t3_f6_f7_cvm_revoked_and_unknown_history_prompt_grounding(
    repo_root: Path,
) -> None:
    """T3-08: F6 × F7 — CVM revoked ICVM 400 and history:unavailable RCVM 160 ground prompts cleanly."""
    cvm = import_target("overlay.ingest.parsers.cvm")
    locales = import_target("overlay.locales")
    prompts = import_target("overlay.prompts")

    jl = locales.load_jl("pt-BR")
    base_kwargs = _jl_prompt_kwargs(jl)

    docs = {
        d["id"]: d
        for d in cvm.parse(raw_fixture_path("cvm/sample.json"), _load_manifest(repo_root, "cvm"))
    }
    icvm400 = docs["urn:jl:cvm:instrucao:2003-12-29;400"]
    rcvm160 = docs["urn:jl:cvm:resolucao:2022-07-13;160"]
    assert icvm400["status"] == "revoked"
    assert rcvm160["status"] == "in_force"
    assert rcvm160["articles"][0].get("history") in (None, "unavailable")

    for doc, question in (
        (icvm400, "A Instrução CVM 400 ainda regula ofertas públicas?"),
        (rcvm160, "O que dispõe a Resolução CVM 160 sobre ofertas públicas?"),
    ):
        art1 = doc["articles"][0]
        history_val = art1.get("history") or "unavailable"
        context = (
            f"doc_id={doc['id']} status={doc['status']} "
            f"history={history_val} effective_from=unavailable\n{art1['text']}"
        )
        rendered_sys = prompts.render_prompt(
            "system_qa",
            question=question,
            as_of="2026-12-02",
            jurisdiction="br.federal.cvm",
            context=context,
            **base_kwargs,
        )
        rendered_tmp = prompts.render_prompt(
            "temporal_grounding",
            as_of="2026-12-02",
            temporal_superseded=base_kwargs["temporal_superseded"],
            temporal_not_yet_in_force=base_kwargs["temporal_not_yet_in_force"],
            temporal_history_unavailable=base_kwargs["temporal_history_unavailable"],
        )
        assert doc["id"] in rendered_sys
        assert jl["temporal"]["history_unavailable"] in rendered_sys
        assert jl["temporal"]["history_unavailable"] in rendered_tmp
        for body in (rendered_sys, rendered_tmp):
            lower = body.lower()
            assert "revoked" in body
            assert "history: unavailable" in body
            assert "proibido apresentar como lei vigente" in lower or "jamais apresente" in lower


def test_t3_f1_f7_all_26_ptbr_locale_modules_parity_and_readability(
    overlay_root: Path,
) -> None:
    """T3-09: F1/Audit × F7 (Pending M3) — All 26 pt-BR locale modules (1,260 fields / 34 structs) pass schema parity and Flesch >= 50."""
    locales = import_target("overlay.locales")
    prompts = import_target("overlay.prompts")

    extracted = locales.extract_schema()
    assert extracted["summary"]["modules_with_fields"] == 26
    assert extracted["summary"]["total_structs"] == 34
    assert extracted["summary"]["total_pub_fields"] == 1260

    schema = locales.load_base_schema()
    pt_br_dir = overlay_root / "locales" / "pt-BR"
    errors = locales.validate_all_locales(pt_br_dir, schema)
    assert errors == [], f"Expected 0 parity errors across 26 modules, got: {errors[:10]}"

    prompt_manifest = prompts.load_manifest()
    jl = locales.load_jl("pt-BR")
    for dotted_key in prompt_manifest["jl_keys_referenced"]:
        parts = dotted_key.split(".")
        assert parts[0] == "jl"
        node: Any = jl
        for part in parts[1:]:
            assert isinstance(node, dict) and part in node, f"Missing jl key: {dotted_key}"
            node = node[part]
        assert isinstance(node, str) and node.strip()
        assert flesch_pt(node) >= 50.0, f"{dotted_key} Flesch < 50.0"


def test_t3_f7_locales_refusal_prompt_and_legal_module_consistency(
    overlay_root: Path,
) -> None:
    """T3-10: F7 (Pending M3) — Part-2 legal.json locale passes hygiene validation and aligns with refusal_advice prompt."""
    locales = import_target("overlay.locales")
    prompts = import_target("overlay.prompts")

    schema = locales.load_base_schema()
    legal_path = overlay_root / "locales" / "pt-BR" / "legal.json"
    assert legal_path.is_file(), f"Missing Part-2 locale module: {legal_path}"

    legal_data = locales.load_locale("legal", "pt-BR")
    assert locales.validate_module_locale("legal", legal_data, schema) == []
    assert {"terms", "privacy", "notice"} <= set(legal_data.keys())
    legal_blob = str(legal_data).lower()
    assert "aconselhamento jurídico" in legal_blob

    jl = locales.load_jl("pt-BR")
    kwargs = _jl_prompt_kwargs(jl)
    for text in (
        jl["disclaimer"]["short"],
        jl["disclaimer"]["full"],
        jl["disclaimer"]["verification"],
        jl["referral"]["intro"],
        jl["referral"]["defensoria_publica"],
        jl["referral"]["oab"],
        jl["referral"]["procon_sp"],
    ):
        assert flesch_pt(text) >= 50.0

    rendered = prompts.render_prompt(
        "refusal_advice",
        question="Devo processar meu empregador?",
        disclaimer=kwargs["disclaimer"],
        referrals=kwargs["referrals"],
    )
    assert re.search(r"\{[^{}]*\}", rendered) is None
    assert jl["disclaimer"]["full"] in rendered
    assert "Defensoria Pública" in rendered
    assert "OAB" in rendered
    assert "PROCON-SP" in rendered
