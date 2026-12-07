"""Tier 2 (boundary & invalid-input) E2E tests for F5: SP Municipal Parser (br.sp.municipal.sao_paulo)."""

from __future__ import annotations

import email.message
import io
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
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_sp_municipal_manifest(repo_root: Path) -> dict[str, Any]:
    manifest_path = repo_root / "overlay" / "manifests" / "sp_municipal.yaml"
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


def test_t2_f5_missing_catalogue_results_page_raises_and_preserves_store(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    core = import_target("overlay.ingest.core")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    parse_inventory = getattr(sp_municipal, "parse_inventory", None)
    if not callable(parse_inventory):
        pytest.fail("sp_municipal must export parse_inventory")

    manifest = _load_sp_municipal_manifest(repo_root)
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    # Seed valid store first
    seed_path = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    seed_manifest = {
        **manifest,
        "url": f"file://{seed_path}",
        "core_set": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
    }
    seed_mpath = write_manifest_yaml(tmp_path, seed_manifest, filename="muni_seed.yaml")
    assert core.run_ingest(manifest_path=seed_mpath, store_dir=isolated_store_dir)[0] == 0
    store_file = isolated_store_dir / "sp_municipal.jsonl"
    prior_bytes = store_file.read_bytes()

    # Case A: truncated catalogue/HTML results file
    trunc_html = tmp_path / "truncated_results.html"
    trunc_html.write_text(
        "<!DOCTYPE html><html><body><div class='search-results'><a href='/leis/lei-1'>Lei 1",
        encoding="utf-8",
    )
    trunc_manifest = {**seed_manifest, "url": f"file://{trunc_html}"}
    trunc_mpath = write_manifest_yaml(tmp_path, trunc_manifest, filename="muni_trunc.yaml")
    exit_trunc, rep_trunc = core.run_ingest(manifest_path=trunc_mpath, store_dir=isolated_store_dir)
    assert exit_trunc != 0
    assert rep_trunc["status"] == "error"
    assert store_file.read_bytes() == prior_bytes

    with pytest.raises(core.IncompleteInventoryError):
        parse_inventory(trunc_html, manifest)

    # Case B: missing/HTTP-500 paginated search results page (page 2 missing)
    page1_html = (
        "<!DOCTYPE html><html><body>"
        "<div class='search-results'>"
        "<a href='/leis/lei-13392-de-17-de-julho-de-2002/consolidado'>Lei 13.392/2002</a>"
        "</div>"
        "<ul class='pagination'><li class='next'><a href='?page=2'>Próxima</a></li></ul>"
        "</body></html>"
    ).encode("utf-8")
    lei_bytes = seed_path.read_bytes()

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "page=2" in url_str:
            raise urllib.error.HTTPError(
                url_str, 404, "Not Found", hdrs=email.message.Message(), fp=io.BytesIO(b"")
            )
        if "lei-13392" in url_str:
            return _BytesResp(lei_bytes)
        return _BytesResp(page1_html)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)
    cat_url = "https://legislacao.prefeitura.sp.gov.br/pesquisa?page=1"
    cat_manifest = {**seed_manifest, "url": cat_url}
    cat_mpath = write_manifest_yaml(tmp_path, cat_manifest, filename="muni_missing_page.yaml")

    exit_cat, rep_cat = core.run_ingest(manifest_path=cat_mpath, store_dir=isolated_store_dir)
    assert exit_cat != 0
    assert rep_cat["status"] == "error"
    assert store_file.read_bytes() == prior_bytes
    with pytest.raises(core.IncompleteInventoryError):
        parse_inventory(cat_url, cat_manifest)


