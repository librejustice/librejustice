from pathlib import Path
from xml.etree import ElementTree

import pytest
import yaml

from overlay.ingest.parsers.sp_estadual.alesp import parse_act_html, resolve_article_at


OVERLAY = Path(__file__).resolve().parents[4]
RAW = OVERLAY / "fixtures/raw/sp_estadual"
MANIFEST = yaml.safe_load((OVERLAY / "manifests/sp_estadual.yaml").read_text())


@pytest.mark.parametrize("use_inventory", [False, True])
def test_lc863_original_commencement(use_inventory):
    path = RAW / "lc863_1999_versioned.html"
    inventory = ElementTree.parse(RAW / "alesp_normas_excerpt.xml")
    publication = inventory.findtext("./norma[numero='863']/dataDO")
    assert publication == "1999-12-30"
    doc = parse_act_html(path.read_bytes(), MANIFEST, source_path=path,
                         publication_date_override=publication if use_inventory else None)
    before = resolve_article_at(doc, "6", "2000-03-28")
    assert before["status"] == "not_yet_in_force"
    original = resolve_article_at(doc, "6", "2000-03-29")
    assert original["effective_from"] == "2000-03-29"
    assert original["effective_to"] == "2003-07-26"
    assert "quando necessária" in original["text"]


def test_missing_publication_does_not_verify_original_start(tmp_path):
    for name in ("lc863_1999_versioned.html", "lc944_2003.html"):
        (tmp_path / name).write_bytes((RAW / name).read_bytes())
    path = tmp_path / "lc863_1999_versioned.html"
    doc = parse_act_html(path.read_bytes(), MANIFEST, source_path=path)
    assert resolve_article_at(doc, "6", "2000-01-01")["history"] == "unavailable"
    assert resolve_article_at(doc, "6", "2003-07-27")["effective_from"] == "2003-07-27"


def test_lei_11030_inline_articles():
    # Verbatim official paragraph, including the CR before each strong tag.
    paragraph = b"<html><body>" + LEI_11030_PARAGRAPH + b"</body></html>"
    doc = parse_act_html(paragraph, MANIFEST, number_override="11030")
    assert doc["availability"] == "full_text"
    first, second = doc["articles"]
    assert (first["number"], second["number"]) == ("1", "2")
    assert "Joaquim Quintino" in first["text"]
    assert second["text"].endswith("na data de sua publicação.")
    assert "Palácio dos Bandeirantes" not in doc["text"]


LEI_11030_PARAGRAPH = (
    b'<p>\r\n'
    b'O GOVERNADOR DO ESTADO DE S&Atilde;O PAULO:<br />\r\n'
    b'Fa&ccedil;o saber que a Assembl&eacute;ia Legislativa decreta e eu promulgo a seguinte lei:<br />\r'
    b'<strong>\n'
    b'Artigo 1.&ordm; - </strong>Passa a denominar-se &ldquo;Joaquim Quintino&rdquo; a ponte sobre o Rio Taquari, localizada no km 309 da SP-255, que divide os Munic&iacute;pios de Taquarituba e Ita&iacute;.<br />\r'
    b'<strong>\n'
    b'Artigo 2.&ordm; - </strong>Esta lei entra em vigor na data de sua publica&ccedil;&atilde;o.<br />\r\n'
    b'Pal&aacute;cio dos Bandeirantes, 4 de janeiro de 2002.<br />\r\n'
    b'GERALDO ALCKMIN<br />\r\n'
    b'Michael Paul Zeitlin<br />\r\n'
    b'Secret&aacute;rio dos Transportes<br />\r\n'
    b'Jo&atilde;o Caramez<br />\r\n'
    b'Secret&aacute;rio-Chefe da Casa Civil<br />\r\n'
    b'Antonio Angarita<br />\r\n'
    b'Secret&aacute;rio do Governo e Gest&atilde;o Estrat&eacute;gica<br />\r\n'
    b'Publicada na Assessoria T&eacute;cnico-Legislativa, aos 4 de janeiro de 2002.</p>'
)
