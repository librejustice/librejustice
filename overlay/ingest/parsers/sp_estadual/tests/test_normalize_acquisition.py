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
