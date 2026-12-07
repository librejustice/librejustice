"""Tier 2 (boundary & invalid-input) E2E tests for F4: SP Estadual Parser (br.sp.estadual)."""

from __future__ import annotations

import email.message
import io
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Self

import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
    load_captures,
    load_dated_lookups,
    raw_fixture_path,
    read_jsonl_store,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_sp_estadual_manifest(repo_root: Path) -> dict[str, Any]:
    manifest_path = repo_root / "overlay" / "manifests" / "sp_estadual.yaml"
    assert manifest_path.is_file(), f"Missing manifest: {manifest_path}"
    return yaml.safe_load(manifest_path.read_text(encoding="utf-8"))


def _capture_sha(rel_path: str) -> str:
    for entry in load_captures()["captures"]:
        if entry["path"] == rel_path:
            return entry["sha256"]
    raise KeyError(f"Missing capture entry: {rel_path}")


def _dated_lookup(case_id: str) -> dict[str, Any]:
    for case in load_dated_lookups()["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup: {case_id}")


class _BytesResp:
    def __init__(self, payload: bytes) -> None:
        self._bio = io.BytesIO(payload)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_args: object) -> None:
        return None

    def read(self, n: int = -1) -> bytes:
        return self._bio.read(n)


def test_t2_f4_truncated_alesp_xml_raises_incomplete_inventory_and_preserves_store(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    # Seed valid store first
    valid_path = raw_fixture_path("sp_estadual/sample.json")
    seed_manifest = {
        **manifest,
        "url": f"file://{valid_path}",
        "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
    }
    seed_manifest_path = write_manifest_yaml(tmp_path, seed_manifest, filename="sp_seed.yaml")
    exit_ok, _ = core.run_ingest(manifest_path=seed_manifest_path, store_dir=isolated_store_dir)
    assert exit_ok == 0
    store_file = isolated_store_dir / "sp_estadual.jsonl"
    prior_bytes = store_file.read_bytes()

    # Truncate alesp_normas_excerpt.xml mid-<norma> before </normas>
    xml_raw = raw_fixture_path("sp_estadual/alesp_normas_excerpt.xml").read_text(encoding="utf-8")
    trunc_xml = tmp_path / "alesp_truncated.xml"
    trunc_xml.write_text(xml_raw[: len(xml_raw) // 2], encoding="utf-8")

    trunc_manifest = {**seed_manifest, "url": f"file://{trunc_xml}"}
    trunc_manifest_path = write_manifest_yaml(tmp_path, trunc_manifest, filename="sp_trunc.yaml")

    exit_err, rep_err = core.run_ingest(manifest_path=trunc_manifest_path, store_dir=isolated_store_dir)
    assert exit_err != 0
    assert rep_err["status"] == "error"
    assert store_file.read_bytes() == prior_bytes

    with pytest.raises(core.IncompleteInventoryError):
        list(sp_estadual.parse(trunc_xml, manifest))
    parse_inventory = getattr(sp_estadual, "parse_inventory", None)
    if not callable(parse_inventory):
        pytest.fail("sp_estadual must export parse_inventory")
    with pytest.raises(core.IncompleteInventoryError):
        parse_inventory(trunc_xml, manifest)
    count_inventory = getattr(sp_estadual, "count_inventory", None)
    if not callable(count_inventory):
        pytest.fail("sp_estadual must export count_inventory")
    with pytest.raises(core.IncompleteInventoryError):
        count_inventory(trunc_xml, manifest)


def test_t2_f4_original_html_unconsolidated_and_unknown_history(repo_root: Path) -> None:
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    resolve_fn = getattr(sp_estadual, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("sp_estadual must export resolve_article_at")

    manifest = _load_sp_estadual_manifest(repo_root)
    orig_rel = "overlay/fixtures/raw/sp_estadual/lc863_1999_original.html"
    orig_path = repo_root / orig_rel

    docs = list(sp_estadual.parse(orig_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)

    assert doc["consolidated"] is False
    assert doc["status"] in {"in_force", "unknown"}
    assert doc.get("availability") == "full_text"
    assert doc["capture"]["sha256"] == _capture_sha(orig_rel)

    # Original text alone lacks version/commencement evidence: must never fabricate verified history
    for art in doc["articles"]:
        assert art.get("history", "unavailable") == "unavailable"
        assert not art.get("versions")

    res = resolve_fn(doc, "6", "2003-07-26")
    assert res["status"] == "unknown"
    assert res["history"] == "unavailable"


def test_t2_f4_failed_act_fetch_bucket_and_threshold_store_preservation(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    core = import_target("overlay.ingest.core")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    parse_inventory = getattr(sp_estadual, "parse_inventory", None)
    if not callable(parse_inventory):
        pytest.fail("sp_estadual must export parse_inventory")

    manifest = _load_sp_estadual_manifest(repo_root)
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    # Seed valid store first
    seed_manifest = {
        **manifest,
        "url": f"file://{raw_fixture_path('sp_estadual/lc863_1999_versioned.html')}",
        "core_set": ["urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"],
    }
    seed_path = write_manifest_yaml(tmp_path, seed_manifest, filename="sp_seed_fail.yaml")
    assert core.run_ingest(manifest_path=seed_path, store_dir=isolated_store_dir)[0] == 0
    store_file = isolated_store_dir / "sp_estadual.jsonl"
    assert store_file.is_file()

    two_normas_xml = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<normas source_url="https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml" '
        'source_total_records="2" source_last_modified="2026-12-02T10:05:05Z" fetched_at="2026-12-03T00:23:05Z">\n'
        "  <norma><data>1999-12-29</data><ementa>LC 863/1999</ementa><idNorma>8716</idNorma>"
        "<dataDO>1999-12-30</dataDO><numero>863</numero><idTipo>2</idTipo><situacao>1</situacao>"
        "<urlFicha>https://www.al.sp.gov.br/norma/8716</urlFicha></norma>\n"
        "  <norma><data>2003-06-26</data><ementa>LC 944/2003</ementa><idNorma>2035</idNorma>"
        "<dataDO>2003-06-27</dataDO><numero>944</numero><idTipo>2</idTipo><situacao>1</situacao>"
        "<urlFicha>https://www.al.sp.gov.br/norma/2035</urlFicha></norma>\n"
        "</normas>\n"
    ).encode("utf-8")
    lc863_html = raw_fixture_path("sp_estadual/lc863_1999_versioned.html").read_bytes()

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "normas.xml" in url_str:
            return _BytesResp(two_normas_xml)
        if "8716" in url_str or "863" in url_str:
            return _BytesResp(lc863_html)
        raise urllib.error.HTTPError(
            url_str, 500, "Internal Server Error", hdrs=email.message.Message(), fp=io.BytesIO(b"")
        )

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)

    xml_url = "https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml"
    base_icq = (
        manifest.get("index_count_query")
        if isinstance(manifest.get("index_count_query"), dict)
        else {}
    )
    tolerant_manifest = {
        **manifest,
        "url": xml_url,
        "invalid_ratio_threshold": 0.6,
        "core_set": ["urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"],
        "index_count_query": {**base_icq, "fetch_acts": True},
    }
    inv = parse_inventory(xml_url, tolerant_manifest)
    assert inv.inventory_count == 2
    assert len(list(inv.failures)) == 1

    tol_path = write_manifest_yaml(tmp_path, tolerant_manifest, filename="sp_tol.yaml")
    exit_ok, rep_ok = core.run_ingest(manifest_path=tol_path, store_dir=isolated_store_dir)
    assert exit_ok == 0
    assert rep_ok["inventory_count"] == 2
    assert rep_ok["failed"] == 1
    assert rep_ok["full_text"] >= 1
    assert_three_bucket_invariants(rep_ok)

    # Exceeding invalid_ratio_threshold (0.5 > 0.1) must fail and preserve store byte-identically
    updated_prior = store_file.read_bytes()
    strict_manifest = {**tolerant_manifest, "invalid_ratio_threshold": 0.1}
    strict_path = write_manifest_yaml(tmp_path, strict_manifest, filename="sp_strict.yaml")
    exit_err, rep_err = core.run_ingest(manifest_path=strict_path, store_dir=isolated_store_dir)
    assert exit_err == 1
    assert rep_err["status"] == "error"
    assert store_file.read_bytes() == updated_prior


def test_t2_f4_vacatio_off_by_one_boundaries_and_invalid_as_of(repo_root: Path) -> None:
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    resolve_fn = getattr(sp_estadual, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("sp_estadual must export resolve_article_at")

    manifest = _load_sp_estadual_manifest(repo_root)
    dl3 = _dated_lookup("DL-3")
    dl4 = _dated_lookup("DL-4")

    doc = list(sp_estadual.parse(repo_root / dl4["capture_file"], manifest))[0]

    # Signature date (2003-06-26), DOE date (2003-06-27), and day 30 (2003-07-26) all precede 2003-07-27
    for pre_date in ("2003-06-26", "2003-06-27", "2003-07-26"):
        res = resolve_fn(doc, "6", pre_date)
        assert res["status"] == "superseded", f"Boundary shifted at {pre_date}: {res}"
        assert dl3["expected_text_contains"] in res["text"]
        assert "Parágrafo único" not in res["text"]

    # Exact vacatio boundary 2003-07-27
    res_eff = resolve_fn(doc, "6", "2003-07-27")
    assert res_eff["status"] == "in_force"
    assert "Parágrafo único" in res_eff["text"]

    # Invalid calendar/format as_of dates must raise ValueError
    for bad_date in ("2003-02-29", "2003/07/27", "not-a-date", ""):
        with pytest.raises(ValueError):
            resolve_fn(doc, "6", bad_date)


def test_t2_f4_corrupt_and_empty_xml_rejected_without_partial_commit(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    for fname, payload in (
        ("empty.xml", ""),
        ("corrupt.xml", "<<<not-valid-xml>>>"),
        ("empty_root.xml", "<?xml version='1.0'?><normas></normas>"),
    ):
        bad_file = tmp_path / fname
        bad_file.write_text(payload, encoding="utf-8")
        bad_manifest = {
            **manifest,
            "url": f"file://{bad_file}",
            "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
        }
        bad_mpath = write_manifest_yaml(tmp_path, bad_manifest, filename=f"{fname}.yaml")
        exit_code, report = core.run_ingest(manifest_path=bad_mpath, store_dir=isolated_store_dir)
        assert exit_code != 0
        assert report["status"] == "error"
        assert not (isolated_store_dir / "sp_estadual.jsonl").exists()

    with pytest.raises((core.IncompleteInventoryError, ValueError)):
        list(sp_estadual.parse(tmp_path / "corrupt.xml", manifest))


def test_t2_f4_lexml_metadata_only_never_promoted_to_full_text(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    lexml_only_xml = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<crossQueryResult totalDocs="1" startDoc="1" endDoc="1">\n'
        '  <docHit rank="1">\n'
        "    <meta>\n"
        "      <urn>urn:lex:br;sao.paulo:estadual:decreto:1989-03-06;29722</urn>\n"
        "      <date>1989-03-06</date>\n"
        "      <title>Decreto nº 29.722, de 06/03/1989</title>\n"
        "      <description>Dispõe sobre a constituição de Comissões.</description>\n"
        "    </meta>\n"
        "  </docHit>\n"
        "</crossQueryResult>\n"
    )
    lexml_path = tmp_path / "lexml_only.xml"
    lexml_path.write_text(lexml_only_xml, encoding="utf-8")

    docs = list(sp_estadual.parse(lexml_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)
    assert doc.get("availability") == "metadata_only"
    assert doc["consolidated"] is False

    lexml_manifest = {
        **manifest,
        "url": f"file://{lexml_path}",
        "core_set": ["urn:lex:br;sao.paulo:estadual:decreto:1989-03-06;29722"],
    }
    mpath = write_manifest_yaml(tmp_path, lexml_manifest, filename="lexml_only.yaml")
    exit_code, rep = core.run_ingest(manifest_path=mpath, store_dir=isolated_store_dir)
    assert exit_code == 0
    assert rep["full_text"] == 0
    assert rep["metadata_only"] == 1
    assert_three_bucket_invariants(rep)
    stored = read_jsonl_store(isolated_store_dir, "sp_estadual")
    assert stored[0]["availability"] == "metadata_only"
