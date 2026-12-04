"""Capture official gazette pages and recover only individually delimited acts."""
import argparse
from datetime import datetime, timezone
import gzip
import hashlib
from html.parser import HTMLParser
import http.client
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import urljoin, urlsplit

from .acquire import atomic_gzip, database_path, fetch_bytes
from .normalize import fold


GAZETTE_REVISION = 3


class PublicationPage(HTMLParser):
    def __init__(self):
        super().__init__()
        self.pdf = None

    def handle_starttag(self, tag, attrs):
        if tag == "iframe":
            src = dict(attrs).get("src") or ""
            url = urlsplit(src)
            if url.hostname == "www.imprensaoficial.com.br" and url.path.lower().endswith("/gatewaypdf.aspx"):
                self.pdf = src


def decision_segment(text, record):
    if fold(record.get("tipo", "")) != "decisao da mesa":
        return None
    title = fold(record.get("nomeNorma") or "").replace(".", "")
    id_match = re.search(r"\bn[o°º]?\s*(\d+(?:\s*-\s*[a-z])?)\b", title)
    if not id_match:
        return None
    number = id_match[1].replace(" ", "")
    signature = re.compile(
        r"^\s*\(\s*decis[ãa]o\s+(?:da\s+mesa\s+)?n[.º°o]*\s*"
        + r"\.?".join(re.escape(c) for c in number) + r"\s*/\s*" + record["data"][-4:]
        + r"\s*\)\s*[.;]?\s*$", re.I | re.M
    )
    ends = list(signature.finditer(text))
    if len(ends) != 1:
        return None
    before = text[:ends[0].start()]
    starts = list(re.finditer(r"^\s*Processo\s+(?:RGE?\.?\s+)?(?:n[.º°o]*\s*)?\d[.\d]*(?:[/.-]\d+)?[ \t]*$", before, re.I | re.M))
    previous_end = list(re.finditer(r"^\s*\(\s*decis[ãa]o\s+(?:da mesa\s+)?n[.º°o]*\s*[\d.]+(?:-[a-z])?\s*/\s*\d{2,4}\s*\)\s*[.;]?[ \t]*$", before, re.I | re.M))
    boundary = previous_end[-1].end() if previous_end else 0
    starts = [match for match in starts if match.start() >= boundary]
    if starts:
        section = text[starts[-1].start():ends[0].end()].strip()
    elif previous_end and fold(before[boundary:]).startswith("a mesa da assembleia legislativa"):
        section = text[boundary:ends[0].end()].strip()
    else:
        return None
    collapsed = fold(re.sub(r"(?<=\w)-\s*\n\s*(?=\w)", "", section))
    direct_issuer = re.match(r"^(?:processo rge?\.?\s+n[o.]?\s*[\d.]+(?:\s*/\s*\d+)?\s+)?a mesa da assembleia legislativa", collapsed)
    if not (direct_issuer or "assunto" in collapsed):
        return None
    if not all(t in collapsed for t in ("a mesa", "assembleia", "decide")):
        return None
    if len(re.findall(r"\(\s*decis[ãa]o\b", section, re.I)) != 1:
        return None
    return section


