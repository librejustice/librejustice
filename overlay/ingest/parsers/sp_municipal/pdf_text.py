"""Extract complete PDF pages, with local Portuguese OCR for scanned publications."""
import io
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

from pypdf import PdfReader


def embedded(data):
    if shutil.which("pdftotext"):
        result = subprocess.run(["pdftotext", "-layout", "-enc", "UTF-8", "-", "-"],
                                input=data, capture_output=True, check=True, timeout=120)
        pages = result.stdout.decode("utf-8").split("\f")
        if pages and not pages[-1].strip():
            pages.pop()
        return pages
    return [p.extract_text(extraction_mode="layout") for p in PdfReader(io.BytesIO(data)).pages]


def scanned(data):
    if not shutil.which("pdftoppm") or not shutil.which("tesseract"):
        raise ValueError("scanned original requires pdftoppm and Portuguese tesseract")
    count = len(PdfReader(io.BytesIO(data)).pages)
    if count == 0:
        raise ValueError("PDF has no pages")
    pages = []
    with TemporaryDirectory(prefix="jl-municipal-ocr-") as tmp:
        source = Path(tmp) / "source.pdf"
        source.write_bytes(data)
        image = Path(tmp) / "page"
        for number in range(1, count + 1):
            subprocess.run(["pdftoppm", "-f", str(number), "-l", str(number), "-singlefile",
                            "-scale-to", "2400", "-gray", "-png", str(source), str(image)],
                           capture_output=True, check=True, timeout=120)
            result = subprocess.run(["tesseract", str(image.with_suffix(".png")), "stdout", "-l", "por"],
                                    capture_output=True, check=True, timeout=120,
                                    env={**os.environ, "OMP_THREAD_LIMIT": "1"})
            pages.append(result.stdout.decode("utf-8"))
    return pages
