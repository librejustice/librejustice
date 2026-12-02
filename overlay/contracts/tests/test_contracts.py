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
DATED_LOOKUPS_SCHEMA_PATH = CONTRACTS_DIR / "dated-lookups.schema.json"
INTERFACES_PATH = CONTRACTS_DIR / "interfaces.md"
SENTINELS_PATH = FIXTURES_DIR / "sentinels.yaml"
DATED_LOOKUPS_PATH = FIXTURES_DIR / "dated_lookups.yaml"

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


# --- Amendment 1 (schema_version 1.1.0) tests (AC-1.8, AC-1.9) ---


def test_document_v1_0_still_valid() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)
    doc_v1_0 = _sample_valid_document()
    assert doc_v1_0["schema_version"] == "1.0.0"
    jsonschema.validate(instance=doc_v1_0, schema=schema)

    # String-form articles in 1.0.0 must also remain valid
    doc_str_articles = dict(doc_v1_0, articles=["Art. 1º Texto simples."])
    jsonschema.validate(instance=doc_str_articles, schema=schema)


def test_article_versions_valid() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)
    doc = dict(
        _sample_valid_document(),
        id="urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863",
        source_id="sp_estadual",
        jurisdiction="br.sp.estadual",
        doc_type="lei.complementar",
        number="863",
        date="1999-12-29",
        publication_date="1999-12-30",
        schema_version="1.1.0",
        articles=[
            {
                "number": "6",
                "text": "Artigo 6º - A cláusula de revogação deverá enumerar, expressamente, as leis ou disposições legais revogadas. (NR)",
                "history": "verified",
                "editorial_notes": [
                    '"Caput" com redação dada pela Lei Complementar nº 944, de 26/06/2003'
                ],
                "versions": [
                    {
                        "text": "Artigo 6º - A cláusula de revogação, quando necessária, deverá indicar expressamente as leis ou disposições legais revogadas.",
                        "effective_from": "1999-12-30",
                        "effective_to": "2003-07-26",
                        "status": "superseded",
                        "amended_by": None,
                        "evidence": "publication",
                    },
                    {
                        "text": "Artigo 6º - A cláusula de revogação deverá enumerar, expressamente, as leis ou disposições legais revogadas. (NR)\nParágrafo único - ...",
                        "effective_from": "2003-07-27",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "urn:lex:br;sao.paulo:estadual:lei.complementar:2003-06-26;944",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
    )
    jsonschema.validate(instance=doc, schema=schema)

    # Invalid evidence enum must be rejected
    bad_evidence = dict(doc)
    bad_evidence["articles"] = [
        {
            "number": "6",
            "text": "Artigo 6º",
            "history": "verified",
            "versions": [
                {
                    "text": "Artigo 6º",
                    "effective_from": "2003-07-27",
                    "effective_to": None,
                    "status": "in_force",
                    "amended_by": None,
                    "evidence": "inferred_guess",
                }
            ],
        }
    ]
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_evidence, schema=schema)

    # Invalid history enum must be rejected
    bad_history = dict(doc)
    bad_history["articles"] = [{"number": "6", "text": "Artigo 6º", "history": "partial"}]
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_history, schema=schema)


def test_status_not_yet_in_force() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)
    doc = dict(
        _sample_valid_document(),
        id="urn:lex:br:federal:lei:2018-08-14;13709",
        doc_type="lei",
        number="13709",
        date="2018-08-14",
        publication_date="2018-08-15",
        status="not_yet_in_force",
        schema_version="1.1.0",
    )
    jsonschema.validate(instance=doc, schema=schema)

    bad_pub_date = dict(doc, publication_date="15/08/2018")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_pub_date, schema=schema)


def test_capture_block_valid() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)
    roles = ["inventory", "act_record", "original_text", "consolidated_text", "amending_act"]
    for role in roles:
        doc = dict(
            _sample_valid_document(),
            schema_version="1.1.0",
            capture={
                "sha256": "a" * 64,
                "media_type": "text/html",
                "role": role,
                "retrieved_at": "2026-12-02T23:00:00Z",
            },
        )
        jsonschema.validate(instance=doc, schema=schema)

    bad_role = dict(
        _sample_valid_document(),
        schema_version="1.1.0",
        capture={
            "sha256": "a" * 64,
            "media_type": "text/html",
            "role": "unofficial_mirror",
            "retrieved_at": "2026-12-02T23:00:00Z",
        },
    )
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_role, schema=schema)

    bad_sha = dict(
        _sample_valid_document(),
        schema_version="1.1.0",
        capture={
            "sha256": "not-a-sha256",
            "media_type": "text/html",
            "role": "consolidated_text",
            "retrieved_at": "2026-12-02T23:00:00Z",
        },
    )
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_sha, schema=schema)


def test_manifest_text_source_valid() -> None:
    schema = _load_json(MANIFEST_SCHEMA_PATH)
    manifest = dict(
        _sample_valid_manifest(),
        schema_version="1.1.0",
        text_source="https://www2.camara.leg.br/legin/",
        discovery_sources=["https://www.lexml.gov.br/"],
        inventory_scope="All enacted federal norms in legalize-br excluding legislative bills.",
    )
    jsonschema.validate(instance=manifest, schema=schema)

    bad_text_source = dict(manifest, text_source="not-a-uri")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_text_source, schema=schema)

    bad_schema_version = dict(manifest, schema_version="2.0.0")
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_schema_version, schema=schema)


def test_availability_enum() -> None:
    schema = _load_json(DOCUMENT_SCHEMA_PATH)
    for availability in ("full_text", "metadata_only"):
        doc = dict(
            _sample_valid_document(),
            schema_version="1.1.0",
            availability=availability,
        )
        jsonschema.validate(instance=doc, schema=schema)

    bad_availability = dict(
        _sample_valid_document(),
        schema_version="1.1.0",
        availability="partial",
    )
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=bad_availability, schema=schema)


def test_dated_lookups_schema() -> None:
    schema = _load_json(DATED_LOOKUPS_SCHEMA_PATH)
    assert DATED_LOOKUPS_PATH.exists(), f"Missing dated lookups fixture: {DATED_LOOKUPS_PATH}"
    with DATED_LOOKUPS_PATH.open("r", encoding="utf-8") as fh:
        data = yaml.safe_load(fh)
    jsonschema.validate(instance=data, schema=schema)

    cases = data["cases"]
    ids = [case["id"] for case in cases]
    assert [f"DL-{i}" for i in range(1, 8)] == ids or {
        f"DL-{i}" for i in range(1, 8)
    }.issubset(set(ids))

    for case in cases:
        capture_path = REPO_ROOT / case["capture_file"]
        assert capture_path.is_file(), f"Missing capture_file for {case['id']}: {capture_path}"
        assert case["reviewed"] is True

    # A case with reviewed: false must be rejected by dated-lookups.schema.json
    unreviewed = {
        "schema_version": data["schema_version"],
        "cases": [dict(cases[0], reviewed=False)] + list(cases[1:]),
    }
    with pytest.raises(jsonschema.ValidationError):
        jsonschema.validate(instance=unreviewed, schema=schema)

