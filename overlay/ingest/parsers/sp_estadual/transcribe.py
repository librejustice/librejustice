"""Extract every PDF page and transcribe high-confidence scans in Portuguese."""
import csv
import io
from pathlib import Path
import re
import shutil
import subprocess
import tempfile



def ocr(image):
    if not shutil.which("tesseract"):
        raise ValueError("ocr_engine_unavailable")
    proc = subprocess.run(
        ["tesseract", str(image), "stdout", "-l", "por", "tsv"],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=120,
    )
    if proc.returncode:
        raise ValueError("unreadable_image")
    words = []
    scores = []
    previous = None
    for word in csv.DictReader(io.StringIO(proc.stdout.decode()), delimiter="\t"):
        text = (word.get("text") or "").strip()
        if word.get("level") != "5" or not text:
            continue
        line = tuple(word[field] for field in ("block_num", "par_num", "line_num"))
        if previous is not None and previous != line:
            words.append("\n")
        words.append(text)
        scores.append((len(text), float(word["conf"])))
        previous = line
    if len(scores) < 4 or sum(n * c for n, c in scores) / sum(n for n, _ in scores) < 90:
        raise ValueError("ocr_requires_review")
    return " ".join(words).replace(" \n ", "\n")


def extract(raw):
    """Return text and an extraction method; never skip an unreadable page."""
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        if not raw.startswith(b"%PDF-"):
            image = root / "scan"
            image.write_bytes(raw)
            return ocr(image), "ocr_por"
        from pypdf import PdfReader
        from pypdf.errors import PyPdfError

        try:
            reader = PdfReader(io.BytesIO(raw))
            pages = [page.extract_text() or "" for page in reader.pages]
        except (PyPdfError, OSError, ValueError, KeyError, IndexError) as exc:
            raise ValueError("unreadable_pdf") from exc
        if not pages:
            raise ValueError("empty_pdf")
        method = "pdf_text"
        pdf = root / "source.pdf"
        for i, page in enumerate(pages, 1):
            if len(re.findall(r"\w+", page)) >= 5:
                continue
            if not shutil.which("pdftoppm"):
                raise ValueError("pdf_render_engine_unavailable")
            if not pdf.exists():
                pdf.write_bytes(raw)
            prefix = root / "page"
            proc = subprocess.run(["pdftoppm", "-f", str(i), "-l", str(i), "-r", "240",
                                   "-scale-to", "3500", "-png", "-singlefile", str(pdf), str(prefix)],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=120)
            if proc.returncode:
                raise ValueError("unreadable_pdf_page")
            pages[i - 1] = ocr(prefix.with_suffix(".png"))
            method = "pdf_with_ocr_por"
        return "\n\n".join(pages), method
