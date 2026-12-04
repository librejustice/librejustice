from urllib.parse import parse_qs, urlsplit

import pytest
import yaml

from overlay.ingest.core.runner import IncompleteInventoryError
from overlay.ingest.parsers.sp_municipal import parser


def page(count, links, next_link=""):
    rows = "".join(f'<div class="bx-resultado"><a href="{link}">Lei</a></div>' for link in links)
    return (f'<html><body><strong id="number-results">{count}</strong>'
            f'<div id="resultados">{rows}</div><ul class="pagination">'
            f'<li class="pag-prox"><a href="{next_link}"> &gt; </a></li></ul></body></html>').encode()


def test_paginated_catalogue_and_consolidated_text(monkeypatch):
    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    urls = ["/leis/lei-13392-de-17-de-julho-de-2002", "/leis/lei-16050-de-31-de-julho-de-2014"]
    article = (parser.REPO_ROOT / "overlay/fixtures/raw/sp_municipal/lei13392_2002_consolidated.html").read_bytes()
    calls = []

    def fetch(url):
        calls.append(url)
        query = parse_qs(urlsplit(url).query)
        path = urlsplit(url).path
        if path == "/busca":
            assert "LEI" in query["tipo[]"]
            return page("1 - 1 de 2", urls[:1], "/busca/pg/2")
        if path == "/busca/pg/2":
            return page("2 - 2 de 2", urls[1:])
        if path == urls[0]:
            return b'<html><a href="/lei-13392-de-17-de-julho-de-2002/consolidado">Texto Consolidado</a></html>'
        return article

    monkeypatch.setattr(parser, "_fetch_bytes", fetch)
    result = parser.parse_inventory(manifest["url"], manifest)
    assert result.inventory_count == 2
    assert not list(result.failures)
    assert any(url.endswith("/consolidado") for url in calls)


def test_catalogue_fails_when_a_reported_page_disappears(monkeypatch):
    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    monkeypatch.setattr(parser, "_fetch_bytes", lambda url: page("1 - 1 de 2", ["/leis/lei-1"]))
    with pytest.raises(IncompleteInventoryError, match="reports 2"):
        parser.parse_inventory(manifest["url"], manifest)


def test_capped_result_set_is_partitioned_by_publication_date(monkeypatch):
    from datetime import date
    from overlay.ingest.parsers.sp_municipal import catalogue

    monkeypatch.setattr(catalogue, "SEARCH_LIMIT", 2)

    def fetch(url):
        query = parse_qs(urlsplit(url).query)
        start, end = query["ano-inicial"][0], query["ano-final"][0]
        if start != end:
            return page("1 - 1 de 2", ["/leis/lei-truncated"])
        return page("1", [f"/leis/lei-{start[:2]}"])

    rows = catalogue.entries("https://example.org/busca", date(2020, 1, 1), date(2020, 1, 2), fetch)
    assert [row.url for row in rows] == ["https://example.org/leis/lei-01", "https://example.org/leis/lei-02"]


def test_spelled_out_artigo_in_budget_decree():
    html = b'<html><body><div class="col s12 customStyle"><p>Artigo 1o - Fica aberto o credito.</p></div></body></html>'
    doc = parser._parse_html_document(html, {}, source_url="https://legislacao.prefeitura.sp.gov.br/decreto-65762-de-30-de-novembro-de-2026/consolidado")
    assert doc["articles"][0]["number"] == "1"


def test_custom_catalogue_fails_on_empty_continuation(monkeypatch):
    first = b'<html><div class="search-results"><a href="/leis/lei-1">Act</a></div><a rel="next" href="/page2">Next</a></html>'
    def fetch(url):
        if url.endswith("page1"):
            return first
        return b'<html><body><div class="search-results"></div></body></html>'

    monkeypatch.setattr(parser, "_fetch_bytes", fetch)
    with pytest.raises(IncompleteInventoryError, match="without result rows"):
        parser.parse_inventory("https://example.org/page1", {})


def test_catalogue_metadata_records_are_grounded_in_index_page(monkeypatch):
    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    html = page("1", ["/leis/decreto-65762-de-30-de-novembro-de-2026"])
    calls = []
    def fetch(url):
        calls.append(url)
        return html
    monkeypatch.setattr(parser, "_fetch_bytes", fetch)
    result = parser.parse_inventory(manifest["url"], manifest)
    assert len(calls) == 1
    row, = result.documents
    assert row["availability"] == "metadata_only"
    assert row["articles"] == []
    assert row["capture"]["role"] == "inventory"
    assert row["capture"]["sha256"] == __import__("hashlib").sha256(html).hexdigest()


def test_two_identical_published_rows_count_as_two_inventory_records(monkeypatch):
    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    href = "/leis/decreto-64991-de-3-de-marco-de-2026"
    monkeypatch.setattr(parser, "_fetch_bytes", lambda _: page("1 - 2 de 2", [href, href]))
    result = parser.parse_inventory(manifest["url"], manifest)
    assert result.inventory_count == 2
    rows = list(result.documents)
    assert rows[0] == rows[1]
    assert rows[0]["id"] == "urn:jl:sp_municipal:decreto:2026-03-03;64991"


def test_inventory_denominator_survives_unemitted_act(monkeypatch):
    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    href = "/leis/lei-13392-de-17-de-julho-de-2002"
    monkeypatch.setattr(parser, "_fetch_bytes", lambda _: page("1", [href]))
    monkeypatch.setattr(parser, "_parse_html_document", lambda *args, **kwargs: None)
    result = parser.parse_inventory(manifest["url"], manifest)
    assert result.inventory_count == 1
    assert list(result.documents) == []


def test_publisher_heading_precedes_stale_permalink_date(monkeypatch):
    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    href = "/leis/decreto-58835-de-3-de-junho-de-2019"
    title = "DECRETO Nº 58.835 de 3 de Julho de 2019"
    search = page("1", [href]).replace(b">Lei</a>", f"><h4>{title}</h4></a>".encode())
    monkeypatch.setattr(parser, "_fetch_bytes", lambda _: search)
    row, = parser.parse_inventory(manifest["url"], manifest).documents
    expected = "urn:jl:sp_municipal:decreto:2019-07-03;58835"
    assert row["id"] == expected

    html = f'<html><head><title>{title}</title></head><body><div class="col s12 customStyle"><p>Artigo 1º - Fica aberto o crédito.</p></div></body></html>'.encode()
    full = parser._parse_html_document(html, manifest, source_url=manifest["text_source"] + href)
    assert full["id"] == expected


def test_default_ingest_reports_coverage_against_published_rows(monkeypatch, tmp_path):
    from overlay.ingest.core.runner import run_ingest

    manifest = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
    manifest["core_set"] = ["urn:jl:sp_municipal:lei:2002-07-17;13392"]
    manifest_path = tmp_path / "source.yaml"
    manifest_path.write_text(yaml.safe_dump(manifest))
    href = "/leis/lei-13392-de-17-de-julho-de-2002"
    html = (parser.REPO_ROOT / "overlay/fixtures/raw/sp_municipal/lei13392_2002_consolidated.html").read_bytes()
    monkeypatch.setattr(parser, "_fetch_bytes", lambda url: page("1 - 2 de 2", [href, href]) if "/busca?" in url else html)
    code, report = run_ingest(manifest_path=manifest_path, store_dir=tmp_path)
    assert report["core_set_coverage"] == 1.0
    assert code == 0
    assert report["index_count"] == 2
    assert report["coverage_ratio"] == 0.5
