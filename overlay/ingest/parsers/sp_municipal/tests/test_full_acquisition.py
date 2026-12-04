import hashlib
import json
from pathlib import Path

import pytest
import yaml

from overlay.ingest.parsers.sp_municipal import parser

DIR = Path(__file__).resolve().parents[1]
MANIFEST = yaml.safe_load((parser.REPO_ROOT / "overlay/manifests/sp_municipal.yaml").read_text())
ACT = parser.REPO_ROOT / "overlay/fixtures/raw/sp_municipal/lei13392_2002_consolidated.html"
SOURCE = "https://legislacao.prefeitura.sp.gov.br/leis/lei-13392-de-17-de-julho-de-2002"
ROW = {"source_id": "sp_municipal", "id": "urn:jl:sp_municipal:lei:2002-07-17;13392",
       "number": "13392", "date": "2002-07-17", "doc_type": "lei", "source_url": SOURCE}


def test_resume_snapshot_does_not_refetch_full_text(tmp_path):
    assert (DIR / "acquire.py").exists(), "missing resumable full-text acquisition"
    from overlay.ingest.parsers.sp_municipal.acquire import acquire
    inventory = tmp_path / "inventory.jsonl"
    inventory.write_text(json.dumps(ROW) + "\n")
    out = tmp_path / "full.jsonl"
    seen = []
    def fetch(url):
        seen.append(url)
        return ACT.read_bytes()
    args = dict(inventory=inventory, state=tmp_path / "state", output=out,
                manifest=MANIFEST, workers=1, fetch=fetch)
    first = acquire(**args)
    assert first["full_text"] == 1 and first["pending"] == first["failed"] == 0
    doc = json.loads(out.read_text())
    assert doc["id"] == ROW["id"]
    assert doc["capture"]["sha256"] == hashlib.sha256(ACT.read_bytes()).hexdigest()
    before = list(seen)
    assert acquire(**args) == first
    assert seen == before


def test_textless_wrapper_preserves_output_and_failure_reason(tmp_path):
    assert (DIR / "acquire.py").exists(), "missing full-text publication gate"
    from overlay.ingest.parsers.sp_municipal.acquire import acquire
    inv = tmp_path / "inventory.jsonl"
    inv.write_text(json.dumps(ROW) + "\n")
    out = tmp_path / "full.jsonl"
    out.write_text("previous corpus")
    report = acquire(inventory=inv, state=tmp_path / "state", output=out, manifest=MANIFEST,
                     workers=1, fetch=lambda _: b"<html><body>Sem texto</body></html>")
    assert report["failed"] == 1 and report["full_text"] == 0
    assert out.read_text() == "previous corpus"
    assert ROW["id"] in (tmp_path / "state/failures.jsonl").read_text()


def test_wrong_official_pdf_edition_is_rejected():
    assert (DIR / "full_text.py").exists(), "missing edition check"
    from overlay.ingest.parsers.sp_municipal.full_text import pdf_document
    text = "LEI Nº 13.392 DE 17 DE JULHO DE 2001\nArt. 1º Fica instituído o exemplo."
    with pytest.raises(ValueError, match="identity"):
        pdf_document(ROW, MANIFEST, [text], "https://www.saopaulo.sp.leg.br/iah/fulltext/leis/L13392.pdf", b"%PDF-")


def test_historical_decree_law_uses_official_number_from_catalogue_heading():
    from overlay.ingest.parsers.sp_municipal import full_text
    row = {**ROW, "id": "urn:jl:sp_municipal:decreto.lei:1939-09-14;gabinete-do-prefeito-1",
           "doc_type": "decreto.lei", "number": "gabinete-do-prefeito-1", "date": "1939-09-14",
           "title": "DECRETO LEI PREFEITO - PREF Nº 1 de 14 de Setembro de 1939"}
    assert hasattr(full_text, "archive_url")
    url = full_text.archive_url(row)
    assert url.endswith("/decretoslei/DLEI0001-1939.pdf")
    document = full_text.pdf_document(row, MANIFEST, [
        "DECRETO-LEI N.º 1 DE 14 DE SETEMBRO DE 1939\nArtigo 1.º Texto do decreto."
    ], url, b"%PDF-")
    assert document["id"] == row["id"] and document["number"] == "1"