def get_publication(root, url):
    viewer = urlsplit(url)
    if viewer.hostname != "dobuscadireta.imprensaoficial.com.br":
        raise ValueError("unsupported_gazette_viewer")
    url = viewer._replace(scheme="https").geturl()
    key = hashlib.sha256(url.encode()).hexdigest()
    meta = root / "gazette" / key[:2] / (key + ".json.gz")
    if meta.exists():
        with gzip.open(meta) as f:
            source = json.load(f)
        with gzip.open(root / "blobs" / source["sha"][:2] / (source["sha"] + ".gz")) as f:
            raw = f.read()
        return source, raw
    landing = fetch_bytes(url)
    page = PublicationPage()
    page.feed(landing.decode("utf-8", "replace"))
    if not page.pdf:
        raise ValueError("gazette_page_has_no_pdf")
    pdf_url = urljoin(url, page.pdf)
    raw = fetch_bytes(pdf_url)
    if not raw.startswith(b"%PDF-"):
        raise ValueError("gazette_response_is_not_pdf")
    sha = hashlib.sha256(raw).hexdigest()
    atomic_gzip(root / "blobs" / sha[:2] / (sha + ".gz"), raw)
    stamp = datetime.now(timezone.utc).isoformat()
    source = {"viewer_url": url, "pdf_url": pdf_url, "sha": sha, "fetched": stamp,
              "viewer_sha": hashlib.sha256(landing).hexdigest()}
    atomic_gzip(meta.with_suffix(".html.gz"), landing)
    atomic_gzip(meta, json.dumps(source).encode())
    return source, raw


def recover(root, follow=False):
    db = sqlite3.connect(database_path(root), timeout=60)
    db.execute("""CREATE TABLE IF NOT EXISTS gazette_records(
        id TEXT PRIMARY KEY, viewer_url TEXT, url TEXT, sha TEXT, fetched TEXT, excerpt TEXT, status TEXT)""")
    db.execute("CREATE TABLE IF NOT EXISTS gazette_revision(id TEXT PRIMARY KEY, revision INTEGER)")
    while True:
        rows = db.execute("""SELECT a.id,a.listing FROM acts a LEFT JOIN gazette_records g ON g.id=a.id
            LEFT JOIN gazette_revision v ON v.id=a.id
            WHERE a.state IN ('no_link','unavailable') AND (g.id IS NULL OR
                  (g.status='gazette_page_only' AND coalesce(v.revision,0)<?))
            ORDER BY a.rowid LIMIT 64""", (GAZETTE_REVISION,)).fetchall()
        for id_, listing in rows:
            record = json.loads(listing)
            viewer = record.get("urlPublicacaoDO") or ""
            if urlsplit(viewer).hostname != "dobuscadireta.imprensaoficial.com.br":
                continue_row = (id_, viewer, None, None, None, None, "no_legacy_publication")
                with db:
                    db.execute("INSERT OR REPLACE INTO gazette_records VALUES(?,?,?,?,?,?,?)", continue_row)
                continue
            source = {}
            excerpt = None
            try:
                source, raw = get_publication(root, viewer)
                with tempfile.NamedTemporaryFile(suffix=".pdf") as pdf:
                    pdf.write(raw)
                    pdf.flush()
                    # The publisher's raw PDF drawing order can interleave newspaper columns.
                    for order in ([], ["-raw"]):
                        proc = subprocess.run(["pdftotext", *order, pdf.name, "-"], capture_output=True, timeout=90)
                        if proc.returncode == 0:
                            excerpt = decision_segment(proc.stdout.decode(), record)
                        if excerpt:
                            break
                status = "verified_segment" if excerpt else "gazette_page_only"
            except (OSError, ValueError, http.client.HTTPException, subprocess.TimeoutExpired) as exc:
                status = str(exc)
            with db:
                db.execute("INSERT OR REPLACE INTO gazette_records VALUES(?,?,?,?,?,?,?)",
                           (id_, viewer, source.get("pdf_url"), source.get("sha"), source.get("fetched"), excerpt, status))
                db.execute("INSERT OR REPLACE INTO gazette_revision VALUES(?,?)", (id_, GAZETTE_REVISION))
                if excerpt:
                    db.execute("""UPDATE acts SET state='captured',url=?,sha=?,fetched=?,error=NULL
                                  WHERE id=? AND state IN ('no_link','unavailable')""",
                               (source["pdf_url"], source["sha"], source["fetched"], id_))
        if not rows:
            if not follow:
                break
            time.sleep(15)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("--follow", action="store_true")
    args = cli.parse_args()
    recover(args.directory, args.follow)
