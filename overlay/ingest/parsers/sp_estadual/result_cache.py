"""Memoize deterministic extraction only when evidence and reader versions agree."""
from functools import lru_cache
import gzip
import hashlib
import importlib.metadata
import json
import os
from pathlib import Path
import shutil
import subprocess

from .acquire import atomic_gzip


@lru_cache(maxsize=1)
def reader_version():
    code = Path(__file__).parent
    digest = hashlib.sha256()
    for name in ("normalize.py", "alesp.py", "acquire.py", "assets.py", "transcribe.py",
                 "office.py", "gazette.py", "budget_grid.py", "budget-glyphs.json", "assembly_titles.py", "result_cache.py"):
        path = code / name
        if path.exists():
            digest.update(name.encode())
            digest.update(path.read_bytes())
    for cmd in ("pdftotext", "pdfimages", "pdftoppm", "tesseract"):
        exe = shutil.which(cmd)
        if exe:
            result = subprocess.run([exe, "--version" if cmd == "tesseract" else "-v"],
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=10)
            digest.update(result.stdout)
    try:
        digest.update(importlib.metadata.version("pypdf").encode())
    except importlib.metadata.PackageNotFoundError:
        pass
    for root in (os.getenv("TESSDATA_PREFIX"), "/usr/share/tesseract-ocr/5/tessdata"):
        if root and (path := Path(root) / "por.traineddata").is_file():
            digest.update(path.read_bytes())
            break
    return digest.hexdigest()


def cache_path(doc, url, original, stamp, annexes, transcript, catalog_number=None):
    directory = os.getenv("JL_ALESP_NORMALIZATION_CACHE")
    if not directory:
        return None
    material = [reader_version(), catalog_number, doc, url, original, stamp, annexes,
                hashlib.sha256((transcript or "").encode()).hexdigest()]
    key = hashlib.sha256(json.dumps(material, sort_keys=True, ensure_ascii=False,
                                    separators=(",", ":")).encode()).hexdigest()
    return Path(directory) / key[:2] / (key + ".json.gz")


def read(path):
    if path and path.is_file():
        try:
            with gzip.open(path) as raw:
                result, state = json.load(raw)
            if isinstance(result, dict) and isinstance(state, str):
                return result, state
        except (OSError, EOFError, ValueError):
            pass
    return None


def store(path, result, state):
    if path and state != "pdf_awaiting_transcription" and "unavailable" not in state and "timed out" not in state:
        atomic_gzip(path, json.dumps([result, state], ensure_ascii=False, separators=(",", ":")).encode())
    return result, state
