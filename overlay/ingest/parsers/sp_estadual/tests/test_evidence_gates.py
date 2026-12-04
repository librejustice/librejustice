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


def test_transient_asset_failure_is_retryable_but_a_review_result_is_not(tmp_path):
    import sqlite3
    from overlay.ingest.parsers.sp_estadual.assets import retry_after, schema
    db = sqlite3.connect(tmp_path / "db")
    schema(db)
    retry_after(db, "archive", ("url", None, None, None, "HTTP Error 503"))
    row = db.execute("SELECT attempts, retry_at > unixepoch() FROM asset_retries").fetchone()
    assert row == (1, 1)
    retry_after(db, "archive", ("url", "sha", "image/png", "2026-12-03", None))
    retry_after(db, "transcribe", ("url", "sha", None, None, "ocr_requires_review"))
    assert db.execute("SELECT COUNT(*) FROM asset_retries").fetchone()[0] == 0


def test_csv_and_spreadsheet_values_keep_their_coordinates():
    from io import BytesIO
    from zipfile import ZipFile
    from overlay.ingest.parsers.sp_estadual.office import office_text

    assert office_text(b"Local;Valor\nSantos;22", "tabela.csv")[0] == "Local\tValor\nSantos\t22"
    buf = BytesIO()
    with ZipFile(buf, "w") as archive:
        archive.writestr("xl/workbook.xml", '<workbook xmlns:r="urn:rel"><sheets><sheet name="Receita" r:id="r1"/></sheets></workbook>')
        archive.writestr("xl/_rels/workbook.xml.rels", '<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>')
        archive.writestr("xl/worksheets/sheet1.xml", '<worksheet><sheetData><row><c r="C2"><v>220</v></c></row></sheetData></worksheet>')
    assert office_text(buf.getvalue(), "anexo.xlsx") == ("Receita\nC2: 220", "xlsx")


def test_caption_date_without_de_before_month_identifies_the_signed_statute():
    assert title_match("LEI Nº 17.725, DE 19 JULHO DE 2023", "lei", "17725", "2023-07-19")


def test_conflicting_numeric_ocr_is_retained_as_an_unverified_draft(tmp_path, monkeypatch):
    import gzip
    import json
    from overlay.ingest.parsers.sp_estadual import assets, transcribe
    monkeypatch.setattr(transcribe.shutil, "which", lambda _: "/tesseract")
    def result(image, mode):
        return {"text": "valor total de " + ("100,00" if mode == 3 else "100,01"),
                "confidence": 99, "words": 4, "segmentation_mode": mode, "tsv": ""}
    monkeypatch.setattr(transcribe, "ocr_pass", result)
    url = "https://www.al.sp.gov.br/repositorio/legislacao/anexo.png"
    row = assets.asset(tmp_path, url, lambda _: b"raw scanned source bytes")
    assert row[3] is None and row[-1] == "ocr_requires_review"
    draft = json.load(gzip.open(next((tmp_path / "reviews").rglob("*.gz"))))
    assert draft["source_sha256"] == row[1]
    assert [p["text"] for p in draft["passes"]] == ["valor total de 100,00", "valor total de 100,01"]


def test_publication_redirect_and_ementa_do_not_establish_an_act_body():
    html = ('<html><body><a href="/norma/12">Ficha informativa</a><h1>Lei 21 de 2026</h1>'
            '<h3>Institui o Plano Plurianual do Estado.</h3><center><a href="https://www.planejamento.sp.gov.br/">'
            'Texto disponível no Portal da Secretaria da Fazenda e Planejamento do Estado de São Paulo</a></center></body></html>')
    with pytest.raises(ValueError):
        run(html)


def test_a_pdf_cited_as_a_different_law_is_not_an_operative_annex():
    raw = ('<html><body><a href="/norma/12">Ficha informativa</a><h1>Lei 21 de 2026</h1>'
           '<p>O Governador institui o regime financeiro descrito pela norma.</p><a href="lei98.pdf">'
           'Veja a Lei nº 98</a></body></html>').encode()
    with pytest.raises(ValueError, match="scope"):
        normalize(BASE, raw, SOURCE, hashlib.sha256(raw).hexdigest(), "2026-12-03",
                  attachment_text="Outra lei com artigos diferentes.")


def test_historic_publisher_heading_can_identify_numbered_act_without_ficha():
    html = ('<html><body><img src="logo.gif"><p class="TITULO"><font id="TITULO">'
            'LEI N. 21, DE 1 DE FEVEREIRO DE 2026</font></p><p class="CORPO">'
            'Artigo 1.º - Fica instituído o programa de proteção dos rios estaduais.</p></body></html>')
    assert run(html)["availability"] == "full_text"
    with pytest.raises(ValueError):
        run(html.replace("N. 21", "N. 22"))
    with pytest.raises(ValueError):
        run(html.replace('<img', '<a href="/norma/99">Ficha informativa</a><img'))


