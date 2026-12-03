"""Tier 1 (happy-path) E2E tests for F1: Contracts, Schemas, Sentinels & Captures."""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

import jsonschema
import yaml

from overlay.tests.e2e.harness import (
    load_captures,
    load_dated_lookups,
    load_schema,
    load_sentinels,
    parse_urn_regexes,
    raw_fixture_path,
    run_overlay_cli,
    validate_normalized_doc,
)


def test_t1_f1_all_four_schemas_validate_real_fixtures(repo_root: Path) -> None:
    sentinels = load_sentinels()
    dated_lookups = load_dated_lookups()
    fixture_stub_manifest = yaml.safe_load(
        (repo_root / "overlay" / "ingest" / "core" / "testdata" / "fixture_stub.yaml").read_text(
            encoding="utf-8"
        )
    )
    federal_manifest = yaml.safe_load(
        (repo_root / "overlay" / "manifests" / "federal.yaml").read_text(encoding="utf-8")
    )
    stub_payload = json.loads(raw_fixture_path("fixture_stub/sample.json").read_text(encoding="utf-8"))

    jsonschema.Draft202012Validator(load_schema("sentinels.schema.json")).validate(sentinels)
    jsonschema.Draft202012Validator(load_schema("dated-lookups.schema.json")).validate(dated_lookups)

    manifest_validator = jsonschema.Draft202012Validator(load_schema("source-manifest.schema.json"))
    manifest_validator.validate(fixture_stub_manifest)
    manifest_validator.validate(federal_manifest)

    assert len(stub_payload["records"]) == 2
    for rec in stub_payload["records"]:
        validate_normalized_doc(rec)


def test_t1_f1_v1_0_and_v1_1_documents_both_valid() -> None:
    doc_v1_0 = {
        "id": "urn:lex:br:federal:lei:1990-09-11;8078",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "8078",
        "date": "1990-09-11",
        "title": "Código de Defesa do Consumidor",
        "text": "Art. 1º O presente código estabelece normas de proteção e defesa do consumidor.",
        "articles": [
            "Art. 1º O presente código estabelece normas de proteção e defesa do consumidor."
        ],
        "consolidated": True,
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn=urn:lex:br:federal:lei:1990-09-11;8078",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.0.0",
    }
    validate_normalized_doc(doc_v1_0)

    doc_v1_1 = {
        "id": "urn:lex:br:federal:lei:2018-08-14;13709",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "13709",
        "date": "2018-08-14",
        "publication_date": "2018-08-15",
        "title": "Lei Geral de Proteção de Dados Pessoais",
        "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
        "articles": [
            {
                "number": "52",
                "title_path": "CAPÍTULO VIII > Seção I",
                "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                "history": "verified",
                "editorial_notes": ["Artigo republicado no DOU Edição Extra de 15/8/2018"],
                "versions": [
                    {
                        "text": "Art. 52. (Ainda não em vigor até 31/07/2021)",
                        "effective_from": "2018-08-15",
                        "effective_to": "2021-07-31",
                        "status": "not_yet_in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                    {
                        "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                        "effective_from": "2021-08-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www2.camara.leg.br/legin/fed/lei/2018/lei-13709-14-agosto-2018-787077-normaatualizada-pl.html",
        "fetched_at": "2026-12-02T23:50:29Z",
        "capture": {
            "sha256": "5ade20f12d206504f3beb13a0595d144efc891229ad0e6badcebfa97a8a83596",
            "media_type": "text/html",
            "role": "consolidated_text",
            "retrieved_at": "2026-12-02T23:50:29Z",
        },
        "schema_version": "1.1.0",
    }
    validate_normalized_doc(doc_v1_1)


def test_t1_f1_check_sentinels_cli_passes(repo_root: Path) -> None:
    proc = run_overlay_cli(
        [str(repo_root / "overlay" / "contracts" / "tests" / "check_sentinels.py")],
        module=None,
    )
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
    assert "PASS:" in proc.stdout
    for tag in ("br.federal", "br.sp.estadual", "br.sp.municipal.sao_paulo", "br.federal.cvm"):
        assert tag in proc.stdout


def test_t1_f1_check_captures_cli_passes(repo_root: Path) -> None:
    captures = load_captures()
    proc = run_overlay_cli(
        [str(repo_root / "overlay" / "contracts" / "tests" / "check_captures.py")],
        module=None,
    )
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
    assert f"PASS: verified {len(captures['captures'])} capture(s)" in proc.stdout


def test_t1_f1_check_test_first_git_ancestry_passes(repo_root: Path, contracts_root: Path) -> None:
    proc = subprocess.run(
        ["bash", str(contracts_root / "tests" / "check_test_first.sh")],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
    assert "PASS: test-first commit ordering verified" in proc.stdout


def test_t1_f1_interfaces_urn_grammar_and_raw_samples() -> None:
    lexml_re, synthetic_re = parse_urn_regexes()
    examples = [
        "urn:lex:br:federal:lei:1990-09-11;8078",
        "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101",
        "urn:jl:sp_municipal:lei_organica:1990-04-04;0",
        "urn:jl:cvm:resolucao:2022-07-13;160",
    ]
    for urn in examples:
        assert lexml_re.fullmatch(urn) or synthetic_re.fullmatch(urn), f"Failed grammar: {urn}"

    sentinels = load_sentinels()
    assert len(sentinels["sentinels"]) >= 12
    for entry in sentinels["sentinels"]:
        doc_id = entry["id"]
        assert lexml_re.fullmatch(doc_id) or synthetic_re.fullmatch(doc_id), doc_id

    fed_sample = json.loads(raw_fixture_path("federal/sample.json").read_text(encoding="utf-8"))
    assert fed_sample["source_id"] == "federal"
    assert fed_sample["senado_http_status"] == 200
    assert fed_sample["camara_http_status"] == 200
    assert fed_sample["camara_consolidated_http_status"] == 200
    assert fed_sample["senado_xml"].strip()
    assert fed_sample["camara_html"].strip()
    assert fed_sample["camara_consolidated_html"].strip()
