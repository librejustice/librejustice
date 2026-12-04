"""Archive separately published CVM PDF annexes alongside their extracted text."""
import argparse
import hashlib
import json
import subprocess
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit

from . import cvm_sources
from .annexes import annex_links, sha


def collect(inventory, cache, destination):
    destination.mkdir(parents=True, exist_ok=True)
    manifest = destination / "receipts.json"
    existing = {
        (row["uid"], row["url"]): row
        for row in json.loads(manifest.read_text())
    } if manifest.is_file() else {}
    records = []
    with inventory.open() as rows:
        for line in rows:
            doc = json.loads(line)
            parent = doc["source_url"]
            wrapper = cache / ("cvm_" + hashlib.sha256(parent.encode()).hexdigest()[:24] + ".html")
            for url, label in annex_links(wrapper.read_bytes(), parent).items():
                parsed = urlsplit(url)
                if parsed.scheme != "https" or parsed.hostname != "conteudo.cvm.gov.br" or not parsed.path.lower().endswith(".pdf"):
                    continue
                old = existing.get((doc["id"], url))
                if old and old.get("publisher_page_sha256") == sha(wrapper):
                    path = destination / old["filename"]
                    if path.is_file() and sha(path) == old["sha256"] and path.with_suffix(".txt").is_file() and sha(path.with_suffix(".txt")) == old.get("text_sha256"):
                        records.append(old)
                        continue
                raw = cvm_sources.fetch_bytes_with_retry(url)
                if not cvm_sources.is_complete_pdf(raw):
                    raise ValueError(f"Incomplete annex PDF at {url}")
                digest = hashlib.sha256(raw).hexdigest()
                path = destination / (digest + ".pdf")
                with tempfile.TemporaryDirectory(dir=destination) as temp:
                    pdf = Path(temp) / "annex.pdf"
                    pdf.write_bytes(raw)
                    text = Path(temp) / "annex.txt"
                    subprocess.run(["pdftotext", "-layout", str(pdf), str(text)], check=True)
                    extracted = text.read_text()
                    record = dict(uid=doc["id"], url=url, label=label, publisher_page=parent,
                                  publisher_page_sha256=sha(wrapper), sha256=digest, filename=path.name,
                                  bytes=len(raw), capture_time=datetime.now(timezone.utc).isoformat(),
                                  characters=len(extracted.strip()), text_sha256=sha(text))
                    pdf.replace(path)
                    text.replace(path.with_suffix(".txt"))
                records.append(record)
    with tempfile.TemporaryDirectory(dir=destination) as temp:
        staged = Path(temp) / manifest.name
        staged.write_text(json.dumps(records, ensure_ascii=False, indent=2) + "\n")
        staged.replace(manifest)
    return records


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for arg in ("inventory", "cache", "destination"):
        cli.add_argument(arg, type=Path)
    args = cli.parse_args()
    print(f"Archived {len(collect(args.inventory, args.cache, args.destination))} linked annexes")
