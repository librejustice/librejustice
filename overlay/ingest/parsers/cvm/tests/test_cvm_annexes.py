from hashlib import sha256
from zipfile import ZipFile

from overlay.ingest.parsers.cvm.annexes import annex_links, audit_doc, primary_gaps


def test_separate_publisher_annexes_are_not_a_main_document():
    url = "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol175.html"
    html = b'<a href="main.pdf">Texto integral</a><a href="part.pdf">Anexo Normativo I</a>'
    assert annex_links(html, url) == {url.rsplit("/", 1)[0] + "/part.pdf": "Anexo Normativo I"}


def test_missing_primary_bytes_cannot_be_complete(tmp_path):
    digest = sha256(b"absent").hexdigest()
    doc = {"id": "fixture", "capture": {"sha256": digest}, "source_url": "https://example.test/act.html"}
    receipt = audit_doc(doc, tmp_path, {}, {})
    assert receipt["status"] == "unresolved"
    assert {gap["reason"] for gap in receipt["gaps"]} == {"primary_bytes_missing", "publisher_page_missing"}


def test_word_graphics_and_notes_require_separate_content_reconciliation(tmp_path):
    archive = tmp_path / "act.docx"
    with ZipFile(archive, "w") as zf:
        zf.writestr("word/document.xml", '<document xmlns="urn:example"><drawing/></document>')
        zf.writestr("word/footnotes.xml", '<notes xmlns="urn:example"><t>Condição adicional</t></notes>')
    assert [gap["reason"] for gap in primary_gaps(archive)] == [
        "word_body_object", "word_note_text_requires_reconciliation"
    ]


def test_matching_header_dimensions_do_not_clear_other_image_bytes(tmp_path, monkeypatch):
    from types import SimpleNamespace
    from pypdf import PdfWriter
    from pypdf.generic import DictionaryObject, EncodedStreamObject, NameObject, NumberObject
    from overlay.ingest.parsers.cvm import annexes

    writer = PdfWriter()
    writer.add_blank_page(width=725, height=129)
    obj = EncodedStreamObject()
    obj._data = b"distinct image bytes"
    obj.update({NameObject("/Type"): NameObject("/XObject"), NameObject("/Subtype"): NameObject("/Image"),
                NameObject("/Width"): NumberObject(725), NameObject("/Height"): NumberObject(129),
                NameObject("/Filter"): NameObject("/DCTDecode")})
    ref = writer._add_object(obj)
    writer.pages[0][NameObject("/Resources")] = DictionaryObject({
        NameObject("/XObject"): DictionaryObject({NameObject("/Logo"): ref})})
    path = tmp_path / "act.pdf"
    writer.write(path)
    listing = f"1 0 image 725 129 rgb 3 8 jpeg no {ref.idnum} 0"
    monkeypatch.setattr(annexes.subprocess, "run", lambda *args, **kwargs: SimpleNamespace(stdout=listing))
    assert primary_gaps(path) == [{"reason": "pdf_images_require_review", "pages": [1]}]