def test_t2_f5_unannotated_article_history_unavailable_and_unconsolidated_flag(
    repo_root: Path, tmp_path: Path
) -> None:
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    resolve_fn = getattr(sp_municipal, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("sp_municipal must export resolve_article_at")

    manifest = _load_sp_municipal_manifest(repo_root)
    doc = list(
        sp_municipal.parse(
            raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html"), manifest
        )
    )[0]

    # Unannotated articles in Lei 13.392/2002 (Art. 3, 4, 5, 6) carry history="unavailable"
    by_num = {a["number"]: a for a in doc["articles"]}
    for unannotated in ("3", "4", "5", "6"):
        assert unannotated in by_num
        assert by_num[unannotated].get("history", "unavailable") == "unavailable"
        res = resolve_fn(doc, unannotated, "2023-01-01")
        assert res["status"] == "unknown"
        assert res["history"] == "unavailable"

    # Original HTML without consolidated/amendment markers must set consolidated=False
    orig_html = tmp_path / "lei_original_9999.html"
    orig_html.write_text(
        "<!DOCTYPE html><html lang='pt-BR'><head>"
        "<title>LEI Nº 9.999 DE 10 DE MAIO DE 2000</title></head><body>"
        "<div class='col s12 customStyle'>"
        "<p>LEI Nº 9.999, DE 10 DE MAIO DE 2000</p>"
        "<p>Art. 1º Fica instituído programa municipal de apoio.</p>"
        "<p>Art. 2º Esta lei entra em vigor na data de sua publicação.</p>"
        "</div></body></html>",
        encoding="utf-8",
    )
    orig_docs = list(sp_municipal.parse(orig_html, manifest))
    assert len(orig_docs) == 1
    validate_normalized_doc(orig_docs[0])
    assert orig_docs[0]["consolidated"] is False


def test_t2_f5_failed_act_fetch_bucket_and_threshold_store_preservation(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    core = import_target("overlay.ingest.core")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    parse_inventory = getattr(sp_municipal, "parse_inventory", None)
    if not callable(parse_inventory):
        pytest.fail("sp_municipal must export parse_inventory")

    manifest = _load_sp_municipal_manifest(repo_root)
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    lei_bytes = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html").read_bytes()
    catalogue_html = (
        "<!DOCTYPE html><html><body><div class='search-results'>"
        "<a href='/leis/lei-13392-de-17-de-julho-de-2002/consolidado'>Lei 13.392/2002</a>"
        "<a href='/leis/lei-99999-de-01-de-janeiro-de-2020/consolidado'>Lei 99.999/2020</a>"
        "</div></body></html>"
    ).encode("utf-8")

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "lei-13392" in url_str:
            return _BytesResp(lei_bytes)
        if "lei-99999" in url_str:
            raise urllib.error.HTTPError(
                url_str, 500, "Internal Server Error", hdrs=email.message.Message(), fp=io.BytesIO(b"")
            )
        return _BytesResp(catalogue_html)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)

    cat_url = "https://legislacao.prefeitura.sp.gov.br/pesquisa"
    tol_manifest = {
        **manifest,
        "url": cat_url,
        "invalid_ratio_threshold": 0.6,
        "core_set": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
    }
    inv = parse_inventory(cat_url, tol_manifest)
    assert inv.inventory_count == 2
    assert len(list(inv.failures)) == 1

    tol_path = write_manifest_yaml(tmp_path, tol_manifest, filename="muni_tol.yaml")
    exit_ok, rep_ok = core.run_ingest(manifest_path=tol_path, store_dir=isolated_store_dir)
    assert exit_ok == 0
    assert rep_ok["inventory_count"] == 2
    assert rep_ok["failed"] == 1
    assert rep_ok["full_text"] == 1
    assert_three_bucket_invariants(rep_ok)

    store_file = isolated_store_dir / "sp_municipal.jsonl"
    prior_bytes = store_file.read_bytes()

    strict_manifest = {**tol_manifest, "invalid_ratio_threshold": 0.1}
    strict_path = write_manifest_yaml(tmp_path, strict_manifest, filename="muni_strict.yaml")
    exit_err, rep_err = core.run_ingest(manifest_path=strict_path, store_dir=isolated_store_dir)
    assert exit_err == 1
    assert rep_err["status"] == "error"
    assert store_file.read_bytes() == prior_bytes


def test_t2_f5_invalid_inciso_lookup_and_invalid_as_of_rejected(repo_root: Path) -> None:
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    resolve_fn = getattr(sp_municipal, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("sp_municipal must export resolve_article_at")

    manifest = _load_sp_municipal_manifest(repo_root)
    doc = list(
        sp_municipal.parse(
            raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html"), manifest
        )
    )[0]

    for missing_key in ("2, IX", "99", "99, I"):
        res = resolve_fn(doc, missing_key, "2023-01-01")
        assert res["status"] == "unknown"
        assert res["history"] == "unavailable"
        assert res["text"] == ""

    for bad_date in ("2023-02-29", "2023/01/01", "invalid", ""):
        with pytest.raises(ValueError):
            resolve_fn(doc, "2, I", bad_date)


def test_t2_f5_synthetic_urn_strictness_and_truncated_empty_html_rejected(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    manifest = _load_sp_municipal_manifest(repo_root)

    # Invalid synthetic URNs must fail strict validation and never enter store
    for bad_id in (
        "urn:jl:SP_MUNICIPAL:lei:2002-07-17;13392",
        "urn:jl:sp_municipal:lei:2002-07-17",
        "lei-13392-2002",
        "urn:jl:sp_municipal:lei:2002-07-17;13392\n",
    ):
        bad_doc = {
            "id": bad_id,
            "source_id": "sp_municipal",
            "jurisdiction": "br.sp.municipal.sao_paulo",
            "doc_type": "lei",
            "number": "13392",
            "date": "2002-07-17",
            "title": "Lei 13.392/2002",
            "text": "Art. 1º Teste.",
            "articles": [{"number": "1", "text": "Art. 1º Teste."}],
            "consolidated": True,
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": "https://legislacao.prefeitura.sp.gov.br/leis/lei-13392",
            "fetched_at": "2026-12-02T00:00:00Z",
            "schema_version": "1.1.0",
        }
        with pytest.raises((AssertionError, jsonschema.ValidationError)):
            validate_normalized_doc(bad_doc)

    # Empty and truncated HTML inputs must reject cleanly without store commit
    for fname, content in (
        ("empty.html", ""),
        ("whitespace.html", "   \n  "),
        ("truncated_act.html", "<!DOCTYPE html><html><body><div class='col s12 customStyle'><p>Art. 1º"),
    ):
        bad_path = tmp_path / fname
        bad_path.write_text(content, encoding="utf-8")
        bad_manifest = {
            **manifest,
            "url": f"file://{bad_path}",
            "core_set": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
        }
        bad_mpath = write_manifest_yaml(tmp_path, bad_manifest, filename=f"{fname}.yaml")
        exit_code, report = core.run_ingest(manifest_path=bad_mpath, store_dir=isolated_store_dir)
        assert exit_code != 0
        assert report["status"] == "error"
        assert not (isolated_store_dir / "sp_municipal.jsonl").exists()

    with pytest.raises((core.IncompleteInventoryError, ValueError)):
        list(sp_municipal.parse(tmp_path / "empty.html", manifest))
