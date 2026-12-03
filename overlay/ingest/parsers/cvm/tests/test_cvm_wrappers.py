import hashlib

from overlay.ingest.parsers.cvm.tests.pdf_fixture import article_pdf

from overlay.ingest.parsers.cvm import cvm_sources as cvm


ACT = "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol160.html"
PDF = ACT.rsplit("/", 1)[0] + "/anexos/resol160consolid.pdf"
QUOTE = "<p>Dispositivo citado:</p><p>“Art. 9º Texto de outra norma.”</p>"
LINK = '<a href="anexos/resol160consolid.pdf">Texto integral</a>'


def act_page(body):
    return (
        "<html><body><h2>Resolução CVM nº 160, de 13 de julho de 2022</h2>"
        + body + "</body></html>"
    ).encode()


def test_wrapper_follows_attachment(monkeypatch):
    pdf = article_pdf("Art. 1. Texto integral da norma.")
    responses = {ACT: act_page(QUOTE + LINK), PDF: pdf}
    monkeypatch.setattr(cvm, "fetch_binary_cached", responses.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "full_text"
    assert doc["text"] == "Art. 1. Texto integral da norma."
    assert doc["capture"]["sha256"] == hashlib.sha256(pdf).hexdigest()


def test_quote_alone_is_metadata(monkeypatch):
    monkeypatch.setattr(cvm, "fetch_binary_cached", {ACT: act_page(QUOTE)}.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "metadata_only"
    assert doc["articles"] == []


def test_inline_amendment_keeps_quote_inside_own_article(monkeypatch):
    page = act_page("<p>Art. 1º Altera o seguinte dispositivo.</p>" + QUOTE)
    monkeypatch.setattr(cvm, "fetch_binary_cached", {ACT: page}.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "full_text"
    assert [art["number"] for art in doc["articles"]] == ["1"]
    assert "Texto de outra norma" in doc["articles"][0]["text"]


def test_unidentified_attachment_cannot_supply_another_acts_text(monkeypatch):
    link = '<a href="consolidado.pdf">Texto integral</a>'
    monkeypatch.setattr(cvm, "fetch_binary_cached", {ACT: act_page(QUOTE + link)}.__getitem__)
    doc = cvm.fetch_and_parse_act_url(ACT, {})
    assert doc["availability"] == "metadata_only"
    assert doc["articles"] == []