def test_scan_watermark_alone_is_not_full_text():
    from overlay.ingest.parsers.sp_municipal.full_text import pdf_document
    good = "LEI Nº 13.392 DE 17 DE JULHO DE 2002\nArt. 1º Fica instituído o exemplo."
    watermark = "Câmara Municipal de São Paulo/SGP/Secretaria de Documentação/Disponibilizado pela Equipe"
    with pytest.raises(ValueError, match="page"):
        pdf_document(ROW, MANIFEST, [good, watermark], SOURCE, b"%PDF-")


def test_dated_original_catalogue_retains_full_facsimile_without_transcription(tmp_path):
    from io import BytesIO
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import archive, full_text
    writer = PdfWriter()
    writer.add_blank_page(width=100, height=100)
    buffer = BytesIO()
    writer.write(buffer)
    pdf = buffer.getvalue()
    url = full_text.archive_url(ROW)
    index = f'<td>LEI Nº 13.392&#160;17/07/2002 (<a href="{url}">texto original</a>)</td>'.encode()
    captures = full_text.Captures(tmp_path / "captures", lambda key: pdf if key == url else index)
    receipt = archive.prove(ROW, "13392", url, captures.read(url), captures)
    assert receipt["pages"] == 1
    assert receipt["sha256"] == hashlib.sha256(pdf).hexdigest()
    assert list((tmp_path / "facsimiles").rglob("*.json"))
    with pytest.raises(ValueError, match="confirm"):
        archive.prove({**ROW, "date": "2002-07-18"}, "13392", url, pdf, captures)


def test_changed_archived_original_blocks_atomic_publication(tmp_path):
    import gzip
    from overlay.ingest.parsers.sp_municipal.acquire import acquire
    inventory = tmp_path / "inventory.jsonl"
    inventory.write_text(json.dumps(ROW) + "\n")
    output = tmp_path / "full.jsonl"
    options = dict(inventory=inventory, state=tmp_path / "state", output=output,
                   manifest=MANIFEST, workers=1, fetch=lambda _: ACT.read_bytes())
    acquire(**options)
    output.write_text("prior publication")
    [capture] = list((tmp_path / "state/captures").rglob("*.gz"))
    capture.write_bytes(gzip.compress(b"other response"))
    with pytest.raises(ValueError, match="digest"):
        acquire(**options)
    assert output.read_text() == "prior publication"


def test_annex_receipt_hashes_bytes_and_reports_failed_assets(tmp_path):
    from overlay.ingest.parsers.sp_municipal import attachments, full_text
    html = b'<a href="/leis/test/anexo/map A.pdf">Mapa</a><a href="/leis/test/anexo/b.pdf">B</a>'
    pdf = b"%PDF-original-test"
    def fetch(url):
        if url == SOURCE:
            return html
        return pdf if "%20A" in url else b"<!doctype html>unavailable"
    captures = full_text.Captures(tmp_path / "captures", fetch)
    doc = {**ROW, "capture": {"sha256": hashlib.sha256(html).hexdigest()}}
    result = attachments.capture_act(doc, captures)
    [attachment] = result["attachments"]
    assert attachment["sha256"] == hashlib.sha256(pdf).hexdigest()
    assert attachment["media_type"] == "application/pdf"
    assert attachment["source_url"].endswith("/map%20A.pdf")
    assert result["failures"][0]["source_url"].endswith("/b.pdf")


def test_plano_diretor_download_index_distinguishes_original_maps_from_later_bills():
    from overlay.ingest.parsers.sp_municipal import attachments
    urls = attachments.files(b'<a href="/wp-content/uploads/2015/02/Mapa04_ZEIS1.pdf">PDF</a>'
                             b'<a href="/anexo_projeto_2023.pdf">PDF</a>',
                             attachments.PDE_INDEX, pde_index=True)
    assert list(urls) == ["https://gestaourbana.prefeitura.sp.gov.br/wp-content/uploads/2015/02/Mapa04_ZEIS1.pdf"]


