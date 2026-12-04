"""Locate dated act sections and rectifications in the official 1988 bound volume."""
import argparse
from bisect import bisect_right
from collections import defaultdict
from datetime import date
import json
from pathlib import Path
import re
from subprocess import run
from unicodedata import normalize

from .annexes import acquire, blob, digest

URL = "https://bd-rest.camara.leg.br/server/api/core/bitstreams/85d49ab4-b10b-4a76-be27-14df8c1d3777/content"
SHA = "23efe57302dbe76748675a5c76cf50b5a757a92fbfd14eae7ecb28a49df8d9a7"
MONTHS = "janeiro fevereiro marco abril maio junho julho agosto setembro outubro novembro dezembro".split()
HEADING = re.compile(r"^[ \t]*(DECRETO(?:[ -]LEI)?|LEI)[ \t]+N[^\d\n]{0,6}([\d.]+),\s*DE\s+(\d+)[ºo°]?\s+DE\s+([A-ZÇ]+)\s+DE\s+(19\d\d)[ \t]*$", re.M | re.I)


def sections(text):
    mapping = defaultdict(list)
    pages = [m.start() for m in re.finditer("\f", text)]
    heads = list(HEADING.finditer(text))
    for head, following in zip(heads, heads[1:]):
        kind, number, day, month, year = head.groups()
        month = normalize("NFKD", month.lower()).encode("ascii", "ignore").decode()
        if month not in MONTHS:
            continue
        end = following.start()
        index = re.search(r"\f[ \t]*[ÍI]NDICE (?:ALFABÉTICO|CRONOLÓGICO)", text[head.end():end], re.I)
        if index:
            end = head.end() + index.start()
        section = text[head.start():end].strip()
        if len(section) > 40000 or not re.search(r"(?i)\b(?:DECRETA|RETIFICAÇÃO|ART\.\s*1|FAÇO SABER)\b", section):
            continue
        try:
            signed = date(int(year), MONTHS.index(month)+1, int(day))
        except ValueError:
            continue
        identity = (kind.lower().replace("-", ".").replace(" ", "."), number.replace(".", ""), str(signed))
        mapping[identity].append((section, bisect_right(pages, head.start())+1, bisect_right(pages, end-1)+1))
    return mapping


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    directory = args.archive / "official-collection"
    directory.mkdir(parents=True, exist_ok=True)
    pdf = directory / "colleccao_leis_1988_parte2.pdf"
    if not pdf.exists():
        raw, _ = acquire(URL)
        if digest(raw) != SHA:
            raise ValueError("Changed edition of official 1988 collection")
        pdf.write_bytes(raw)
    if digest(pdf.read_bytes()) != SHA:
        raise ValueError("Official collection digest mismatch")
    text = run(["pdftotext", "-layout", str(pdf), "-"], capture_output=True, check=True).stdout.decode()
    mapping = sections(text)
    summaries = []
    unresolved = {r["id"] for r in map(json.loads, (args.store/"reports/federal-annexes.jsonl").open()) if r["gaps"]}
    for doc in map(json.loads, (args.store/"federal.jsonl").open()):
        if doc["id"] not in unresolved:
            continue
        key = (doc["id"].split(":")[4], str(doc["number"]), doc["date"])
        for section, first, last in mapping.get(key, []):
            summaries.append({"id": doc["id"], "source_url": URL, "publication_sha256": SHA,
                              "pdf_pages": [first, last], "heading": section.splitlines()[0].strip(),
                              "gazette_pointers": [s.strip() for s in section.splitlines()
                                                   if re.search(r"\bDOU\b", s, re.I)],
                              "section_transcription": blob(args.archive, section.encode())})
    data = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in summaries).encode()
    target = directory / ("sections-" + digest(data)[:16] + ".jsonl")
    target.write_bytes(data)
    index = directory / "acts"
    index.mkdir(exist_ok=True)
    by_act = defaultdict(list)
    for item in summaries:
        by_act[item["id"]].append(item)
    for identifier, items in by_act.items():
        path = index / (digest(identifier.encode()) + ".json")
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(items, ensure_ascii=False))
        tmp.replace(path)
    print(json.dumps({"sections":len(summaries), "acts":len({r["id"] for r in summaries}), "receipt":str(target)}))


if __name__ == "__main__":
    main()
