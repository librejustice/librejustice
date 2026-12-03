import hashlib

from overlay.ingest.parsers.cvm import cvm_sources as cvm


ACT = "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol160.html"
PDF = ACT.rsplit("/", 1)[0] + "/consolidado.pdf"
QUOTE = "<p>Dispositivo citado:</p><p>“Art. 9º Texto de outra norma.”</p>"
LINK = '<a href="consolidado.pdf">Texto integral</a>'


def act_page(body):
    return (
        "<html><body><h2>Resolução CVM nº 160, de 13 de julho de 2022</h2>"
        + body + "</body></html>"
    ).encode()


def test_wrapper_follows_attachment(monkeypatch):
    pdf = b"%PDF-1.4\nstream\nBT (Art. 1. Texto integral da norma.) Tj ET\nendstream\n%%EOF"
    monkeypatch.setattr(cvm, "fetch_bytes_with_retry", {ACT: act_page(QUOTE + LINK)}.__getitem__)
    monkeypatch.setattr(cvm, "fetch_binary_cached", {PDF: pdf}.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "full_text"
    assert doc["text"] == "Art. 1. Texto integral da norma."
    assert doc["capture"]["sha256"] == hashlib.sha256(pdf).hexdigest()


def test_quote_alone_is_metadata(monkeypatch):
    monkeypatch.setattr(cvm, "fetch_bytes_with_retry", {ACT: act_page(QUOTE)}.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "metadata_only"
    assert doc["articles"] == []


def test_inline_amendment_keeps_quote_inside_own_article(monkeypatch):
    page = act_page("<p>Art. 1º Altera o seguinte dispositivo.</p>" + QUOTE)
    monkeypatch.setattr(cvm, "fetch_bytes_with_retry", {ACT: page}.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "full_text"
    assert [art["number"] for art in doc["articles"]] == ["1"]
    assert "Texto de outra norma" in doc["articles"][0]["text"]
