"""Tier 2 (boundary & invalid-input) E2E tests for F6: CVM Parser (br.federal.cvm)."""

from __future__ import annotations

import email.message
import io
import json
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Self

import jsonschema
import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
    raw_fixture_path,
    read_jsonl_store,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_cvm_manifest(repo_root: Path) -> dict[str, Any]:
    manifest_path = repo_root / "overlay" / "manifests" / "cvm.yaml"
    assert manifest_path.is_file(), f"Missing manifest: {manifest_path}"
    return yaml.safe_load(manifest_path.read_text(encoding="utf-8"))


class _BytesResp:
    def __init__(self, payload: bytes) -> None:
        self._bio = io.BytesIO(payload)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_args: object) -> None:
        return None

    def read(self, n: int = -1) -> bytes:
        return self._bio.read(n)


def test_t2_f6_wrapper_html_without_extracted_text_yields_metadata_only(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    cvm = import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    sample = json.loads(raw_fixture_path("cvm/sample.json").read_text(encoding="utf-8"))
    wrapper_item = dict(sample["items"][0])
    wrapper_item.pop("extracted_text", None)
    wrapper_item.pop("consolidated_docx_url", None)
    wrapper_item.pop("consolidated_pdf_url", None)
    wrapper_payload = {
        "url": sample["url"],
        "fetched_at": sample["fetched_at"],
        "source_id": "cvm",
        "items": [wrapper_item],
    }
    wrapper_path = tmp_path / "cvm_wrapper_only.json"
    wrapper_path.write_text(json.dumps(wrapper_payload), encoding="utf-8")

    docs = list(cvm.parse(wrapper_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)
    assert doc.get("availability") == "metadata_only"
    assert doc["consolidated"] is False

    wrapper_manifest = {
        **manifest,
        "url": f"file://{wrapper_path}",
        "core_set": [wrapper_item["synthetic_id"]],
    }
    mpath = write_manifest_yaml(tmp_path, wrapper_manifest, filename="cvm_wrapper.yaml")
    exit_code, rep = core.run_ingest(manifest_path=mpath, store_dir=isolated_store_dir)
    assert exit_code == 0
    assert rep["inventory_count"] == 1
    assert rep["full_text"] == 0
    assert rep["metadata_only"] == 1
    assert_three_bucket_invariants(rep)
    stored = read_jsonl_store(isolated_store_dir, "cvm")
    assert stored[0]["availability"] == "metadata_only"


def test_t2_f6_truncated_inventory_raises_incomplete_inventory_and_preserves_store(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    cvm = import_target("overlay.ingest.parsers.cvm")
    parse_inventory = getattr(cvm, "parse_inventory", None)
    count_inventory = getattr(cvm, "count_inventory", None)
    if not callable(parse_inventory) or not callable(count_inventory):
        pytest.fail("cvm must export parse_inventory and count_inventory")

    manifest = _load_cvm_manifest(repo_root)
    sample_path = raw_fixture_path("cvm/sample.json")
    seed_manifest = {
        **manifest,
        "url": f"file://{sample_path}",
        "core_set": ["urn:jl:cvm:resolucao:2022-07-13;160"],
    }
    seed_mpath = write_manifest_yaml(tmp_path, seed_manifest, filename="cvm_seed.yaml")
    assert core.run_ingest(manifest_path=seed_mpath, store_dir=isolated_store_dir)[0] == 0
    store_file = isolated_store_dir / "cvm.jsonl"
    prior_bytes = store_file.read_bytes()

    trunc_json = tmp_path / "cvm_truncated.json"
    trunc_json.write_text('{"source_id": "cvm", "items": [{"synthetic_id": "urn:jl:cvm:', encoding="utf-8")
    trunc_manifest = {**seed_manifest, "url": f"file://{trunc_json}"}
    trunc_mpath = write_manifest_yaml(tmp_path, trunc_manifest, filename="cvm_trunc.yaml")

    exit_err, rep_err = core.run_ingest(manifest_path=trunc_mpath, store_dir=isolated_store_dir)
    assert exit_err != 0
    assert rep_err["status"] == "error"
    assert store_file.read_bytes() == prior_bytes

    with pytest.raises(core.IncompleteInventoryError):
        list(cvm.parse(trunc_json, manifest))
    with pytest.raises(core.IncompleteInventoryError):
        parse_inventory(trunc_json, manifest)
    with pytest.raises(core.IncompleteInventoryError):
        count_inventory(trunc_json, manifest)


def test_t2_f6_failed_per_act_fetch_bucket_and_threshold_preservation(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    core = import_target("overlay.ingest.core")
    cvm = import_target("overlay.ingest.parsers.cvm")
    parse_inventory = getattr(cvm, "parse_inventory", None)
    if not callable(parse_inventory):
        pytest.fail("cvm must export parse_inventory")

    manifest = _load_cvm_manifest(repo_root)
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    index_html = (
        "<!DOCTYPE html><html><body>"
        "<ul>"
        "<li><a href='https://conteudo.cvm.gov.br/legislacao/resolucoes/resol160.html'>Resolução CVM 160</a></li>"
        "<li><a href='https://conteudo.cvm.gov.br/legislacao/resolucoes/resol999.html'>Resolução CVM 999</a></li>"
        "</ul>"
        "</body></html>"
    ).encode("utf-8")
    act160_html = (
        "<!DOCTYPE html><html><head><title>Resolução CVM 160</title></head><body>"
        "<h2>Resolução CVM 160</h2>"
        "<p>RESOLUÇÃO CVM Nº 160, DE 13 DE JULHO DE 2022</p>"
        "<p>Art. 1º Esta Resolução dispõe sobre o rito de registro de ofertas públicas.</p>"
        "</body></html>"
    ).encode("utf-8")

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "resol160.html" in url_str:
            return _BytesResp(act160_html)
        if "resol999.html" in url_str:
            raise urllib.error.HTTPError(
                url_str, 500, "Internal Server Error", hdrs=email.message.Message(), fp=io.BytesIO(b"")
            )
        return _BytesResp(index_html)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)

    index_url = "https://conteudo.cvm.gov.br/legislacao/resolucoes.html"
    tol_manifest = {
        **manifest,
        "url": index_url,
        "invalid_ratio_threshold": 0.6,
        "core_set": ["urn:jl:cvm:resolucao:2022-07-13;160"],
    }
    inv = parse_inventory(index_url, tol_manifest)
    assert inv.inventory_count == 2
    assert len(list(inv.failures)) == 1

    tol_path = write_manifest_yaml(tmp_path, tol_manifest, filename="cvm_tol.yaml")
    exit_ok, rep_ok = core.run_ingest(manifest_path=tol_path, store_dir=isolated_store_dir)
    assert exit_ok == 0
    assert rep_ok["inventory_count"] == 2
    assert rep_ok["failed"] == 1
    assert_three_bucket_invariants(rep_ok)

    store_file = isolated_store_dir / "cvm.jsonl"
    prior_bytes = store_file.read_bytes()

    strict_manifest = {**tol_manifest, "invalid_ratio_threshold": 0.1}
    strict_path = write_manifest_yaml(tmp_path, strict_manifest, filename="cvm_strict.yaml")
    exit_err, rep_err = core.run_ingest(manifest_path=strict_path, store_dir=isolated_store_dir)
    assert exit_err == 1
    assert rep_err["status"] == "error"
    assert store_file.read_bytes() == prior_bytes


def test_t2_f6_revocation_variants_and_ambiguous_unknown_status(
    repo_root: Path, tmp_path: Path
) -> None:
    cvm = import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    payload = {
        "url": "https://conteudo.cvm.gov.br/legislacao/index.html",
        "fetched_at": "2026-12-02T23:13:26Z",
        "source_id": "cvm",
        "items": [
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2005-01-10;415",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst415.html",
                "fetched_at": "2026-12-02T23:13:26Z",
                "raw_html": "<html><head><title>Instrução CVM 415 (Revogada)</title></head><body><h2>Instrução CVM 415 (Revogada)</h2></body></html>",
                "extracted_text": "INSTRUÇÃO CVM Nº 415, DE 10 DE JANEIRO DE 2005.\nArt. 1º Dispõe sobre ofertas.",
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2010-03-15;480",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst480.html",
                "fetched_at": "2026-12-02T23:13:26Z",
                "raw_html": "<html><head><title>Instrução CVM 480</title></head><body><h2>Instrução CVM 480</h2><p>Revogada pela Resolução CVM nº 80, de 29 de março de 2022.</p></body></html>",
                "extracted_text": "INSTRUÇÃO CVM Nº 480, DE 15 DE MARÇO DE 2010.\nArt. 1º O registro de emissores.",
            },
            {
                "synthetic_id": "urn:jl:cvm:deliberacao:2018-06-01;799",
                "url": "https://conteudo.cvm.gov.br/legislacao/deliberacoes/delib799.html",
                "fetched_at": "2026-12-02T23:13:26Z",
                "raw_html": "<html><head><title>Deliberação CVM 799</title></head><body><h2>Deliberação CVM 799</h2><p>Situação: indeterminada / em revisão.</p></body></html>",
                "extracted_text": "DELIBERAÇÃO CVM Nº 799, DE 1º DE JUNHO DE 2018.\nArt. 1º Estabelece procedimento.",
            },
        ],
    }
    variants_path = tmp_path / "cvm_variants.json"
    variants_path.write_text(json.dumps(payload), encoding="utf-8")

    docs = {d["id"]: d for d in cvm.parse(variants_path, manifest)}
    assert len(docs) == 3
    for doc in docs.values():
        validate_normalized_doc(doc)

    assert docs["urn:jl:cvm:instrucao:2005-01-10;415"]["status"] == "revoked"
    assert docs["urn:jl:cvm:instrucao:2010-03-15;480"]["status"] == "revoked"
    assert docs["urn:jl:cvm:deliberacao:2018-06-01;799"]["status"] == "unknown"


def test_t2_f6_malformed_input_bad_capture_sha256_and_invalid_synthetic_urn_rejected(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    cvm = import_target("overlay.ingest.parsers.cvm")
    manifest = _load_cvm_manifest(repo_root)

    # Validate schema rejects bad capture.sha256 and invalid synthetic URN
    base_doc = {
        "id": "urn:jl:cvm:resolucao:2022-07-13;160",
        "source_id": "cvm",
        "jurisdiction": "br.federal.cvm",
        "doc_type": "resolucao",
        "number": "160",
        "date": "2022-07-13",
        "title": "Resolução CVM 160",
        "text": "Art. 1º Teste.",
        "articles": [{"number": "1", "text": "Art. 1º Teste."}],
        "consolidated": False,
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol160.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
        "capture": {
            "sha256": "0" * 64,
            "media_type": "application/json",
            "role": "act_record",
            "retrieved_at": "2026-12-02T00:00:00Z",
        },
    }
    validate_normalized_doc(base_doc)

    bad_sha_doc = {
        **base_doc,
        "capture": {**base_doc["capture"], "sha256": "NOT_VALID_HEX"},
    }
    with pytest.raises(Exception):
        validate_normalized_doc(bad_sha_doc)

    bad_urn_doc = {**base_doc, "id": "urn:jl:CVM:resolucao:2022-07-13;160"}
    with pytest.raises((AssertionError, jsonschema.ValidationError)):
        validate_normalized_doc(bad_urn_doc)

    # Seed valid store, then run ingest on empty/malformed CVM inputs -> must fail & preserve store
    seed_manifest = {
        **manifest,
        "url": f"file://{raw_fixture_path('cvm/sample.json')}",
        "core_set": ["urn:jl:cvm:resolucao:2022-07-13;160"],
    }
    seed_mpath = write_manifest_yaml(tmp_path, seed_manifest, filename="cvm_seed2.yaml")
    assert core.run_ingest(manifest_path=seed_mpath, store_dir=isolated_store_dir)[0] == 0
    store_file = isolated_store_dir / "cvm.jsonl"
    prior_bytes = store_file.read_bytes()

    for fname, content in (
        ("empty.json", ""),
        ("empty_items.json", '{"source_id": "cvm", "items": []}'),
        ("corrupt.json", "{not-json"),
    ):
        bad_file = tmp_path / fname
        bad_file.write_text(content, encoding="utf-8")
        bad_manifest = {**seed_manifest, "url": f"file://{bad_file}"}
        bad_mpath = write_manifest_yaml(tmp_path, bad_manifest, filename=f"cvm_{fname}.yaml")
        exit_code, report = core.run_ingest(manifest_path=bad_mpath, store_dir=isolated_store_dir)
        assert exit_code != 0
        assert report["status"] == "error"
        assert store_file.read_bytes() == prior_bytes

    with pytest.raises((core.IncompleteInventoryError, ValueError)):
        list(cvm.parse(tmp_path / "corrupt.json", manifest))