def test_date_disagreement_needs_matching_independent_subject_and_pdf(tmp_path):
    from io import BytesIO
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import archive, full_text
    writer = PdfWriter()
    writer.add_blank_page(width=100, height=100)
    buffer = BytesIO()
    writer.write(buffer)
    pdf = buffer.getvalue()
    url = full_text.archive_url(ROW)
    record = (f'<td>LEI Nº 13.392 16/07/2002 (<a href="{url}">texto original</a>)</td>'
              '<td>Ementa:</td><td> </td><td>Dispõe sobre alienação de imóvel.</td>').encode()
    captures = full_text.Captures(tmp_path / "captures", lambda _: record)
    detail = b'<div class="bx-ementa">Correlacoes</div><div class="bx-ementa customStyle">DISPOE SOBRE ALIENACAO DE IMOVEL.</div>'
    receipt = archive.prove(ROW, "13392", url, pdf, captures, detail=(SOURCE, detail))
    assert receipt["camara_date"] == "2002-07-16"
    assert receipt["prefeitura_date"] == "2002-07-17"
    with pytest.raises(ValueError, match="confirm"):
        archive.prove(ROW, "13392", url, pdf, captures, detail=(SOURCE, detail.replace(b"IMOVEL", b"VEICULO")))
    generic = record.replace("Dispõe sobre alienação de imóvel.".encode(), b"Da outras providencias.")
    captures = full_text.Captures(tmp_path / "other", lambda _: generic)
    with pytest.raises(ValueError, match="confirm"):
        archive.prove(ROW, "13392", url, pdf, captures, detail=(SOURCE, detail.replace(
            b"DISPOE SOBRE ALIENACAO DE IMOVEL.", b"DA OUTRAS PROVIDENCIAS.")))


def test_rate_limit_honors_retry_after_and_keeps_first_success(tmp_path, monkeypatch):
    from email.message import Message
    from urllib.error import HTTPError
    from overlay.ingest.parsers.sp_municipal import full_text
    clock = [10.0]
    sleeps = []
    def advance(delay):
        sleeps.append(delay)
        clock[0] += delay
    monkeypatch.setattr(full_text.time, "monotonic", lambda: clock[0])
    monkeypatch.setattr(full_text.time, "sleep", advance)
    tries = []
    def fetch(url):
        tries.append(url)
        if len(tries) == 1:
            headers = Message()
            headers["Retry-After"] = "7"
            raise HTTPError(url, 429, "Too many requests", headers, None)
        return b"published"
    captures = full_text.Captures(tmp_path, fetch)
    assert captures.read(SOURCE) == captures.read(SOURCE) == b"published"
    assert sleeps == [7]
    assert tries == [SOURCE, SOURCE]


def test_single_unnumbered_article_preserves_published_designation():
    from overlay.ingest.parsers.sp_municipal.full_text import pdf_document
    text = "LEI Nº 13.392 DE 17 DE JULHO DE 2002\nArt. unico — Fica aberto um crédito especial."
    doc = pdf_document(ROW, MANIFEST, [text], SOURCE, b"%PDF-")
    assert [article["number"] for article in doc["articles"]] == ["único"]
    assert "Art. unico" in doc["text"]


def test_slow_scans_leave_a_worker_available_for_newer_texts(tmp_path, monkeypatch):
    from threading import Event
    from overlay.ingest.parsers.sp_municipal import acquire, full_text
    inventory = tmp_path / "inventory.jsonl"
    rows = [{**ROW, "number": str(i), "id": f"urn:jl:sp_municipal:lei:2002-07-17;{i}"} for i in range(1, 8)]
    inventory.write_text("".join(json.dumps(row) + "\n" for row in rows))
    newer_drained = Event()
    def resolve(row, manifest, captures):
        if int(row["number"]) < 4:
            assert newer_drained.wait(timeout=20)
        if row["number"] == "4":
            newer_drained.set()
        document = parser._parse_html_document(captures.read(SOURCE), manifest, source_url=SOURCE)
        return {**document, "id": row["id"], "number": row["number"]}
    monkeypatch.setattr(full_text, "resolve", resolve)
    report = acquire.acquire(inventory=inventory, state=tmp_path / "state", output=tmp_path / "full",
                             workers=2, fetch=lambda _: ACT.read_bytes(), manifest=MANIFEST)
    assert report == {"full_text": 7, "pending": 0, "failed": 0}


