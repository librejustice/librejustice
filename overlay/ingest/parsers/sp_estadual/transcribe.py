"""Extract every PDF page and transcribe high-confidence scans in Portuguese."""
import csv
import io
from pathlib import Path
import re
import shutil
import subprocess
import tempfile



class TranscriptionReview(ValueError):
    def __init__(self, draft):
        super().__init__("ocr_requires_review")
        self.draft = draft


def ocr_pass(image, psm):
    proc = subprocess.run(
        ["tesseract", str(image), "stdout", "-l", "por", "--psm", str(psm), "tsv"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120,
    )
    if proc.returncode:
        raise ValueError("unreadable_image")
    tsv = proc.stdout.decode()
    words = []
    scores = []
    previous = None
    for word in csv.DictReader(io.StringIO(tsv), delimiter="\t"):
        text = (word.get("text") or "").strip()
        if word.get("level") != "5" or not text:
            continue
        line = tuple(word[field] for field in ("block_num", "par_num", "line_num"))
        if previous is not None and previous != line:
            words.append("\n")
        words.append(text)
        scores.append((len(text), float(word["conf"])))
        previous = line
    score = sum(n * c for n, c in scores) / max(sum(n for n, _ in scores), 1)
    return {"text": " ".join(words).replace(" \n ", "\n"), "confidence": round(score, 2),
            "words": len(scores), "segmentation_mode": psm, "tsv": tsv}


def ink_accounted_for(image, tsv):
    """Require every source mark to lie inside a recognized word box."""
    try:
        from PIL import Image, ImageChops, ImageDraw
        with Image.open(image) as source:
            channels = source.convert("RGB").split()
            grey = ImageChops.darker(ImageChops.darker(channels[0], channels[1]), channels[2])
            # Off-white scan backgrounds are common. Require all visually distinct ink.
            remaining = grey.point(lambda value: 255 if value < 235 else 0)
    except (ImportError, OSError, ValueError):
        return False
    draw = ImageDraw.Draw(remaining)
    for word in csv.DictReader(io.StringIO(tsv), delimiter="\t"):
        if word.get("level") != "5" or not (word.get("text") or "").strip():
            continue
        x, y, w, h = (int(word[field]) for field in ("left", "top", "width", "height"))
        if w > 0 and h > 0:
            draw.rectangle((x - 1, y - 1, x + w, y + h), fill=0)
    return remaining.getbbox() is None


def ocr(image):
    if not shutil.which("tesseract"):
        raise ValueError("ocr_engine_unavailable")
    first = ocr_pass(image, 3)
    numbers = re.findall(r"\d[\d.,]*", first["text"])
    alternate = ocr_pass(image, 6)
    numeric_agreement = numbers == re.findall(r"\d[\d.,]*", alternate["text"])
    best = max((first, alternate), key=lambda p: (p["words"] >= 4, p["confidence"]))
    if (min(p["words"] for p in (first, alternate)) >= 4
            and min(p["confidence"] for p in (first, alternate)) >= 90 and numeric_agreement
            and first["text"].split() == alternate["text"].split()
            and all(ink_accounted_for(image, p["tsv"]) for p in (first, alternate))):
        return best["text"]
    raise TranscriptionReview({"language": "por", "passes": [first, alternate]})


def extract(raw, *, defer_pdf_ocr=False):
    """Return text and an extraction method; never skip an unreadable page."""
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        if not raw.startswith(b"%PDF-"):
            from .budget_grid import read
            grid = read(raw)
            if grid is not None:
                if grid["unknown_cells"]:
                    raise TranscriptionReview({"language": "por", "budget_grid": grid, "passes": []})
                return grid["text"], "publisher_budget_grid"
            image = root / "scan"
            image.write_bytes(raw)
            return ocr(image), "ocr_por"
        pdf = root / "source.pdf"
        pdf.write_bytes(raw)
        if shutil.which("pdftotext") and shutil.which("pdfimages"):
            result = subprocess.run(["pdftotext", "-layout", "-enc", "UTF-8", str(pdf), "-"],
                                    capture_output=True, timeout=180)
            if result.returncode:
                raise ValueError("unreadable_pdf")
            pages = result.stdout.decode().split("\f")
            if pages and not pages[-1].strip():
                pages.pop()
            images = subprocess.run(["pdfimages", "-list", str(pdf)], capture_output=True, timeout=90)
            if images.returncode:
                raise ValueError("unreadable_pdf_images")
            raster_pages = set()
            for line in images.stdout.decode().splitlines()[2:]:
                cells = line.split()
                if len(cells) >= 5 and cells[2] == "image":
                    raster_pages.add(int(cells[0]))
        else:
            from pypdf import PdfReader
            from pypdf.errors import PyPdfError
            try:
                reader = PdfReader(io.BytesIO(raw))
                pages = [page.extract_text() or "" for page in reader.pages]
                raster_pages = {i for i, page in enumerate(reader.pages, 1) if page.images.keys()}
            except (PyPdfError, OSError, ValueError, KeyError, IndexError) as exc:
                raise ValueError("unreadable_pdf") from exc
        if not pages:
            raise ValueError("empty_pdf")
        if defer_pdf_ocr and (raster_pages or any(not page.strip() for page in pages)):
            raise ValueError("pdf_awaiting_transcription")
        method = "pdf_text"
        for i, page in enumerate(pages, 1):
            if i not in raster_pages and page.strip():
                continue
            if not shutil.which("pdftoppm"):
                raise ValueError("pdf_render_engine_unavailable")
            prefix = root / "page"
            proc = subprocess.run(["pdftoppm", "-f", str(i), "-l", str(i), "-r", "240",
                                   "-scale-to", "3500", "-png", "-singlefile", str(pdf), str(prefix)],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=120)
            if proc.returncode:
                raise ValueError("unreadable_pdf_page")
            try:
                transcription = ocr(prefix.with_suffix(".png"))
            except TranscriptionReview as exc:
                exc.draft["page"] = i
                raise
            if not page.strip():
                pages[i - 1] = transcription
            else:
                # Retain the encoded source and any wording only visible in its images.
                known = " ".join(page.split()).casefold()
                extra = [line for line in transcription.splitlines()
                         if " ".join(line.split()).casefold() not in known]
                if extra:
                    pages[i - 1] += "\n" + "\n".join(extra)
            method = "pdf_with_ocr_por"
        return "\n\n".join(pages), method
