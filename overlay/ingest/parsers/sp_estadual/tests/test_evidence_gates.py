import hashlib

import pytest

from overlay.ingest.parsers.sp_estadual.assets import asset_urls
from overlay.ingest.parsers.sp_estadual.normalize import normalize, title_match

BASE = {"id": "urn:jl:sp_estadual:lei:2026-02-01;21", "id_norma": "12", "number": "21",
        "doc_type": "lei", "date": "2026-02-01", "status": "unknown", "text": "Sumário", "title": "Lei"}
SOURCE = "https://www.al.sp.gov.br/repositorio/legislacao/test.html"


def run(html):
    raw = html.encode()
    return normalize(BASE, raw, SOURCE, hashlib.sha256(raw).hexdigest(), "2026-12-03")


@pytest.mark.parametrize("link", ["Referência", "Ficha informativa"])
def test_an_unrelated_statute_heading_cannot_identify_the_requested_law(link):
    with pytest.raises(ValueError):
        run(f'<html><body><a href="/norma/12">{link}</a><h1>Lei 99 de 2026</h1>'
            '<p>O Governador institui o seguinte regime de proteção da fauna estadual.</p></body></html>')


def test_pdf_citation_inside_another_statute_never_establishes_its_identity():
    text = "Lei 99 de 2 de fevereiro de 2026\nAltera a Lei 21 de 1 de fevereiro de 2026."
    assert not title_match(text, "lei", "21", "2026-02-01")
    assert title_match(text, "lei", "99", "2026-02-02")


def test_office_annex_must_be_archived_and_extracted_before_full_text():
    page = ('<html><body><a href="/norma/12">Ficha informativa</a><h1>Lei 21 de 2026</h1>'
            '<p>O Governador institui o seguinte regime de proteção da fauna estadual.</p>'
            '<a href="anexo.xlsx">Anexo único</a></body></html>')
    assert asset_urls(page.encode(), SOURCE) == [SOURCE.replace("test.html", "anexo.xlsx")]
    with pytest.raises(ValueError, match="linked_content"):
        run(page)