def test_camara_lookup_recovers_original_catalogued_in_previous_year(tmp_path, monkeypatch):
    from io import BytesIO
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import full_text, pdf_text
    row = {**ROW, "number": "239", "date": "1944-01-01", "doc_type": "decreto.lei",
           "id": "urn:jl:sp_municipal:decreto.lei:1944-01-01;239"}
    expected = "https://www.saopaulo.sp.leg.br/iah/fulltext/decretoslei/DLEI0239-1943.pdf"
    record = (f'<td>DECRETO-LEI Nº 239 31/12/1943 (<a href="{expected}">texto original</a>)</td>'
              '<td>Ementa:</td><td> </td><td>Abre crédito especial para obras públicas.</td>').encode()
    html = '<html><body><div class="bx-ementa">Abre crédito especial para obras públicas.</div></body></html>'.encode()
    writer = PdfWriter()
    writer.add_blank_page(width=100, height=100)
    buffer = BytesIO()
    writer.write(buffer)
    def fetch(url):
        if url == expected:
            return buffer.getvalue()
        if "/cgi-bin/" in url:
            return record
        return html
    captures = full_text.Captures(tmp_path / "captures", fetch)
    monkeypatch.setattr(pdf_text, "embedded", lambda _: [
        "DECRETO-LEI Nº 239 DE 31 DE DEZEMBRO DE 1943\nArt. único — Abre crédito especial para obras públicas."
    ])
    doc = full_text.resolve(row, MANIFEST, captures)
    assert doc["source_url"] == expected
    assert doc["original_facsimile"]["camara_date"] == "1943-12-31"


def test_verified_pdf_heading_keeps_all_original_pages_when_transcription_fails(tmp_path, monkeypatch):
    from io import BytesIO
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import full_text, pdf_text
    writer = PdfWriter()
    for _ in range(2):
        writer.add_blank_page(width=100, height=100)
    buf = BytesIO()
    writer.write(buf)
    def fetch(url):
        return buf.getvalue() if url.endswith(".pdf") else b"<html><body>Sem texto</body></html>"
    captures = full_text.Captures(tmp_path / "captures", fetch)
    pages = ["LEI Nº 13.392 DE 17 DE JULHO DE 2002\nArt. 1º Texto.", ""]
    monkeypatch.setattr(pdf_text, "embedded", lambda _: pages)
    monkeypatch.setattr(pdf_text, "scanned", lambda _, **kwargs: pages)
    with pytest.raises(ValueError, match="page"):
        full_text.resolve(ROW, MANIFEST, captures)
    [path] = list((tmp_path / "facsimiles").rglob("*.json"))
    receipt = json.loads(path.read_text())
    assert receipt["identity_method"] == "official_pdf_heading"
    assert receipt["sha256"] == hashlib.sha256(buf.getvalue()).hexdigest()
    assert receipt["pages"] == 2


def test_bound_volume_neighboring_acts_stay_outside_target_transcription():
    from overlay.ingest.parsers.sp_municipal.full_text import pdf_document
    before = "LEI Nº 13.391 DE 16 DE JULHO DE 2002\nArt. 1º Publicação anterior."
    target = "LEI Nº 13.392 DE 17 DE JULHO DE 2002\nArt. único — Disposição da norma selecionada."
    after = "LEI Nº 13.393 DE 18 DE JULHO DE 2002\nArt. 1º Publicação seguinte."
    doc = pdf_document(ROW, MANIFEST, [before + "\n" + target, after], SOURCE, b"%PDF-")
    assert doc["text"] == target
    assert doc["source_page_range"] == {"first": 1, "last": 1, "total": 2}
    assert len(doc["articles"]) == 1
    assert "seguinte" not in doc["articles"][0]["text"]


def test_interrupted_scan_resumes_at_first_unfinished_page(tmp_path, monkeypatch):
    from io import BytesIO
    from subprocess import CompletedProcess
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import pdf_text
    writer = PdfWriter()
    for _ in range(2):
        writer.add_blank_page(width=100, height=100)
    buf = BytesIO()
    writer.write(buf)
    monkeypatch.setattr(pdf_text, "_ocr_profile", lambda: "test-engine")
    monkeypatch.setattr(pdf_text.shutil, "which", lambda executable: f"/test/bin/{executable}")
    rendered = []
    interrupted = True
    def run(args, **kwargs):
        nonlocal interrupted
        if args[0] == "pdftoppm":
            rendered.append(int(args[args.index("-f") + 1]))
        elif rendered[-1] == 2 and interrupted:
            interrupted = False
            raise RuntimeError("interrupted OCR")
        return CompletedProcess(args, 0, f"Page {rendered[-1]}".encode(), b"")
    monkeypatch.setattr(pdf_text.subprocess, "run", run)
    with pytest.raises(RuntimeError, match="interrupted"):
        pdf_text.scanned(buf.getvalue(), cache_dir=tmp_path)
    assert pdf_text.scanned(buf.getvalue(), cache_dir=tmp_path) == ["Page 1", "Page 2"]
    assert rendered == [1, 2, 2]