def test_old_numeric_ocr_is_withheld_until_revalidated():
    import sqlite3
    from overlay.ingest.parsers.sp_estadual.assets import attachments, schema, TRANSCRIPTION_REVISION
    db = sqlite3.connect(":memory:")
    schema(db)
    db.execute("INSERT INTO source_assets VALUES('x',0,'url')")
    db.execute("INSERT INTO archives VALUES('url','sha','image/png','now',NULL)")
    db.execute("INSERT INTO assets VALUES('url','sha','old','100,01',NULL)")
    assert attachments(db, "x")[0] is None
    assert attachments(db, "x")[1][0]["status"] == "awaiting_transcription"
    db.execute("INSERT INTO transcription_revision VALUES('url',?)", (TRANSCRIPTION_REVISION,))
    assert attachments(db, "x")[0] == "100,01"


def test_first_visible_legacy_caption_identifies_act_but_later_quotation_cannot():
    html = ('<html><body><img src="logo.gif"><div><span>LEI N. 21, DE 1 DE FEVEREIRO DE 2026'
            '</span></div><p>Artigo 1.º - Fica instituído o programa de proteção dos rios estaduais.</p></body></html>')
    assert run(html)["availability"] == "full_text"
    with pytest.raises(ValueError):
        run(html.replace('<div>', '<p>Citação da deliberação anterior</p><div>'))


def test_same_day_unnumbered_laws_require_distinct_subjects_and_matching_printed_caption():
    import json
    import sqlite3
    from overlay.ingest.parsers.sp_estadual.normalize import unnumbered_identity, unique_unnumbered_subjects
    db = sqlite3.connect(":memory:")
    db.execute("CREATE TABLE acts(id,listing)")
    subjects = ["Autoriza a doação de um terreno na capital", "Autoriza a doação de um terreno na capital",
                "Autoriza a doação de um imóvel no município de Santos"]
    for n, subject in enumerate(subjects):
        data = {"nuNorma": "0", "tipo": "Decreto", "data": "01/02/2026", "dsEmenta": subject}
        db.execute("INSERT INTO acts VALUES(?,?)", (str(n), json.dumps(data)))
    candidates = unique_unnumbered_subjects(db)
    assert set(candidates) == {"2"}
    doc = {**BASE, "number": "0", "doc_type": "decreto", "text": subjects[2]}
    assert unnumbered_identity(doc, "Decreto de 1 de fevereiro de 2026", subjects[2], candidates["2"])
    assert not unnumbered_identity(doc, "Decreto de 1 de fevereiro de 2026", subjects[1], candidates["2"])


def test_unlinked_numbered_provision_in_legacy_inline_markup_counts_as_operative_text():
    html = ('<html><body><span>LEI N. 21, DE 1 DE FEVEREIRO DE 2026</span><br>'
            '<span>Artigo 1.º - Fica declarado de utilidade pública o instituto.</span></body></html>')
    assert run(html)["availability"] == "full_text"
    with pytest.raises(ValueError):
        run(html.replace('<span>Artigo', '<span><a href="citado.html">Artigo').replace('instituto.', 'instituto.</a>'))


def test_deferred_pdf_outcome_cannot_poison_a_verified_normalization_cache(tmp_path):
    from overlay.ingest.parsers.sp_estadual import result_cache
    key = tmp_path / "result.gz"
    result_cache.store(key, {"availability": "metadata_only"}, "pdf_awaiting_transcription")
    assert not key.exists()


def test_signed_caption_split_across_markup_keeps_its_exact_number_and_date():
    page = ('<html><body><div><span>LEI Nº 21,</span> <span>DE 1 DE FEVEREIRO</span> '
            '<span>DE 2026</span></div><p>Artigo 1.º - Fica instituído o programa de preservação ambiental.</p></body></html>')
    assert run(page)["availability"] == "full_text"
    with pytest.raises(ValueError):
        run(page.replace("Nº 21", "Nº 25"))


def test_legacy_encoding_preserves_the_caption_of_an_extensionless_annex():
    page = ('<html><meta charset="windows-1252"><body><h1>Lei 21</h1>'
            '<a href="/servlet/parte?id=23">Apêndice complementar</a></body></html>')
    assert asset_urls(page.encode("cp1252"), SOURCE) == ["https://www.al.sp.gov.br/servlet/parte?id=23"]
