import pytest

from overlay.ingest.parsers.federal import official_sources as sources


def test_original_act_precedes_partial_republication():
    data = b"""<root><documento id="8">
    <publicacao><tipo>REP</tipo><idBinario>99</idBinario></publicacao>
    <publicacao><tipo>PUB</tipo><idBinario>10</idBinario></publicacao>
    </documento></root>"""
    assert sources.select_senado_publication(data) == ("8", "10", False)


def test_senado_document_retains_preamble_and_annex_but_excludes_outer_portal():
    html = """<html><body><p>Portal de navegação</p>
    <html><head><title>Arquivo</title></head><body>
    <p>O Presidente da República decreta:</p><p>Artigo 1° Texto da disposição.</p>
    <p>Artigo. 2° Vigência.</p><p>ANEXO — Lista de equipamentos</p>
    <p>Equipamento A</p></body></html><div>Menu do Senado</div></body></html>"""
    text, articles = sources.extract_articles_from_html(html)
    assert [a["number"] for a in articles] == ["1", "2"]
    assert "O Presidente da República" in text and "Equipamento A" in text
    assert "Menu do Senado" not in text and "Portal de navegação" not in text
    assert "Menu do Senado" not in articles[-1]["text"]


def test_senado_rejects_publication_of_a_different_norm(monkeypatch, tmp_path):
    urn = "urn:lex:br:federal:decreto:1988-03-09;95803"
    other = "urn:lex:br:federal:decreto:1988-03-10;95804"
    xml = f"<root><documento id='123'><identificacao><urlDocumento>https://normas.leg.br/?urn={other}</urlDocumento></identificacao></documento></root>"
    monkeypatch.setattr(sources, "fetch_senado_urn_xml", lambda *a, **kw: xml.encode())
    with pytest.raises(ValueError, match="identity"):
        sources.fetch_and_parse_urn(urn, {}, tmp_path)


def test_original_publication_bytes_preserved_when_decoding_legacy_accents(monkeypatch, tmp_path):
    raw = "<html><p>Art. 1º Educação.</p></html>".encode("cp1252")
    monkeypatch.setattr(sources, "_fetch_bytes_with_retry", lambda url: raw)
    assert sources.fetch_senado_publication_html("123", "456", tmp_path) == raw.decode("cp1252")
    assert (tmp_path / "senado_pub_123_456.html").read_bytes() == raw
