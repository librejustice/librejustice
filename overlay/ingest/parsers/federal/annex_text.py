"""Extract page-labelled text from captured federal annex images and PDFs."""
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory


def run(*command):
    return subprocess.run(command, check=True, timeout=240, capture_output=True).stdout


def ocr(image):
    return run("tesseract", str(image), "stdout", "-l", "por", "--psm", "3").decode().strip()


def extract(data, media):
    with TemporaryDirectory() as directory:
        root = Path(directory)
        source = root / "source"
        source.write_bytes(data)
        if media.startswith("image/"):
            return ocr(source)
        if not data.startswith(b"%PDF-"):
            raise ValueError("unsupported_attachment_format")
        info = run("pdfinfo", str(source)).decode()
        pages = int(re.search(r"^Pages:\s+(\d+)", info, re.M)[1])
        parts = []
        for n in range(1, pages + 1):
            text = run("pdftotext", "-layout", "-f", str(n), "-l", str(n), str(source), "-").decode().strip()
            if len(text) < 30:
                prefix = str(root / f"page-{n}")
                run("pdftoppm", "-f", str(n), "-l", str(n), "-singlefile", "-r", "240", "-png", str(source), prefix)
                text = ocr(Path(prefix + ".png"))
            if not text:
                raise ValueError(f"empty_page_{n}")
            parts.append(f"[Página {n}]\n{text}")
        return "\n\n".join(parts)