def test_overlapping_reader_and_annex_worker_keep_one_official_response(tmp_path):
    from concurrent.futures import ThreadPoolExecutor
    from threading import Barrier
    from overlay.ingest.parsers.sp_municipal import full_text
    pending = Barrier(2)
    def reader(content):
        def fetch(_):
            pending.wait(timeout=10)
            return content
        return full_text.Captures(tmp_path, fetch).read(SOURCE)
    with ThreadPoolExecutor(max_workers=2) as pool:
        first, second = pool.map(reader, [b"time one", b"time two"])
    assert first == second
    assert first == full_text.Captures(tmp_path, lambda _: pytest.fail("unnecessary fetch")).read(SOURCE)


def test_subject_inflection_for_disputed_dates_requires_printed_identity(tmp_path):
    from overlay.ingest.parsers.sp_municipal import archive, full_text
    url = full_text.archive_url(ROW)
    record = (f'<td>LEI Nº 13.392 16/07/2002 (<a href="{url}">texto original</a>)</td>'
              '<td>Ementa:</td><td></td><td>Dispõe sobre denominação de vias públicas.</td>').encode()
    detail = '<div class="bx-ementa">Dispõe sobre a denominação de via pública.</div>'.encode()
    captures = full_text.Captures(tmp_path / "captures", lambda _: record)
    with pytest.raises(ValueError, match="confirm"):
        archive.lookup(ROW, "13392", captures, detail=(SOURCE, detail))
    _, result = archive.lookup(ROW, "13392", captures, detail=(SOURCE, detail),
                               pdf_identity=("lei", "13392", "2002-07-16"))
    assert result["subject_match"] == "subject_inflection_and_printed_heading"
    assert result["camara_ementa"] != result["prefeitura_ementa"]


def test_resume_reprocesses_old_pdf_without_transcription_provenance():
    import sqlite3
    import zlib
    from overlay.ingest.parsers.sp_municipal import acquire
    db = sqlite3.connect(":memory:")
    db.execute("CREATE TABLE acts(id TEXT PRIMARY KEY, item TEXT, status TEXT, body BLOB)")
    old = {"capture": {"media_type": "application/pdf"}, "text": "original"}
    db.execute("INSERT INTO acts VALUES(?,?,?,?)",
               (ROW["id"], json.dumps(ROW), "full_text", zlib.compress(json.dumps(old).encode())))
    acquire._audit_saved_pdf_boundaries(db)
    assert db.execute("SELECT status,body FROM acts").fetchone() == ("pending", None)


