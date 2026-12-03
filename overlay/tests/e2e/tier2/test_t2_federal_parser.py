"""Tier 2 (boundary & invalid-input) E2E tests for F3: Federal Parser (br.federal + S3-Am1 1.1.0)."""

from __future__ import annotations

import http.client
import io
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
    make_tar_gz,
    raw_fixture_path,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_federal_manifest(repo_root: Path) -> dict[str, Any]:
    return yaml.safe_load(
        (repo_root / "overlay" / "manifests" / "federal.yaml").read_text(encoding="utf-8")
    )


def _capture_sha(rel_path: str) -> str:
    for entry in load_captures()["captures"]:
        if entry["path"] == rel_path:
            return entry["sha256"]
    raise KeyError(rel_path)


def _dated_lookup(case_id: str) -> dict[str, Any]:
    for case in load_dated_lookups()["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(case_id)


def _minimal_senado_xml(urn: str, doc_id: str = "500001") -> str:
    return (
        "<?xml version='1.0' encoding='UTF-8'?>"
        "<DetalheDocumento><documentos>"
        f'<documento id="{doc_id}">'
        "<identificacao>"
        "<tipo>LEI-n</tipo><numero>1</numero><normaNome>Norma Teste</normaNome>"
        "<dataassinatura>01/01/2020</dataassinatura>"
        f"<urlDocumento>https://normas.leg.br/?urn={urn}</urlDocumento>"
        "</identificacao>"
        "<publicacoes><publicacao><tipo>ATMVACD</tipo><idBinario>10</idBinario></publicacao></publicacoes>"
        "<ementa>Ementa teste.</ementa>"
        "</documento></documentos></DetalheDocumento>"
    )


def test_t2_f3_bill_filtering_and_yaml_quoting_hardening(
    repo_root: Path, tmp_path: Path
) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    manifest = _load_federal_manifest(repo_root)
    manifest["index_count_query"] = {**manifest["index_count_query"], "official_gap_fill": False}

    # Direct PL fixture must emit zero enacted documents
    assert list(federal.parse(raw_fixture_path("federal/pl_bill_sample.md"), manifest)) == []

    pl_base = raw_fixture_path("federal/pl_bill_sample.md").read_text(encoding="utf-8")
    quoted_federal = (
        "---\n"
        'url: "https://raw.githubusercontent.com/danalec/legalize-br/main/br/000888.md"\n'
        'fetched_at: "2026-12-02T23:13:26Z"\n'
        "titulo: Lei nº 8.888, de 10 de maio de 1994\n"
        "identificador: 000888\n"
        "pais: br\n"
        "rango: Lei\n"
        "fecha_publicacion: 1994-05-10\n"
        "estado: vigente\n"
        "extra:\n"
        "  ementa: Norma com autoridade entre aspas.\n"
        "  lexml_urn: urn:lex:br:federal:lei:1994-05-10;8888\n"
        '  autoridade: "Federal"\n'
        "---\n"
    )
    camara_disguised = quoted_federal.replace("000888", "CAMARA-999").replace(
        "urn:lex:br:federal:lei:1994-05-10;8888", "urn:lex:br:federal:lei:2024-01-01;999"
    )
    municipal = quoted_federal.replace('autoridade: "Federal"', "autoridade: Municipal")
    estadual = quoted_federal.replace('autoridade: "Federal"', "autoridade: Estadual")

    tarball = make_tar_gz(
        tmp_path,
        {
            "legalize-br-main/br/pl_1.md": pl_base,
            "legalize-br-main/br/pl_hyphen.md": pl_base.replace("rango: PL", "rango: PL-1234").replace("CAMARA-2616963", "1001"),
            "legalize-br-main/br/projeto.md": pl_base.replace("rango: PL", "rango: Projeto de Lei").replace("CAMARA-2616963", "1002"),
            "legalize-br-main/br/pec.md": pl_base.replace("rango: PL", "rango: Proposta de Emenda à Constituição").replace("CAMARA-2616963", "1003"),
            "legalize-br-main/br/plv.md": pl_base.replace("rango: PL", "rango: PLV").replace("CAMARA-2616963", "1004"),
            "legalize-br-main/br/camara_lei.md": camara_disguised,
            "legalize-br-main/br/mun.md": municipal,
            "legalize-br-main/br/est.md": estadual,
            "legalize-br-main/br/000888.md": quoted_federal,
        },
    )

    docs = list(federal.parse(tarball, manifest))
    assert [d["id"] for d in docs] == ["urn:lex:br:federal:lei:1994-05-10;8888"]


def test_t2_f3_dl7_missing_commencement_evidence_returns_unknown(
    repo_root: Path, tmp_path: Path
) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    resolve_fn = getattr(federal.official_sources, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("S3-Am1 official_sources.resolve_article_at not yet implemented")

    manifest = _load_federal_manifest(repo_root)
    dl7 = _dated_lookup("DL-7")
    rep_path = repo_root / dl7["capture_file"]

    rep_docs = list(federal.parse(rep_path, manifest))
    assert len(rep_docs) == 1
    rep_doc = rep_docs[0]
    validate_normalized_doc(rep_doc)
    assert rep_doc["id"] == dl7["doc_id"]
    assert rep_doc.get("publication_date") == "2018-08-15"
    assert rep_doc["capture"]["sha256"] == _capture_sha(dl7["capture_file"])

    resolved = resolve_fn(rep_doc, dl7["article"], dl7["as_of"])
    assert resolved["status"] == dl7["expected_status"] == "unknown"
    assert resolved["status"] != "not_yet_in_force"
    assert resolved["history"] == dl7["expected_history"] == "unavailable"
    assert dl7["expected_text_contains"] in resolved["text"]

    # Also verify full HTML with Art. 65 stripped yields status="unknown" & history="unavailable"
    updated_html = raw_fixture_path("federal/lgpd_camara_updated.html").read_text(encoding="utf-8")
    idx_65 = updated_html.find("65. Esta Lei entra em vigor")
    assert idx_65 != -1
    p_start = updated_html.rfind("<p", 0, idx_65)
    stripped_path = tmp_path / "lgpd_no_art65.html"
    stripped_path.write_text(updated_html[:p_start] + "</body></html>", encoding="utf-8")

    stripped_docs = list(federal.parse(stripped_path, manifest))
    assert len(stripped_docs) == 1
    validate_normalized_doc(stripped_docs[0])
    stripped_res = resolve_fn(stripped_docs[0], dl7["article"], dl7["as_of"])
    assert stripped_res["status"] == "unknown"
    assert stripped_res["history"] == "unavailable"


def test_t2_f3_truncated_tarball_raises_incomplete_inventory_and_preserves_store(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    core = import_target("overlay.ingest.core")
    federal = import_target("overlay.ingest.parsers.federal")

    enacted = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")
    tarball = make_tar_gz(tmp_path, {"legalize-br-main/br/000787952.md": enacted})

    manifest = _load_federal_manifest(repo_root)
    manifest["url"] = f"file://{tarball}"
    manifest["core_set"] = ["urn:lex:br:federal:decreto:1988-04-28;95985"]
    manifest["index_count_query"] = {**manifest["index_count_query"], "official_gap_fill": False}
    manifest_path = write_manifest_yaml(tmp_path, manifest, filename="federal_trunc.yaml")

    exit_ok, _ = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit_ok == 0
    store_file = isolated_store_dir / "federal.jsonl"
    prior_bytes = store_file.read_bytes()

    raw_bytes = tarball.read_bytes()
    tarball.write_bytes(raw_bytes[: max(10, len(raw_bytes) // 2)])

    exit_err, rep_err = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit_err != 0
    assert rep_err["status"] == "error"
    assert store_file.read_bytes() == prior_bytes

    with pytest.raises(core.IncompleteInventoryError):
        list(federal.parse(tarball, manifest))
    with pytest.raises(core.IncompleteInventoryError):
        federal.parse_inventory(tarball, manifest)
    with pytest.raises(core.IncompleteInventoryError):
        federal.count_inventory(tarball, manifest)


def test_t2_f3_failed_core_set_recorded_in_failed_bucket(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    core = import_target("overlay.ingest.core")
    federal = import_target("overlay.ingest.parsers.federal")

    parse_inventory = getattr(federal, "parse_inventory", None)
    if not callable(parse_inventory):
        pytest.fail("S3-Am1 federal.parse_inventory not yet implemented")
    fetch_camara = getattr(federal.official_sources, "fetch_camara_html", None)
    if not callable(fetch_camara):
        pytest.fail("S3-Am1 official_sources.fetch_camara_html not yet implemented")

    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    fail_urn = "urn:lex:br:federal:lei:1990-09-11;8078"
    lgpd_xml = _minimal_senado_xml(lgpd_urn, doc_id="27457334")
    lgpd_html = raw_fixture_path("federal/lgpd_camara_updated.html").read_text(encoding="utf-8")

    def _xml_or_fail(urn: str, cache_dir: Path | None = None) -> bytes:
        if urn == lgpd_urn:
            return lgpd_xml.encode("utf-8")
        raise OSError("offline core_set failure")

    monkeypatch.setattr(federal.official_sources, "fetch_senado_urn_xml", _xml_or_fail)
    monkeypatch.setattr(
        federal.official_sources,
        "fetch_senado_publication_bytes",
        lambda _doc_id, _id_bin, cache_dir=None: lgpd_html.encode(),
    )
    monkeypatch.setattr(
        federal.official_sources,
        "fetch_camara_html",
        lambda _url, cache_dir=None: (lgpd_html, lgpd_html.encode("utf-8")),
    )

    enacted = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")
    tarball = make_tar_gz(tmp_path, {"legalize-br-main/br/000787952.md": enacted})

    manifest = _load_federal_manifest(repo_root)
    manifest["url"] = f"file://{tarball}"
    manifest["core_set"] = [lgpd_urn, fail_urn]
    manifest["invalid_ratio_threshold"] = 0.5
    manifest_path = write_manifest_yaml(tmp_path, manifest, filename="federal_fail_bucket.yaml")

    inv = parse_inventory(tarball, manifest)
    assert isinstance(inv, core.InventoryResult)
    assert len(list(inv.failures)) == 1

    exit_code, report = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit_code == 0
    assert report["inventory_count"] == 3
    assert report["full_text"] == 1
    assert report["metadata_only"] == 1
    assert report["failed"] == 1
    assert len(report["failed_records"]) == 1
    assert_three_bucket_invariants(report)


def test_t2_f3_article_numbering_edge_cases_and_quoted_amendments(
    repo_root: Path,
) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    manifest = _load_federal_manifest(repo_root)

    urn = "urn:lex:br:federal:lei:2020-01-01;1"
    html_body = (
        "<html><body>"
        "<p>Art. 1º Primeiro artigo.</p>"
        "<p>Art. 3º-A. Estrutura acusatória.</p>"
        "<p>Art. l97. OCR com letra l no lugar de 1.</p>"
        "<p>Art. 227 É dever da família assegurar à criança.</p>"
        "<p>Art. 227 da Constituição Federal e Art. 5º da Lei nº 1.000 não quebram.</p>"
        "<p>Art. 359-M-A. Delito composto.</p>"
        "<p>Art. 1.000. Milésimo artigo.</p>"
        "<p>Art 1.636. Sem ponto após Art.</p>"
        '<p>"Art. 15. Decorridos sessenta dias" (citação entre aspas).</p>'
        "</body></html>"
    )
    payload = {
        "urn": urn,
        "url": "https://example.org/test.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "senado_xml": _minimal_senado_xml(urn),
        "camara_consolidated_html": html_body,
    }
    docs = list(federal.parse(payload, manifest))
    assert len(docs) == 1
    numbers = [a["number"] for a in docs[0]["articles"]]
    assert numbers == ["1", "3-A", "197", "227", "359-M-A", "1000", "1636"]
    by_num = {a["number"]: a["text"] for a in docs[0]["articles"]}
    assert "Art. 227 da Constituição Federal" in by_num["227"]
    assert '"Art. 15. Decorridos sessenta dias"' in by_num["1636"]


def test_t2_f3_tarball_cache_key_and_corrupt_xml_html_cache_invalidation(
    repo_root: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    enacted = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")
    valid_tar = make_tar_gz(tmp_path, {"legalize-br-main/br/000787952.md": enacted}, name="src.tar.gz")
    valid_tar_bytes = valid_tar.read_bytes()

    class _StreamResp:
        def __init__(self, payload: bytes) -> None:
            self._bio = io.BytesIO(payload)

        def __enter__(self) -> Self:
            return self

        def __exit__(self, *_args: object) -> None:
            return None

        def read(self, n: int = -1) -> bytes:
            return self._bio.read(n)

    monkeypatch.setattr(
        urllib.request,
        "urlopen",
        lambda _req, timeout=120: _StreamResp(valid_tar_bytes),
    )

    tar_cache = tmp_path / "tar_cache"
    p1 = federal.legalize_br.ensure_tarball("https://example.org/a.tar.gz", cache_dir=tar_cache)
    p2 = federal.legalize_br.ensure_tarball("https://example.org/b.tar.gz", cache_dir=tar_cache)
    assert p1 != p2
    assert p1.name != "legalize-br-main.tar.gz"
    assert p1.exists() and p2.exists()

    # Test IncompleteRead retry (>200 partial bytes) + corrupt cached XML invalidation via public fetch_senado_urn_xml
    monkeypatch.setattr(federal.official_sources.time, "sleep", lambda _s: None)
    full_xml = b"<?xml version='1.0'?><DetalheDocumento><documentos/></DetalheDocumento>"
    partial_bytes = b"<html><body>" + b"x" * 250
    attempts = {"n": 0}

    class _XmlResp:
        def __init__(self, fail_incomplete: bool) -> None:
            self._fail = fail_incomplete

        def __enter__(self) -> Self:
            return self

        def __exit__(self, *_args: object) -> None:
            return None

        def read(self) -> bytes:
            if self._fail:
                raise http.client.IncompleteRead(partial_bytes, expected=1000)
            return full_xml

    def _fake_xml_urlopen(_req: Any, timeout: int = 25) -> _XmlResp:
        attempts["n"] += 1
        return _XmlResp(fail_incomplete=(attempts["n"] == 1))

    monkeypatch.setattr(urllib.request, "urlopen", _fake_xml_urlopen)
    xml_cache = tmp_path / "xml_cache"
    urn = "urn:lex:br:federal:lei:2002-01-10;10406"
    fetched_xml = federal.official_sources.fetch_senado_urn_xml(urn, cache_dir=xml_cache)
    assert attempts["n"] == 2
    assert fetched_xml == full_xml

    # Corrupt the cached XML file on disk and ensure fetch_senado_urn_xml invalidates & re-fetches it
    cached_files = list(xml_cache.iterdir())
    assert len(cached_files) == 1
    cached_files[0].write_bytes(b"<DetalheDocumento><truncated")
    attempts["n"] = 0

    def _refetch_xml_urlopen(_req: Any, timeout: int = 25) -> _XmlResp:
        attempts["n"] += 1
        return _XmlResp(fail_incomplete=False)

    monkeypatch.setattr(urllib.request, "urlopen", _refetch_xml_urlopen)
    refetched_xml = federal.official_sources.fetch_senado_urn_xml(urn, cache_dir=xml_cache)
    assert attempts["n"] == 1
    assert refetched_xml == full_xml
    assert cached_files[0].read_bytes() == full_xml

    # Truncated publication HTML must raise ValueError("Incomplete HTML...")
    class _TruncHtmlResp:
        def __enter__(self) -> Self:
            return self

        def __exit__(self, *_args: object) -> None:
            return None

        def read(self) -> bytes:
            return b"<html><body><p>Truncated"

    monkeypatch.setattr(urllib.request, "urlopen", lambda _req, timeout=25: _TruncHtmlResp())
    with pytest.raises(ValueError, match="Incomplete HTML"):
        federal.official_sources.fetch_senado_publication_html("123", "456", cache_dir=tmp_path)
