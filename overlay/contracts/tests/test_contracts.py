from __future__ import annotations

import json
import re
from pathlib import Path

import jsonschema
import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[3]
CONTRACTS_DIR = REPO_ROOT / "overlay" / "contracts"
FIXTURES_DIR = REPO_ROOT / "overlay" / "fixtures"

MANIFEST_SCHEMA_PATH = CONTRACTS_DIR / "source-manifest.schema.json"
DOCUMENT_SCHEMA_PATH = CONTRACTS_DIR / "normalized-document.schema.json"
SENTINELS_SCHEMA_PATH = CONTRACTS_DIR / "sentinels.schema.json"
INTERFACES_PATH = CONTRACTS_DIR / "interfaces.md"
SENTINELS_PATH = FIXTURES_DIR / "sentinels.yaml"

VALID_JURISDICTIONS = [
    "br.federal",
    "br.sp.estadual",
    "br.sp.municipal.sao_paulo",
    "br.federal.cvm",
]


def _load_json(path: Path) -> dict:
    assert path.exists(), f"Missing required contract file: {path}"
    with path.open("r", encoding="utf-8") as fh:
        return json.load(fh)


def _extract_id_grammar_regexes() -> tuple[re.Pattern[str], re.Pattern[str]]:
    assert INTERFACES_PATH.exists(), f"Missing interfaces spec: {INTERFACES_PATH}"
    content = INTERFACES_PATH.read_text(encoding="utf-8")
    lexml_match = re.search(r"lexml_urn_regex:\s*`([^`]+)`", content)
    synthetic_match = re.search(r"synthetic_urn_regex:\s*`([^`]+)`", content)
    assert lexml_match, "interfaces.md must define lexml_urn_regex in backticks"
    assert synthetic_match, "interfaces.md must define synthetic_urn_regex in backticks"
    return re.compile(lexml_match.group(1)), re.compile(synthetic_match.group(1))


def _sample_valid_manifest() -> dict:
    return {
        "source_id": "federal",
        "url": "https://github.com/danalec/legalize-br",
        "format": "markdown",
        "parser": "federal",
        "jurisdiction": "br.federal",
        "update_cadence": "daily",
        "licence_note": "BSD-3-Clause (structure) / Public Domain (legislation)",
        "licence_status": "verified",
        "invalid_ratio_threshold": 0.05,
        "core_set": [
            "urn:lex:br:federal:constituicao:1988-10-05;1988",
            "urn:lex:br:federal:lei:1990-09-11;8078",
        ],
        "index_count_query": "autoridade=Federal AND tipoDocumento=Legislacao",
        "schema_version": "1.0.0",
    }


def _sample_valid_document() -> dict:
    return {
        "id": "urn:lex:br:federal:lei:1990-09-11;8078",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "8078",
        "date": "1990-09-11",
        "title": "Código de Defesa do Consumidor",
        "text": "Art. 1º O presente código estabelece normas de proteção e defesa do consumidor.",
        "articles": [
            {
                "number": "1",
                "text": "Art. 1º O presente código estabelece normas de proteção e defesa do consumidor.",
            }
        ],
        "consolidated": True,
        "status": "in_force",
        "licence": "Public Domain (Lei 9.610/1998, Art. 8º, IV)",
        "source_url": "https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn=urn:lex:br:federal:lei:1990-09-11;8078",
        "fetched_at": "2026-12-02T22:55:00Z",
        "schema_version": "1.0.0",
    }


def test_manifest_valid() -> None:
    schema = _load_json(MANIFEST_SCHEMA_PATH)
    manifest = _sample_valid_manifest()
    jsonschema.validate(instance=manifest, schema=schema)

    # All 4 jurisdiction enum values must be accepted
    for tag in VALID_JURISDICTIONS:
        candidate = dict(manifest, jurisdiction=tag)
        jsonschema.validate(instance=candidate, schema=schema)


