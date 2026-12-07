import io
from pathlib import Path

import pytest

from overlay.ingest.parsers.sp_estadual.budget_grid import read

Image = pytest.importorskip("PIL.Image")
# Source 0 in budget-glyphs.json, cropped at (0, 153, 679, 174).
ROW = Path(__file__).parent / "fixtures" / "budget-row.png"


def png(image):
    data = io.BytesIO()
    image.save(data, "PNG")
    return data.getvalue()


def test_recognized_printed_amount_keeps_its_column():
    grid = read(ROW.read_bytes())
    assert grid["unknown_cells"] == []
    assert len(grid["text"]) == 82
    assert grid["text"][60:65] == "15014" and grid["text"][73:80] == "600.000"


def test_unknown_printed_cell_keeps_its_box_and_prevents_complete_transcription():
    from overlay.ingest.parsers.sp_estadual.transcribe import TranscriptionReview, extract
    im = Image.open(ROW)
    im.putpixel((606, 5), (0, 0, 0))
    with pytest.raises(TranscriptionReview) as caught:
        extract(png(im))
    assert 73 in {cell["column"] for cell in caught.value.draft["budget_grid"]["unknown_cells"]}


def test_off_grid_footnote_is_never_discarded():
    im = Image.open(ROW)
    im.putpixel((200, 20), (160, 160, 160))
    assert read(png(im)) is None


def test_lightening_a_digit_cannot_make_it_disappear_as_whitespace():
    im = Image.open(ROW)
    for x in range(604, 611):
        for y in range(im.height):
            if im.getpixel((x, y)) != (255, 255, 255):
                im.putpixel((x, y), (215, 215, 215))
    assert read(png(im))["unknown_cells"]


def test_agreeing_ocr_drafts_cannot_certify_an_unread_amount(monkeypatch):
    from overlay.ingest.parsers.sp_estadual import transcribe
    calls = []
    def omit_amount(image, psm):
        calls.append(psm)
        return {"text": "passagens e despesas com", "words": 4, "confidence": 99,
                "tsv": "level\tleft\ttop\twidth\theight\ttext\n5\t100\t4\t150\t10\tpassagens"}
    monkeypatch.setattr(transcribe, "ocr_pass", omit_amount)
    with pytest.raises(transcribe.TranscriptionReview):
        transcribe.ocr(ROW)
    assert calls == [3, 6]
