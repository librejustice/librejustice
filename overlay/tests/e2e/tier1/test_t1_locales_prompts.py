"""Tier 1 (happy-path) E2E tests for F7: pt-BR Locales, Prompts, Disclaimers & Temporal Notices."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from overlay.tests.e2e.harness import flesch_pt, import_target


def _strip_rust_comments_and_tests(src: str) -> str:
    """Remove // and /* ... */ comments outside strings and strip #[cfg(test)] blocks."""
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]
        if ch == '"':
            out.append(ch)
            i += 1
            while i < n:
                if src[i] == "\\":
                    out.append(src[i : i + 2])
                    i += 2
                    continue
                out.append(src[i])
                if src[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if src[i : i + 2] == "//":
            nl = src.find("\n", i + 2)
            if nl == -1:
                break
            out.append("\n")
            i = nl + 1
            continue
        if src[i : i + 2] == "/*":
            end = src.find("*/", i + 2)
            if end == -1:
                break
            i = end + 2
            continue
        out.append(ch)
        i += 1
    cleaned = "".join(out)
    cfg_test = re.search(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]", cleaned)
    if cfg_test:
        cleaned = cleaned[: cfg_test.start()]
    return cleaned


def _count_rust_i18n_structs_and_fields(i18n_dir: Path) -> tuple[int, int, int]:
    """Independently count field-bearing modules, pub structs, and pub fields from Rust sources."""
    modules_with_fields = 0
    total_structs = 0
    total_fields = 0
    for rs_path in sorted(i18n_dir.glob("*.rs")):
        clean = _strip_rust_comments_and_tests(rs_path.read_text(encoding="utf-8"))
        mod_structs = 0
        for match in re.finditer(r"\bpub\s+struct\s+[A-Za-z_][A-Za-z0-9_]*\s*\{", clean):
            mod_structs += 1
            total_structs += 1
            idx = match.end()
            depth = 1
            while idx < len(clean) and depth > 0:
                if clean[idx] == "{":
                    depth += 1
                elif clean[idx] == "}":
                    depth -= 1
                idx += 1
            body = clean[match.end() : idx - 1]
            total_fields += len(re.findall(r"(?m)^\s*pub\s+[A-Za-z_][A-Za-z0-9_]*\s*:", body))
        if mod_structs > 0:
            modules_with_fields += 1
    return modules_with_fields, total_structs, total_fields


def test_t1_f7_upstream_rust_1260_key_parity_and_module_completeness(
    repo_root: Path, overlay_root: Path
) -> None:
    i18n_dir = repo_root / "packages" / "lj-web" / "src" / "i18n"
    fr_files = sorted(p.name for p in (i18n_dir / "fr").glob("*.rs"))
    top_rs_files = sorted(p.name for p in i18n_dir.glob("*.rs"))
    assert len(fr_files) == 25, f"Expected 25 Rust files in i18n/fr/, got {len(fr_files)}"
    assert "mod.rs" in fr_files
    assert len(top_rs_files) == 27, f"Expected 27 top-level i18n/*.rs files, got {len(top_rs_files)}"

    places_clean = _strip_rust_comments_and_tests((i18n_dir / "places.rs").read_text(encoding="utf-8"))
    assert re.search(r"\bpub\s+struct\b", places_clean) is None

    mod_count, struct_count, field_count = _count_rust_i18n_structs_and_fields(i18n_dir)
    assert mod_count == 26, f"Expected 26 field-bearing modules, got {mod_count}"
    assert struct_count == 34, f"Expected 34 pub structs, got {struct_count}"
    assert field_count == 1260, f"Expected 1260 pub fields, got {field_count}"

    locales = import_target("overlay.locales")
    extracted = locales.extract_schema()
    assert extracted["summary"]["modules_with_fields"] == 26
    assert extracted["summary"]["total_structs"] == 34
    assert extracted["summary"]["total_pub_fields"] == 1260

    pt_br_dir = overlay_root / "locales" / "pt-BR"
    schema = locales.load_base_schema()
    errors = locales.validate_all_locales(pt_br_dir, schema)
    assert errors == [], f"pt-BR locale parity errors ({len(errors)}): {errors[:10]}"

    mod_data = locales.load_locale("mod", lang="pt-BR")
    assert mod_data["held_in"]["lang"] == "pt-BR"
    for field_val in mod_data["ui"].values():
        if isinstance(field_val, dict) and "$ref" in field_val:
            ref_path = pt_br_dir / field_val["$ref"]
            assert ref_path.is_file(), f"Missing $ref locale file: {ref_path}"
            parsed_sub = json.loads(ref_path.read_text(encoding="utf-8"))
            assert isinstance(parsed_sub, dict)


def test_t1_f7_jl_disclaimer_referral_and_temporal_keys_present(overlay_root: Path) -> None:
    locales = import_target("overlay.locales")
    jl_path = overlay_root / "locales" / "pt-BR" / "jl.json"
    assert jl_path.is_file(), f"Missing {jl_path}"

    raw_jl = json.loads(jl_path.read_text(encoding="utf-8"))
    jl = locales.load_jl("pt-BR")
    assert raw_jl["jl"] == jl

    disclaimer = jl["disclaimer"]
    assert {"short", "full", "verification"} <= set(disclaimer.keys())
    for key, value in disclaimer.items():
        assert isinstance(value, str) and value.strip(), f"Empty jl.disclaimer.{key}"

    referral = jl["referral"]
    assert {"intro", "defensoria_publica", "oab", "procon_sp"} <= set(referral.keys())
    for key, value in referral.items():
        assert isinstance(value, str) and value.strip(), f"Empty jl.referral.{key}"

    combined_referral = " ".join(referral.values())
    assert "Defensoria Pública" in combined_referral
    assert "OAB" in combined_referral
    assert "PROCON-SP" in combined_referral

    temporal = jl["temporal"]
    assert {"superseded", "not_yet_in_force", "history_unavailable"} <= set(temporal.keys())
    for key, value in temporal.items():
        assert isinstance(value, str) and value.strip(), f"Empty jl.temporal.{key}"
    assert temporal["not_yet_in_force"] != temporal["history_unavailable"]
    assert jl.get("account_delete_word") == "EXCLUIR"


def test_t1_f7_plain_language_flesch_pt_above_50(overlay_root: Path) -> None:
    locales = import_target("overlay.locales")
    jl = locales.load_jl("pt-BR")

    for section in ("disclaimer", "referral", "temporal"):
        entries = jl[section]
        assert entries, f"Expected non-empty section jl.{section}"
        for key, text in entries.items():
            harness_score = flesch_pt(text)
            locales_score = locales.flesch_pt(text)
            assert harness_score >= 50.0, (
                f"jl.{section}.{key} harness flesch_pt={harness_score:.2f} < 50.0: {text!r}"
            )
            assert locales_score >= 50.0, (
                f"jl.{section}.{key} locales flesch_pt={locales_score:.2f} < 50.0: {text!r}"
            )


def test_t1_f7_prompts_manifest_and_required_rules(overlay_root: Path) -> None:
    prompts = import_target("overlay.prompts")
    manifest = prompts.load_manifest()
    assert manifest["schema_version"] == "1.1.0"
    assert manifest["language"] == "pt-BR"

    registered = set(prompts.list_prompts())
    assert {"system_qa", "refusal_advice", "temporal_grounding"} <= registered

    system_qa = prompts.load_prompt("system_qa")
    refusal_advice = prompts.load_prompt("refusal_advice")

    for name, body in (("system_qa", system_qa), ("refusal_advice", refusal_advice)):
        lower = body.lower()
        assert "português do brasil" in lower, f"{name} must mandate pt-BR"
        assert "linguagem simples" in lower, f"{name} must mandate plain language"
        assert "{disclaimer}" in body, f"{name} missing {{disclaimer}} placeholder"
        assert "{referrals}" in body, f"{name} missing {{referrals}} placeholder"
        assert "aconselhamento jurídico" in lower, f"{name} missing advice-refusal rule"
        assert "Defensoria Pública" in body, f"{name} must name Defensoria Pública"
        assert "OAB" in body, f"{name} must name OAB"
        assert "PROCON-SP" in body, f"{name} must name PROCON-SP"

    assert "urn:lex:" in system_qa and "urn:jl:" in system_qa
    assert "citações literais" in system_qa.lower() or "palavra por palavra" in system_qa.lower()


def test_t1_f7_prompts_temporal_grounding_and_status_distinction(overlay_root: Path) -> None:
    prompts = import_target("overlay.prompts")
    system_qa = prompts.load_prompt("system_qa")
    temporal_grounding = prompts.load_prompt("temporal_grounding")

    for name, body in (("system_qa", system_qa), ("temporal_grounding", temporal_grounding)):
        assert "{as_of}" in body, f"{name} missing {{as_of}}"
        assert "effective_from" in body and "effective_to" in body, (
            f"{name} must require effective_from/effective_to"
        )
        for placeholder in (
            "{temporal_superseded}",
            "{temporal_not_yet_in_force}",
            "{temporal_history_unavailable}",
        ):
            assert placeholder in body, f"{name} missing {placeholder}"

        for forbidden_state in (
            "superseded",
            "revoked",
            "not_yet_in_force",
            "unknown",
            "history: unavailable",
        ):
            assert forbidden_state in body, f"{name} must handle {forbidden_state}"

        lower = body.lower()
        assert "proibido apresentar como lei vigente" in lower or "jamais apresente" in lower
        assert "não" in lower and "confund" in lower, (
            f"{name} must explicitly distinguish not_yet_in_force from history: unavailable"
        )


def test_t1_f7_prompt_rendering_with_jl_catalog_strings(overlay_root: Path) -> None:
    locales = import_target("overlay.locales")
    prompts = import_target("overlay.prompts")

    jl = locales.load_jl("pt-BR")
    disclaimer_text = " ".join(
        [
            jl["disclaimer"]["short"],
            jl["disclaimer"]["full"],
            jl["disclaimer"]["verification"],
        ]
    )
    referrals_text = " ".join(
        [
            jl["referral"]["intro"],
            jl["referral"]["defensoria_publica"],
            jl["referral"]["oab"],
            jl["referral"]["procon_sp"],
        ]
    )
    kwargs: dict[str, Any] = {
        "question": "Quando passam a valer as sanções da LGPD?",
        "as_of": "2021-07-31",
        "jurisdiction": "br.federal",
        "context": "urn:lex:br:federal:lei:2018-08-14;13709 art. 52 (effective_from=2021-08-01)",
        "disclaimer": disclaimer_text,
        "referrals": referrals_text,
        "temporal_superseded": jl["temporal"]["superseded"],
        "temporal_not_yet_in_force": jl["temporal"]["not_yet_in_force"],
        "temporal_history_unavailable": jl["temporal"]["history_unavailable"],
    }

    prompt_ids = prompts.list_prompts()
    assert prompt_ids
    for pid in prompt_ids:
        meta = prompts.get_prompt_meta(pid)
        rendered = prompts.render_prompt(pid, **kwargs)
        assert rendered.strip()
        assert re.search(r"\{[^{}]*\}", rendered) is None, (
            f"Unresolved placeholder remains in rendered prompt {pid}"
        )
        for ph in meta["required_placeholders"]:
            expected_val = str(kwargs[ph])
            assert expected_val in rendered, (
                f"Expected rendered value for {ph!r} verbatim in prompt {pid}"
            )
