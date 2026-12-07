"""Tier 2 (boundary & invalid-input) E2E tests for F1: Contracts, Schemas, Sentinels & Captures."""

from __future__ import annotations

import copy
import shutil
from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

from overlay.tests.e2e.harness import (
    import_target,
    load_dated_lookups,
    load_schema,
    load_sentinels,
    parse_urn_regexes,
    validate_normalized_doc,
)


def _valid_manifest() -> dict[str, Any]:
    return {
        "source_id": "federal",
        "url": "https://example.org/source.tar.gz",
        "format": "json",
        "parser": "federal",
        "jurisdiction": "br.federal",
        "update_cadence": "daily",
        "licence_note": "Public Domain",
        "licence_status": "verified",
        "invalid_ratio_threshold": 0.05,
        "core_set": ["urn:lex:br:federal:lei:1990-09-11;8078"],
        "index_count_query": {"expected_count": 1},
        "schema_version": "1.1.0",
    }


def _valid_v1_1_doc() -> dict[str, Any]:
    return {
        "id": "urn:lex:br:federal:lei:2018-08-14;13709",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "13709",
        "date": "2018-08-14",
        "publication_date": "2018-08-15",
        "title": "LGPD",
        "text": "Art. 52. Sanções administrativas.",
        "articles": [
            {
                "number": "52",
                "text": "Art. 52. Sanções administrativas.",
                "history": "verified",
                "versions": [
                    {
                        "text": "Art. 52. Sanções administrativas.",
                        "effective_from": "2021-08-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": None,
                        "evidence": "commencement_clause",
                    }
                ],
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://example.org/lgpd.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "capture": {
            "sha256": "a" * 64,
            "media_type": "text/html",
            "role": "consolidated_text",
            "retrieved_at": "2026-12-02T00:00:00Z",
        },
        "schema_version": "1.1.0",
    }


def test_t2_f1_manifest_schema_rejects_unknown_fields_and_bad_boundaries() -> None:
    validator = jsonschema.Draft202012Validator(load_schema("source-manifest.schema.json"))
    base = _valid_manifest()
    assert list(validator.iter_errors(base)) == []

    mutations: list[dict[str, Any]] = [
        {**base, "unexpected_extra_key": True},
        {**base, "jurisdiction": "BR"},
        {**base, "invalid_ratio_threshold": -0.01},
        {**base, "invalid_ratio_threshold": 1.01},
        {**base, "core_set": []},
        {**base, "index_count_query": {}},
        {**base, "text_source": "ftp://unsupported.example.org/data"},
        {**base, "schema_version": "2.0.0"},
        {**base, "source_id": "Federal-BR"},
    ]
    for idx, bad in enumerate(mutations):
        errors = list(validator.iter_errors(bad))
        assert errors, f"Expected manifest schema failure for mutation #{idx}: {bad}"


def test_t2_f1_document_schema_rejects_invalid_status_date_capture_and_versions() -> None:
    validator = jsonschema.Draft202012Validator(load_schema("normalized-document.schema.json"))
    base = _valid_v1_1_doc()
    assert list(validator.iter_errors(base)) == []

    schema_invalid: list[dict[str, Any]] = [
        {**base, "status": "superseded"},
        {**base, "date": "15/08/2018"},
        {**base, "capture": {**base["capture"], "sha256": "A" * 64}},
        {**base, "capture": {**base["capture"], "role": "summary_only"}},
        {**base, "availability": "partial"},
        {
            **base,
            "articles": [
                {
                    "number": "52",
                    "text": "Art. 52.",
                    "history": "partial",
                }
            ],
        },
        {
            **base,
            "articles": [
                {
                    "number": "52",
                    "text": "Art. 52.",
                    "versions": [
                        {
                            "text": "Art. 52.",
                            "effective_from": "2021-08-01",
                            "effective_to": None,
                            "status": "in_force",
                            "amended_by": None,
                            "evidence": "rumor",
                        }
                    ],
                }
            ],
        },
    ]
    for idx, bad in enumerate(schema_invalid):
        assert list(validator.iter_errors(bad)), f"Expected schema error for #{idx}"

    # Trailing newline on id or date must be rejected by strict fullmatch validation
    bad_newline_id = copy.deepcopy(base)
    bad_newline_id["id"] = base["id"] + "\n"
    with pytest.raises((AssertionError, jsonschema.ValidationError)):
        validate_normalized_doc(bad_newline_id)

    bad_calendar_date = copy.deepcopy(base)
    bad_calendar_date["date"] = "2021-02-30"
    with pytest.raises(AssertionError, match="valid calendar date"):
        validate_normalized_doc(bad_calendar_date)


def test_t2_f1_dated_lookups_rejects_unreviewed_duplicate_or_missing_capture(
    tmp_path: Path,
) -> None:
    check_sentinels = import_target("overlay.contracts.tests.check_sentinels")
    validator = jsonschema.Draft202012Validator(load_schema("dated-lookups.schema.json"))
    valid_dl = load_dated_lookups()
    assert list(validator.iter_errors(valid_dl)) == []

    unreviewed = copy.deepcopy(valid_dl)
    unreviewed["cases"][0]["reviewed"] = False
    assert list(validator.iter_errors(unreviewed))

    bad_id = copy.deepcopy(valid_dl)
    bad_id["cases"][0]["id"] = "CASE-1"
    assert list(validator.iter_errors(bad_id))

    too_few = copy.deepcopy(valid_dl)
    too_few["cases"] = too_few["cases"][:6]
    assert list(validator.iter_errors(too_few))

    # validate_dated_lookups_data checks capture_file existence, duplicates, and DL-1..DL-7 completeness
    missing_cap = copy.deepcopy(valid_dl)
    missing_cap["cases"][0]["capture_file"] = "overlay/fixtures/raw/federal/does_not_exist.html"
    missing_cap["cases"][6]["id"] = "DL-1"  # duplicate DL-1 and missing DL-7
    errors = check_sentinels.validate_dated_lookups_data(missing_cap, repo_root=tmp_path)
    joined = "\n".join(errors)
    assert "capture_file does not exist" in joined
    assert "duplicate dated_lookups case id: DL-1" in joined
    assert "missing required dated lookup case DL-7" in joined


def test_t2_f1_verify_captures_detects_sha_unlisted_traversal_and_xml_drift(
    repo_root: Path, tmp_path: Path
) -> None:
    check_captures = import_target("overlay.contracts.tests.check_captures")
    fixtures_src = repo_root / "overlay" / "fixtures"
    fixtures_dst = tmp_path / "overlay" / "fixtures"
    fixtures_dst.mkdir(parents=True, exist_ok=True)
    shutil.copy2(fixtures_src / "captures.yaml", fixtures_dst / "captures.yaml")
    shutil.copytree(fixtures_src / "raw", fixtures_dst / "raw")

    assert check_captures.verify_captures(tmp_path) == []

    # 1. Tamper file bytes -> sha256 mismatch
    target_md = fixtures_dst / "raw" / "federal" / "enacted_legalize_br_sample.md"
    orig_bytes = target_md.read_bytes()
    target_md.write_bytes(orig_bytes + b"\ntampered\n")
    errs_sha = check_captures.verify_captures(tmp_path)
    assert any("sha256 mismatch" in e for e in errs_sha)
    target_md.write_bytes(orig_bytes)

    # 2. Unlisted file under raw/ -> flagged
    unlisted = fixtures_dst / "raw" / "federal" / "stray_unlisted.txt"
    unlisted.write_text("stray", encoding="utf-8")
    errs_unlisted = check_captures.verify_captures(tmp_path)
    assert any("Unlisted raw file" in e for e in errs_unlisted)
    unlisted.unlink()

    # 3. Path traversal & XML record_count bool/mismatch -> flagged
    cap_path = fixtures_dst / "captures.yaml"
    cap_data = yaml.safe_load(cap_path.read_text(encoding="utf-8"))
    cap_bad = copy.deepcopy(cap_data)
    cap_bad["captures"].append(
        {
            "path": "overlay/fixtures/captures.yaml",
            "sha256": "0" * 64,
            "media_type": "text/yaml",
            "role": "inventory",
            "url": "https://example.org/escape",
            "fetched_at": "2026-12-02T00:00:00Z",
        }
    )
    for entry in cap_bad["captures"]:
        if entry["path"].endswith("alesp_normas_excerpt.xml"):
            entry["record_count"] = True
    cap_path.write_text(yaml.safe_dump(cap_bad, sort_keys=False), encoding="utf-8")
    errs_bad = check_captures.verify_captures(tmp_path)
    assert any("must reside under" in e for e in errs_bad)
    assert any("must be a positive integer" in e for e in errs_bad)

    # 4. XML record_count integer mismatch -> flagged
    cap_mismatch = copy.deepcopy(cap_data)
    for entry in cap_mismatch["captures"]:
        if entry["path"].endswith("alesp_normas_excerpt.xml"):
            entry["record_count"] = 999
    cap_path.write_text(yaml.safe_dump(cap_mismatch, sort_keys=False), encoding="utf-8")
    errs_xml = check_captures.verify_captures(tmp_path)
    assert any("does not match record_count" in e for e in errs_xml)


def test_t2_f1_sentinels_min_items_and_urn_fullmatch_boundaries() -> None:
    validator = jsonschema.Draft202012Validator(load_schema("sentinels.schema.json"))
    sentinels = load_sentinels()

    too_few = copy.deepcopy(sentinels)
    too_few["sentinels"] = too_few["sentinels"][:11]
    assert list(validator.iter_errors(too_few))

    bad_status = copy.deepcopy(sentinels)
    bad_status["sentinels"][0]["expected_status"] = "not_yet_in_force"
    assert list(validator.iter_errors(bad_status))

    missing_title = copy.deepcopy(sentinels)
    del missing_title["sentinels"][0]["title"]
    assert list(validator.iter_errors(missing_title))

    lexml_re, synthetic_re = parse_urn_regexes()
    invalid_urns = [
        "urn:lex:br:federal:lei:1990-09-11;8078\n",
        "urn:jl:CVM:resolucao:2022-07-13;160",
        "urn:jl:cvm:resolucao:2022-07;160",
        "urn:lex:us:federal:lei:1990-09-11;8078",
    ]
    for bad_urn in invalid_urns:
        assert not (lexml_re.fullmatch(bad_urn) or synthetic_re.fullmatch(bad_urn)), bad_urn