def test_manifest_invalid_rejected() -> None:
    schema = _load_json(MANIFEST_SCHEMA_PATH)
    base = _sample_valid_manifest()

    # Unknown jurisdiction
    bad_jurisdiction = dict(base, jurisdiction="br.rj.estadual")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_jurisdiction, schema=schema)

    # Threshold out of bounds (> 1.0)
    bad_threshold = dict(base, invalid_ratio_threshold=1.5)
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_threshold, schema=schema)

    # Invalid licence_status enum
    bad_licence = dict(base, licence_status="unknown")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_licence, schema=schema)

    # Invalid ID inside core_set
    bad_core_set = dict(base, core_set=["not-a-valid-urn"])
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_core_set, schema=schema)

    # Missing required field
    missing_parser = dict(base)
    del missing_parser["parser"]
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=missing_parser, schema=schema)


def test_document_valid() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)

    # LexML URN document
    doc_lexml = _sample_valid_document()
    jsonschema.validate(instance=doc_lexml, schema=schema)

    # Synthetic urn:jl document
    doc_synthetic = dict(
        doc_lexml,
        id="urn:jl:cvm:resolucao:2022-07-13;160",
        source_id="cvm",
        jurisdiction="br.federal.cvm",
        doc_type="resolucao",
        number="160",
        date="2022-07-13",
        status="revoked",
        consolidated=False,
    )
    jsonschema.validate(instance=doc_synthetic, schema=schema)


def test_document_invalid_rejected() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)
    base = _sample_valid_document()

    # Invalid ID grammar
    bad_id = dict(base, id="invalid-id-123")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_id, schema=schema)

    # Invalid status enum
    bad_status = dict(base, status="repealed")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_status, schema=schema)

    # Non-boolean consolidated
    bad_consolidated = dict(base, consolidated="yes")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_consolidated, schema=schema)

    # Invalid jurisdiction
    bad_jurisdiction = dict(base, jurisdiction="fr.national")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_jurisdiction, schema=schema)

    # Missing required field
    missing_title = dict(base)
    del missing_title["title"]
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=missing_title, schema=schema)


def test_sentinels_valid() -> None:
    schema = _load_json(SENTINELS_SCHEMA_PATH)
    assert SENTINELS_PATH.exists(), f"Missing sentinels fixture: {SENTINELS_PATH}"
    with SENTINELS_PATH.open("r", encoding="utf-8") as fh:
        data = yaml.safe_load(fh)
    jsonschema.validate(instance=data, schema=schema)

    # Broken sentinel payload must be rejected
    broken = {"schema_version": "1.0.0", "sentinels": [{"id": "bad", "jurisdiction": "invalid"}]}
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=broken, schema=schema)


def test_id_grammar() -> None:
    lexml_re, synthetic_re = _extract_id_grammar_regexes()

    valid_lexml = [
        "urn:lex:br:federal:constituicao:1988-10-05;1988",
        "urn:lex:br:federal:lei:1990-09-11;8078",
        "urn:lex:br:federal:decreto.lei:1943-05-01;5452",
        "urn:lex:br:federal:decreto.lei:1940-12-07;2848",
        "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101",
        "urn:lex:br;sao.paulo:estadual:lei:2002-01-04;11030",
        "urn:lex:br;sao.paulo;sao.paulo:municipal:lei:2008-05-20;49511",
    ]
    for urn in valid_lexml:
        assert lexml_re.match(urn), f"Expected LexML URN to match: {urn}"

    valid_synthetic = [
        "urn:jl:sp_municipal:lei_organica:1990-04-04;0",
        "urn:jl:sp_municipal:lei:2014-07-31;16050",
        "urn:jl:cvm:resolucao:2022-07-13;160",
        "urn:jl:cvm:resolucao:2022-12-23;175",
        "urn:jl:fixture_stub:lei:2024-01-15;100",
    ]
    for urn in valid_synthetic:
        assert synthetic_re.match(urn), f"Expected synthetic URN to match: {urn}"

    invalid_ids = [
        "",
        "lei-8078",
        "urn:lex:fr:federal:lei:1990-09-11;8078",
        "urn:jl:cvm:resolucao:160",
        "urn:jl:CVM:resolucao:2022-07-13;160",
        "urn:lex:br:federal:lei:1990;8078;extra",
    ]
    for bad in invalid_ids:
        assert not (lexml_re.match(bad) or synthetic_re.match(bad)), (
            f"Expected invalid ID to fail id-grammar: {bad}"
        )
