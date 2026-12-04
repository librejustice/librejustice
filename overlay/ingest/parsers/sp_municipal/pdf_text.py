"""Extract complete PDF pages, with local Portuguese OCR for scanned publications."""
from functools import lru_cache
import gzip
import hashlib
import io
import os
import re
from pathlib import Path
import shutil
import subprocess
from tempfile import NamedTemporaryFile, TemporaryDirectory

from pypdf import PdfReader


def has_hidden_ocr(data):
    """A nonprinting PDF text layer on a raster scan is itself an OCR transcript."""
    pdf = PdfReader(io.BytesIO(data))
    for page in pdf.pages:
        resources = page.get("/Resources")
        objects = resources.get_object().get("/XObject") if resources else None
        if not objects:
            continue
        if not any(obj.get_object().get("/Subtype") == "/Image"
                   and int(obj.get_object().get("/Width", 0)) >= 800
                   and int(obj.get_object().get("/Height", 0)) >= 800
                   for obj in objects.get_object().values()):
            continue
        contents = page.get_contents()
        if contents is not None and re.search(rb"\b3\s+Tr\b", contents.get_data()):
            return True
    return False


def embedded(data):
    if shutil.which("pdftotext"):
        result = subprocess.run(["pdftotext", "-layout", "-enc", "UTF-8", "-", "-"],
                                input=data, capture_output=True, check=True, timeout=120)
        pages = result.stdout.decode("utf-8").split("\f")
        if pages and not pages[-1].strip():
            pages.pop()
        return pages
    return [p.extract_text(extraction_mode="layout") for p in PdfReader(io.BytesIO(data)).pages]


@lru_cache(maxsize=1)
def _ocr_profile():
    version = subprocess.check_output(["tesseract", "--version"], timeout=10).decode().splitlines()[0]
    return hashlib.sha256(("por-gray-2400-v1:" + version).encode()).hexdigest()[:16]


def cached_scan(data, cache_dir):
    """Read a finished Portuguese transcription without running OCR."""
    digest = hashlib.sha256(data).hexdigest()
    prefix = cache_dir / digest[:2] / digest
    if not prefix.is_dir() or not shutil.which("tesseract"):
        return []
    directory = prefix / _ocr_profile()
    count = len(PdfReader(io.BytesIO(data)).pages)
    try:
        return [gzip.decompress((directory / f"{n:06}.txt.gz").read_bytes()).decode("utf-8")
                for n in range(1, count + 1)]
    except (FileNotFoundError, gzip.BadGzipFile, EOFError, UnicodeDecodeError):
        return []


def scanned(data, cache_dir=None):
    if not shutil.which("pdftoppm") or not shutil.which("tesseract"):
        raise ValueError("scanned original requires pdftoppm and Portuguese tesseract")
    count = len(PdfReader(io.BytesIO(data)).pages)
    if count == 0:
        raise ValueError("PDF has no pages")
    directory = None
    if cache_dir is not None:
        digest = hashlib.sha256(data).hexdigest()
        directory = cache_dir / digest[:2] / digest / _ocr_profile()
        directory.mkdir(parents=True, exist_ok=True)
    pages = []
    with TemporaryDirectory(prefix="jl-municipal-ocr-") as tmp:
        source = Path(tmp) / "source.pdf"
        source.write_bytes(data)
        image = Path(tmp) / "page"
        for number in range(1, count + 1):
            cached = directory / f"{number:06}.txt.gz" if directory else None
            if cached and cached.exists():
                try:
                    pages.append(gzip.decompress(cached.read_bytes()).decode("utf-8"))
                    continue
                except (gzip.BadGzipFile, EOFError, UnicodeDecodeError):
                    pass
            subprocess.run(["pdftoppm", "-f", str(number), "-l", str(number), "-singlefile",
                            "-scale-to", "2400", "-gray", "-png", str(source), str(image)],
                           capture_output=True, check=True, timeout=120)
            result = subprocess.run(["tesseract", str(image.with_suffix(".png")), "stdout", "-l", "por"],
                                    capture_output=True, check=True, timeout=120,
                                    env={**os.environ, "OMP_THREAD_LIMIT": "1"})
            text = result.stdout.decode("utf-8")
            if cached:
                with NamedTemporaryFile(dir=directory, delete=False) as tmp_page:
                    tmp_page.write(gzip.compress(result.stdout, mtime=0))
                Path(tmp_page.name).replace(cached)
            pages.append(text)
    return pages


def scanned_heading(data):
    """Read the first-page title separately when whole-page OCR misses its identifier."""
    with TemporaryDirectory(prefix="jl-municipal-heading-") as tmp:
        source = Path(tmp) / "source.pdf"
        source.write_bytes(data)
        image = Path(tmp) / "heading"
        subprocess.run(["pdftoppm", "-f", "1", "-l", "1", "-singlefile", "-gray", "-scale-to",
                        "3600", "-y", "0", "-H", "900", "-png", str(source), str(image)],
                       capture_output=True, check=True, timeout=120)
        result = subprocess.run(["tesseract", str(image.with_suffix(".png")), "stdout", "-l", "por", "--psm", "6"],
                                capture_output=True, check=True, timeout=120,
                                env={**os.environ, "OMP_THREAD_LIMIT": "1"})
        return result.stdout.decode("utf-8")
