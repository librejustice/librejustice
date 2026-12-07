from datetime import datetime, timezone
import hashlib

import pytest

from overlay.ingest.parsers.sp_estadual.normalize import normalize


BASE = dict(id="urn:jl:sp_estadual:ato:2026-02-01;21", id_norma="12", number="21",
            doc_type="ato", date="2026-02-01", status="unknown", text="Designação.",
            title="Designação.", availability="metadata_only")


def run(html):
    raw = html.encode()
    return normalize(BASE, raw, "https://www.al.sp.gov.br/repositorio/legislacao/ato.html",
                     hashlib.sha256(raw).hexdigest(), datetime.now(timezone.utc).isoformat())


def test_real_body_with_no_numbered_article_is_preserved_and_can_be_indexed():
    doc = run('<html><body><a href="/norma/12">Ficha informativa</a><h1>Ato 21 de 2026</h1>'
              '<h2>Designação.</h2><p>O Presidente designa Maria para integrar a comissão de obras.</p>'
              '<p>Assembleia Legislativa, 1 de fevereiro de 2026.</p></body></html>')
    assert doc["availability"] == "full_text"
    assert doc["articles"] == [] and "designa Maria" in doc["text"]
    assert doc["status"] == "unknown"


@pytest.mark.parametrize("change", ["wrong", "summary", "image"])
def test_mismatched_act_abstract_or_unread_annex_cannot_be_full_text(change):
    body = '<p>O Presidente designa Maria para integrar a comissão de obras.</p>'
    if change == "summary":
        body = '<p>Designação.</p>'
    if change == "image":
        body += '<img src="anexo.jpg">'
    id_ = 13 if change == "wrong" else 12
    with pytest.raises(ValueError):
        run(f'<html><body><a href="/norma/{id_}">Ficha informativa</a><h1>Ato 21 de 2026</h1>{body}</body></html>')


def test_asset_capture_is_reusable_even_if_transcription_needs_review(tmp_path):
    from overlay.ingest.parsers.sp_estadual.assets import asset
    payload = b"source image bytes"
    def reject(raw):
        raise ValueError("ocr_requires_review")
    src = "https://www.al.sp.gov.br/repositorio/legislacao/anexo.png"
    first = asset(tmp_path, src, lambda _: payload, reject)
    assert first[1] == hashlib.sha256(payload).hexdigest()
    assert first[-1] == "ocr_requires_review"
    second = asset(tmp_path, src, lambda _: pytest.fail(), lambda raw: ("anexo", "ocr_por"))
    assert second[3] == "anexo" and second[1] == first[1]


def test_inspection_retains_duplicate_images_in_source_order_even_before_ocr(tmp_path):
    import json
    import sqlite3

    from overlay.ingest.parsers.sp_estadual.acquire import atomic_gzip
    from overlay.ingest.parsers.sp_estadual.assets import asset_path, schema
    from overlay.ingest.parsers.sp_estadual.inspect_act import inspect

    url = "https://www.al.sp.gov.br/repositorio/legislacao/norma.html"
    img_url = url.replace("norma.html", "page.png")
    raw = b'<html><h1>Ato</h1><img src="page.png"><img src="page.png"></html>'
    image = b'\x89PNGexample'
    sha = hashlib.sha256(raw).hexdigest()
    img_sha = hashlib.sha256(image).hexdigest()
    atomic_gzip(tmp_path / "blobs" / sha[:2] / (sha + ".gz"), raw)
    atomic_gzip(tmp_path / asset_path(img_url), image)
    db = sqlite3.connect(tmp_path / "acquisition.sqlite")
    schema(db)
    db.execute("CREATE TABLE acts (state,listing,url,sha,fetched,id)")
    db.execute("INSERT INTO acts VALUES(?,?,?,?,?,?)", ("captured", "{}", url, sha, "2026-12-01", "1"))
    db.executemany("INSERT INTO source_assets VALUES(?,?,?)", [("1", 0, img_url), ("1", 1, img_url)])
    db.execute("INSERT INTO archives VALUES(?,?,?,?,?)", (img_url, img_sha, "image/png", "2026-12-01", None))
    db.commit()
    report = inspect(tmp_path, "1", tmp_path / "reader")
    assert report["all_source_files_archived"]
    assert [r["sequence"] for r in report["files"]] == [0, 1, 2]
    assert report["files"][1]["status"] == "awaiting_transcription"
    assert (tmp_path / "reader/0002.png").read_bytes() == image


def test_fazenda_budget_candidates_exclude_proposals_and_require_budget_subject():
    from overlay.ingest.parsers.sp_estadual.budgets import candidates
    law = {"tipo": "Lei", "nuNorma": "17990", "data": "23/07/2024",
           "dsEmenta": "Dispõe sobre as Diretrizes Orçamentárias para o exercício de 2025"}
    catalogs = {"LDO": [("LDO_2025.pdf", "final"), ("PLDO_2025.pdf", "proposal")], "LOA": []}
    assert candidates(law, catalogs) == ["final"]
    assert candidates({**law, "dsEmenta": "Orienta a educação estadual."}, catalogs) == []


def test_pdf_identity_requires_matching_statute_and_signature_date():
    from overlay.ingest.parsers.sp_estadual.normalize import title_match
    text = "Governo do Estado de São Paulo.\nLEI Nº 17.990, DE 23 DE JULHO DE 2024."
    assert title_match(text, "lei", "17990", "2024-07-23")
    assert not title_match(text, "lei", "17990", "2024-07-24")
    assert not title_match(text, "lei", "1799", "2024-07-23")
