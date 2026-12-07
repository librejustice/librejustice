import hashlib

from overlay.ingest.parsers.federal.annexes import inspect


def audit(tmp_path, body, text):
    raw = ("<html><img src='outer-logo'><html>" + body + "</html></html>").encode()
    (tmp_path / "senado_pub_1_2.html").write_bytes(raw)
    doc = {"source_url": "https://legis.senado.leg.br/norma/1/publicacao/2", "id": "test",
           "capture": {"sha256": hashlib.sha256(raw).hexdigest()}, "text": text}
    return inspect(doc, tmp_path, tmp_path, lambda url: (b"not an actual PDF", "application/pdf"))


def test_detects_mid_document_placeholder_and_empty_trailing_heading(tmp_path):
    result = audit(tmp_path, "<p>Lei</p>", "Texto.\n<<Anexo I>>\nArt. 2. Fim.\nTABELA.")
    assert result["status"] == "unresolved"
    assert [g["reason"] for g in result["gaps"]] == ["publisher_placeholder", "heading_without_content"]
    assert not result["assets"]


def test_real_inline_table_and_external_article_cross_reference(tmp_path):
    result = audit(tmp_path, '<table><tr><td>Item</td></tr></table><a href="other.doc">Constituição</a>',
                   "QUADRO\nItem 1: 10.000")
    assert result["status"] == "complete"
    assert not result["assets"]


def test_preserves_unreadable_attachment_in_archive(tmp_path):
    result = audit(tmp_path, '<a href="https://www2.camara.leg.br/mapa.pdf">Mapa</a>', "Art. 1.")
    assert result["status"] == "unresolved"
    assert (tmp_path / result["assets"][0]["capture_path"]).read_bytes() == b"not an actual PDF"


def test_omission_pins_original_gazette_page_to_catalogue(tmp_path):
    key = hashlib.sha256(b"test").hexdigest()[:16]
    raw = b"<doc><publicacoes><publicacao><tipo>PUB</tipo><pagina>12409</pagina></publicacao></publicacoes></doc>"
    (tmp_path / f"senado_urn_{key}.xml").write_bytes(raw)
    result = audit(tmp_path, "", "Art. 1\n<<Anexo I>>")
    catalogue = result["gazette_catalogue"]
    assert catalogue["publications"][0]["pagina"] == "12409"
    assert (tmp_path / catalogue["capture_path"]).read_bytes() == raw
    assert result["status"] == "unresolved"


def test_detects_annex_referred_to_before_signature(tmp_path):
    text = "Art. 1º O Anexo II a este Decreto.\nBrasília, 21 de julho de 2011; 190º da Independência e 123º da República.\nPresidente\nMinistro"
    receipt = audit(tmp_path, "", text)
    assert receipt["status"] == "unresolved"
    assert receipt["gaps"][0]["reason"] == "referenced_annex_absent_after_signature"


def test_remote_material_is_pinned_for_offline_replay(tmp_path):
    html = '<a href="https://www2.camara.leg.br/mapa.pdf">Mapa</a>'
    first = audit(tmp_path, html, "Art. 1.")
    ref, = (tmp_path / "references").glob("*.json")
    assert ref.exists()
    again = audit(tmp_path, html, "Art. 1.")
    assert first == again
