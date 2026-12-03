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