def test_archive_explicit_annex_without_known_extension_and_office_mime(tmp_path):
    from overlay.ingest.parsers.sp_municipal import attachments, full_text
    html = b'<a href="/leis/test/anexo/abc/tabela.docx">Anexo I</a><a href="/leis/test/anexo/abc/original.unknown">Anexo II</a>'
    captures = full_text.Captures(tmp_path / "captures", lambda url: html if url == SOURCE else b"PK\x03\x04document")
    doc = {**ROW, "capture": {"sha256": hashlib.sha256(html).hexdigest()}}
    result = attachments.capture_act(doc, captures)
    assert not result["failures"]
    assert [a["media_type"] for a in result["attachments"]] == [
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document", "application/octet-stream"]


def test_separate_heading_ocr_supplies_identity_and_preserves_source_transcription(tmp_path, monkeypatch):
    from io import BytesIO
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import full_text, pdf_text
    writer = PdfWriter()
    writer.add_blank_page(width=100, height=100)
    buf = BytesIO()
    writer.write(buf)
    url = full_text.archive_url(ROW)
    html = b"<html><body>Sem texto</body></html>"
    captures = full_text.Captures(tmp_path / "captures", lambda u: buf.getvalue() if u == url else html)
    monkeypatch.setattr(pdf_text, "embedded", lambda _: [""])
    monkeypatch.setattr(pdf_text, "scanned", lambda _, **kwargs: [
        "LEI Nº 13.39H DE 17 DE JULHO DE 2002\nArt. 1º Fica instituído o exemplo."
    ])
    monkeypatch.setattr(pdf_text, "scanned_heading", lambda _: "LEI Nº 13.392 DE 17 DE JULHO DE 2002")
    doc = full_text.resolve(ROW, MANIFEST, captures)
    assert doc["original_facsimile"]["heading_text"].startswith("LEI Nº 13.392")
    assert "13.39H" in doc["text"]


def test_large_raster_with_invisible_text_is_an_ocr_scan():
    from io import BytesIO
    from pypdf import PdfWriter
    from pypdf.generic import DecodedStreamObject, DictionaryObject, NameObject, NumberObject
    from overlay.ingest.parsers.sp_municipal import pdf_text
    writer = PdfWriter()
    page = writer.add_blank_page(width=600, height=800)
    image = DictionaryObject({NameObject("/Subtype"): NameObject("/Image"),
                              NameObject("/Width"): NumberObject(2000), NameObject("/Height"): NumberObject(3000)})
    page[NameObject("/Resources")] = DictionaryObject({
        NameObject("/XObject"): DictionaryObject({NameObject("/scan"): writer._add_object(image)})})
    stream = DecodedStreamObject()
    stream.set_data(b"q /scan Do Q BT 3 Tr (invisible transcription) Tj ET")
    page[NameObject("/Contents")] = writer._add_object(stream)
    buf = BytesIO()
    writer.write(buf)
    assert pdf_text.has_hidden_ocr(buf.getvalue())
    stream.set_data(b"q /scan Do Q BT 0 Tr (visible publisher text) Tj ET")
    buf = BytesIO()
    writer.write(buf)
    assert not pdf_text.has_hidden_ocr(buf.getvalue())


def test_comma_abbreviations_preserve_distinct_scanned_articles():
    from overlay.ingest.parsers.sp_municipal.full_text import pdf_document
    text = "LEI Nº 13.392 DE 17 DE JULHO DE 2002\nArt. i.º Redação inicial.\nArt, 2º — Disposição final."
    doc = pdf_document(ROW, MANIFEST, [text], SOURCE, b"%PDF-")
    assert [a["number"] for a in doc["articles"]] == ["1", "2"]
    assert "Disposição final" not in doc["articles"][0]["text"]


def test_longer_subject_uses_specific_particulars_from_printed_act():
    from overlay.ingest.parsers.sp_municipal.archive import _printed_subject_witness
    short = "dispoe sobre permuta de imovel"
    long = "dispoe sobre permuta de imovel a rua coronel lisboa por outro a rua jose maria lisboa"
    body = "Dispõe sobre permuta de imóvel. Art. 1º Na Rua Coronel Lisboa por outro na Rua José Maria Lisboa."
    assert _printed_subject_witness(short, long, body)
    assert not _printed_subject_witness(short, long, body.replace("José Maria", "Afonso"))


def test_signed_closing_and_catalogue_resolve_damaged_heading_year_only():
    from overlay.ingest.parsers.sp_municipal.full_text import pdf_document
    raw = ("LEI Nº 13.392 DE 17 DE JULHO DE 2007\nArt. 1º Fica instituído o exemplo.\n"
           "Prefeitura Municipal de São Paulo, 17 de julho de 2002,\nO Prefeito,\nAssinatura.")
    catalogue = {"catalogue_url": "https://www.saopaulo.sp.leg.br/exemplo"}
    doc = pdf_document(ROW, MANIFEST, [raw], SOURCE, b"%PDF-", catalogue=catalogue)
    assert doc["printed_signature"]["whole_page_heading_date"] == "2007-07-17"
    assert doc["printed_signature"]["date"] == "2002-07-17"
    with pytest.raises(ValueError, match="identity"):
        pdf_document(ROW, MANIFEST, [raw.replace("13.392", "13.391")], SOURCE, b"%PDF-", catalogue=catalogue)
    with pytest.raises(ValueError, match="identity"):
        pdf_document(ROW, MANIFEST, [raw], SOURCE, b"%PDF-")


def test_facsimile_pass_retains_original_pages_without_promoting_text_status(tmp_path):
    from io import BytesIO
    import sqlite3
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import acquire, facsimiles, full_text
    inv = tmp_path / "inventory.jsonl"
    inv.write_text(json.dumps(ROW) + "\n")
    ledger = tmp_path / "state.sqlite"
    with sqlite3.connect(ledger) as db:
        acquire._initialize(db, inv)
    writer = PdfWriter()
    writer.add_blank_page(width=100, height=100)
    buf = BytesIO()
    writer.write(buf)
    url = full_text.archive_url(ROW)
    record = f'<td>LEI Nº 13.392 17/07/2002 (<a href="{url}">texto original</a>)</td>'.encode()
    calls = []
    def fetch(target):
        calls.append(target)
        return buf.getvalue() if target == url else record
    options = dict(ledger=ledger, state=tmp_path, fetch=fetch)
    assert facsimiles.run(**options)["captured"] == 1
    assert facsimiles.run(**options)["attempted"] == 0
    assert len(calls) == 2
    with sqlite3.connect(ledger) as db:
        assert db.execute("select status,body from acts").fetchone() == ("pending", None)


def test_facsimile_receipt_retains_independent_heading_and_catalogue_proof(tmp_path):
    from overlay.ingest.parsers.sp_municipal import archive, full_text
    cap = full_text.Captures(tmp_path / "captures", None)
    base = {"id": ROW["id"], "sha256": "first", "source_url": SOURCE}
    archive.save_receipt(cap, "facsimiles", {**base, "catalogue_url": "catalogue", "identity_method": "camara_catalogue"})
    archive.save_receipt(cap, "facsimiles", {**base, "heading_text": "printed title", "identity_method": "official_pdf_heading"})
    archive.save_receipt(cap, "facsimiles", {**base, "sha256": "second", "source_url": "other"})
    [path] = list((tmp_path / "facsimiles").rglob("*.json"))
    receipt = json.loads(path.read_text())
    assert receipt["sha256"] == "first" and receipt["identity_method"] == "camara_catalogue"
    assert receipt["heading_text"] == "printed title"
    assert receipt["alternate_originals"][0]["sha256"] == "second"


def test_facsimile_resume_reports_previously_unverified_pending_ids(tmp_path):
    from contextlib import closing
    import sqlite3
    from overlay.ingest.parsers.sp_municipal import acquire, facsimiles
    inv = tmp_path / "inventory.jsonl"
    inv.write_text(json.dumps(ROW) + "\n")
    dbpath = tmp_path / "state.sqlite"
    with closing(sqlite3.connect(dbpath)) as db:
        acquire._initialize(db, inv)
    options = dict(ledger=dbpath, state=tmp_path, fetch=lambda _: b"<html>No original</html>")
    assert facsimiles.run(**options)["unverified"] == 1
    report = facsimiles.run(**options)
    assert report["attempted"] == 0 and report["prior_unverified"] == 1


def test_nineteenth_century_title_number_and_dated_issuer_are_linked():
    from overlay.ingest.parsers.sp_municipal import full_text
    body = ("LEI N. 7\nDistingue os dois poderes municipaes.\nArt. 1.º Texto da lei.\n"
            "Intendencia de Justiça e Policia da Camara Municipal de S. Paulo, 28 de novembro de 1892.\nO Intendente,")
    identity, evidence = full_text.printed_number_and_closing([body])
    assert identity == ("lei", "7", "1892-11-28")
    assert evidence["printed_number_line"] == "LEI N. 7"
    assert full_text.printed_number_and_closing([body + "\nLEI N. 8"]) is None
    assert full_text.printed_number_and_closing([body.split("Intendencia")[0]]) is None


def test_facsimile_pass_accepts_publisher_pdf_that_self_identifies_an_unlisted_act(tmp_path, monkeypatch):
    from io import BytesIO
    from pypdf import PdfWriter
    from overlay.ingest.parsers.sp_municipal import facsimiles, full_text, pdf_text
    writer = PdfWriter()
    writer.add_blank_page(width=100, height=100)
    buf = BytesIO()
    writer.write(buf)
    url = full_text.archive_url(ROW)
    cap = full_text.Captures(tmp_path / "captures", lambda u: buf.getvalue() if u == url else b"<html>Absent</html>")
    monkeypatch.setattr(pdf_text, "embedded", lambda _: ["LEI Nº 13.392 DE 17 DE JULHO DE 2002"])
    result = facsimiles.original(ROW, cap)
    assert result["source_url"] == url and result["identity_method"] == "official_pdf_heading"
