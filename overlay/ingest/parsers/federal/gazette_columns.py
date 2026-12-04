"""Extract legal tables printed across repeated gazette columns in reading order."""
import re
import subprocess


def crop(path, first, last, box):
    x, y, w, h = map(str, box)
    data = subprocess.run(["pdftotext", "-layout", "-nodiag", "-r", "72", "-f", str(first),
                           "-l", str(last), "-x", x, "-y", y, "-W", w, "-H", h, str(path), "-"],
                          capture_output=True, timeout=120, check=True).stdout.decode()
    pages = data.split("\f")
    if len(pages) != last-first+2 or pages.pop().strip() or any(not p.strip() for p in pages):
        raise ValueError("incomplete_gazette_column")
    return [p.strip("\n") for p in pages]


def extract(path, region):
    parts = []
    for first, last, boxes in region["spans"]:
        columns = [crop(path, first, last, box) for box in boxes]
        for page in zip(*columns, strict=True):
            parts.extend(page)
    text = "\n\n".join(parts)
    totals = [int(n.replace(".", "")) for n in re.findall(r"(?m)^TOTAL\s*-\s*GERAL[ \t]+([\d.]+)[ \t]*$", text)]
    if len(totals) != region["tables"] or sum(totals) != region["total"] or text.count(region["heading"]) != len(totals):
        raise ValueError("gazette_tables_do_not_reconcile")
    return text
