"""Tier 1 (happy-path) E2E tests for F6: CVM Parser (br.federal.cvm)."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
    load_schema,
    load_sentinels,
    raw_fixture_path,
    read_jsonl_store,
    run_overlay_cli,
    validate_corpus_doc,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_cvm_manifest(repo_root: Path) -> dict[str, Any]:
    manifest_path = repo_root / "overlay" / "manifests" / "cvm.yaml"
    assert manifest_path.is_file(), f"Missing manifest: {manifest_path}"
    return yaml.safe_load(manifest_path.read_text(encoding="utf-8"))


def test_t1_f6_manifest_v1_1_readme_and_sentinels(repo_root: Path) -> None:
    manifest = _load_cvm_manifest(repo_root)
    jsonschema.Draft202012Validator(load_schema("source-manifest.schema.json")).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["source_id"] == "cvm"
    assert manifest["parser"] == "cvm"
    assert manifest["jurisdiction"] == "br.federal.cvm"
    assert manifest["licence_status"] in {"verified", "unverified"}
    assert "cvm.gov.br" in manifest["text_source"]
    assert str(manifest.get("inventory_scope", "")).strip()

    sentinel_ids = {
        s["id"] for s in load_sentinels()["sentinels"] if s["jurisdiction"] == "br.federal.cvm"
    }
    assert len(sentinel_ids) >= 4
    assert sentinel_ids.issubset(set(manifest["core_set"]))

    readme_path = repo_root / "overlay" / "ingest" / "parsers" / "cvm" / "README.md"
    assert readme_path.is_file(), f"Missing README: {readme_path}"
    readme_text = readme_path.read_text(encoding="utf-8")
    source_choice_lines = [
        line for line in readme_text.splitlines() if re.match(r"^source_choice:\s+", line)
    ]
    assert len(source_choice_lines) == 1
    assert "cvm" in source_choice_lines[0].lower()
    assert re.search(r"licen[çc]|public domain|dom[íi]nio p[úu]blico", readme_text, re.IGNORECASE)


def test_t1_f6_cvm_sample_sentinels_revoked_status_and_capture_sha256(repo_root: Path) -> None:
    cvm = import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    docs = list(cvm.parse(raw_fixture_path("cvm/sample.json"), manifest))
    assert len(docs) == 3

    by_id = {d["id"]: d for d in docs}
    rcvm160_id = "urn:jl:cvm:resolucao:2022-07-13;160"
    rcvm175_id = "urn:jl:cvm:resolucao:2022-12-23;175"
    icvm400_id = "urn:jl:cvm:instrucao:2003-12-29;400"

    assert set(by_id.keys()) == {rcvm160_id, rcvm175_id, icvm400_id}

    for doc in docs:
        validate_normalized_doc(doc)
        assert doc["source_id"] == "cvm"
        assert doc["jurisdiction"] == "br.federal.cvm"
        assert doc.get("availability") == "full_text"
        assert len(doc["articles"]) >= 5
        sha = doc.get("capture", {}).get("sha256", "")
        assert re.fullmatch(r"[0-9a-f]{64}", sha), f"Missing/invalid capture.sha256 on {doc['id']}"

    assert by_id[rcvm160_id]["status"] == "in_force"
    assert by_id[rcvm160_id]["doc_type"] == "resolucao"
    assert str(by_id[rcvm160_id]["number"]) == "160"
    assert by_id[rcvm160_id]["date"] == "2022-07-13"

    assert by_id[rcvm175_id]["status"] == "in_force"
    assert by_id[rcvm175_id]["doc_type"] == "resolucao"
    assert str(by_id[rcvm175_id]["number"]) == "175"
    assert by_id[rcvm175_id]["date"] == "2022-12-23"

    assert by_id[icvm400_id]["status"] == "revoked"
    assert by_id[icvm400_id]["doc_type"] == "instrucao"
    assert str(by_id[icvm400_id]["number"]) == "400"
    assert by_id[icvm400_id]["date"] == "2003-12-29"


def test_t1_f6_articles_default_history_unavailable_no_fabricated_versions(
    repo_root: Path, tmp_path: Path
) -> None:
    cvm = import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    # 1. CVM payload with NO stated commencement date (neither explicit date nor gazette date)
    # MUST strictly report history in (None, "unavailable") and empty versions[].
    no_comm_payload = {
        "url": "https://conteudo.cvm.gov.br/legislacao/index.html",
        "fetched_at": "2026-12-02T23:13:26Z",
        "source_id": "cvm",
        "items": [
            {
                "synthetic_id": "urn:jl:cvm:resolucao:2020-05-04;901",
                "url": "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol901.html",
                "fetched_at": "2026-12-02T23:13:26Z",
                "http_status": 200,
                "raw_html": (
                    "<html><head><title>Resolução CVM 901</title></head><body>"
                    "<h2>Resolução CVM 901</h2>"
                    "<p>RESOLUÇÃO CVM Nº 901, DE 4 DE MAIO DE 2020.</p>"
                    "<p>Art. 1º Estabelece regras gerais.</p>"
                    "<p>Art. 2º Define deveres de informação.</p>"
                    "</body></html>"
                ),
                "extracted_text": (
                    "RESOLUÇÃO CVM Nº 901, DE 4 DE MAIO DE 2020.\n"
                    "Art. 1º Estabelece regras gerais.\n"
                    "Art. 2º Define deveres de informação."
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:resolucao:2021-03-10;902",
                "url": "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol902.html",
                "fetched_at": "2026-12-02T23:13:26Z",
                "http_status": 200,
                "raw_html": (
                    "<html><head><title>Resolução CVM 902</title></head><body>"
                    "<h2>Resolução CVM 902</h2>"
                    "<p>RESOLUÇÃO CVM Nº 902, DE 10 DE MARÇO DE 2021.</p>"
                    "<p>Art. 1º Dispõe sobre registro.</p>"
                    "<p>Art. 2º Esta Resolução entra em vigor na data de sua publicação.</p>"
                    "</body></html>"
                ),
                "extracted_text": (
                    "RESOLUÇÃO CVM Nº 902, DE 10 DE MARÇO DE 2021.\n"
                    "Art. 1º Dispõe sobre registro.\n"
                    "Art. 2º Esta Resolução entra em vigor na data de sua publicação."
                ),
            },
        ],
    }
    no_comm_path = tmp_path / "cvm_no_commencement.json"
    no_comm_path.write_text(json.dumps(no_comm_payload), encoding="utf-8")

    no_comm_docs = list(cvm.parse(no_comm_path, manifest))
    assert len(no_comm_docs) == 2
    for doc in no_comm_docs:
        validate_normalized_doc(doc)
        assert len(doc["articles"]) >= 2
        for art in doc["articles"]:
            history = art.get("history")
            assert history in (None, "unavailable"), (
                f"CVM article {art.get('number')} in {doc['id']} without commencement date "
                f"unexpectedly has history={history!r}"
            )
            assert not art.get("versions"), (
                f"CVM article {art.get('number')} in {doc['id']} without commencement date "
                "must not fabricate versions[]"
            )

    # 2. cvm/sample.json explicitly states commencement dates (Art. 100, Art. 140, Art. 61):
    # allow history in (None, "unavailable") with empty versions[], OR history == "verified"
    # ONLY when backed by non-empty schema-valid versions[] with evidence == "commencement_clause".
    docs = list(cvm.parse(raw_fixture_path("cvm/sample.json"), manifest))
    assert len(docs) == 3

    for doc in docs:
        validate_normalized_doc(doc)
        for art in doc["articles"]:
            history = art.get("history")
            versions = art.get("versions") or []
            if history in (None, "unavailable"):
                assert not versions, (
                    f"CVM article {art.get('number')} in {doc['id']} must not fabricate "
                    f"versions[] when history={history!r}"
                )
            else:
                assert history == "verified", (
                    f"CVM article {art.get('number')} in {doc['id']} has invalid history={history!r}"
                )
                assert len(versions) >= 1, (
                    f"CVM article {art.get('number')} in {doc['id']} has history='verified' "
                    "without non-empty versions[]"
                )
                for ver in versions:
                    assert ver.get("evidence") == "commencement_clause", (
                        f"CVM article {art.get('number')} in {doc['id']} has unexpected "
                        f"version evidence={ver.get('evidence')!r}"
                    )


def test_t1_f6_three_bucket_ingest_idempotent_replay_and_cli_roundtrip(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
) -> None:
    core = import_target("overlay.ingest.core")
    import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    sample_path = raw_fixture_path("cvm/sample.json")
    core_ids = [
        "urn:jl:cvm:resolucao:2022-07-13;160",
        "urn:jl:cvm:resolucao:2022-12-23;175",
        "urn:jl:cvm:instrucao:2003-12-29;400",
    ]
    manifest_local = {
        **manifest,
        "url": f"file://{sample_path}",
        "core_set": core_ids,
    }
    manifest_path = write_manifest_yaml(tmp_path, manifest_local, filename="cvm_t1.yaml")

    exit1, rep1 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit1 == 0
    assert_three_bucket_invariants(rep1)
    assert rep1["inventory_count"] == 3
    assert rep1["full_text"] == 3
    assert rep1["metadata_only"] == 0
    assert rep1["failed"] == 0
    assert rep1["core_set_coverage"] == pytest.approx(1.0)

    stored = read_jsonl_store(isolated_store_dir, "cvm")
    assert len(stored) == 3
    for doc in stored:
        assert re.fullmatch(r"[0-9a-f]{64}", doc.get("capture", {}).get("sha256", ""))

    # Idempotent replay
    exit2, rep2 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit2 == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 0
    assert rep2["duplicate"] == 3

    # CLI roundtrip via run_overlay_cli
    cli_store = tmp_path / "cli_store"
    cli_store.mkdir()
    proc = run_overlay_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(cli_store)],
    )
    assert proc.returncode == 0, f"CLI failed: {proc.stderr}\n{proc.stdout}"
    cli_docs = {d["id"]: d for d in read_jsonl_store(cli_store, "cvm")}
    assert set(cli_docs.keys()) == set(core_ids)
    assert cli_docs["urn:jl:cvm:instrucao:2003-12-29;400"]["status"] == "revoked"


def test_t1_f6_corpus_doc_projection_smoke(repo_root: Path) -> None:
    cvm = import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    docs = list(cvm.parse(raw_fixture_path("cvm/sample.json"), manifest))
    for doc in docs:
        corpus_doc = {
            "text_uid": doc["id"],
            "source": doc["source_id"],
            "jurisdiction": "BR",
            "language": "pt",
            "title": doc["title"],
            "nature": doc["doc_type"],
            "date_texte": doc["date"],
            "source_url": doc["source_url"],
            "source_asof": doc["fetched_at"][:10],
            "articles": [
                {"num": art["number"], "texte": art["text"]}
                for art in doc["articles"]
            ],
        }
        validate_corpus_doc(corpus_doc)
