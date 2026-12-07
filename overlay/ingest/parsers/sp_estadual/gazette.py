"""Capture official gazette pages and recover only individually delimited acts."""
import argparse
import http.client
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

from .acquire import TRANSIENT_ERROR, database_path
from .normalize import fold
from .gazette_pages import get_publications


GAZETTE_REVISION = 4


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


def extract_from_gazette(raw, record):
    with tempfile.NamedTemporaryFile(suffix=".pdf") as pdf:
        pdf.write(raw)
        pdf.flush()
        images = subprocess.run(["pdfimages", "-list", pdf.name], capture_output=True, timeout=90)
        # Old papers have a full-page facsimile and an unreliable hidden OCR layer.
        if images.returncode or any(line.split()[2:3] == [b"image"] for line in images.stdout.splitlines()[2:]):
            return None
        for order in ([], ["-raw"]):
            result = subprocess.run(["pdftotext", *order, pdf.name, "-"], capture_output=True, timeout=90)
            if not result.returncode and (excerpt := decision_segment(result.stdout.decode(), record)):
                return excerpt
    return None


def recover(root, follow=False, act_id=None):
    db = sqlite3.connect(database_path(root), timeout=60)
    db.execute("""CREATE TABLE IF NOT EXISTS gazette_records(
        id TEXT PRIMARY KEY, viewer_url TEXT, url TEXT, sha TEXT, fetched TEXT, excerpt TEXT, status TEXT)""")
    db.execute("CREATE TABLE IF NOT EXISTS gazette_revision(id TEXT PRIMARY KEY, revision INTEGER)")
    db.execute("CREATE TABLE IF NOT EXISTS gazette_candidates(id TEXT PRIMARY KEY, sources TEXT)")
    db.execute("CREATE TABLE IF NOT EXISTS gazette_retries(id TEXT PRIMARY KEY, attempts INTEGER, retry_at INTEGER)")
    while True:
        rows = db.execute("""SELECT a.id,a.listing,g.sha,g.url,g.fetched FROM acts a LEFT JOIN gazette_records g ON g.id=a.id
            LEFT JOIN gazette_revision v ON v.id=a.id
            LEFT JOIN gazette_retries t ON t.id=a.id
            WHERE (? IS NULL OR a.id=?) AND ((a.state IN ('no_link','unavailable') AND (g.id IS NULL OR t.retry_at<=unixepoch() OR
                  (g.status IN ('gazette_page_only','gazette_page_has_no_pdf') AND coalesce(v.revision,0)<?)))
               OR (g.status='verified_segment' AND a.state='captured' AND a.sha=g.sha AND coalesce(v.revision,0)<?))
            ORDER BY a.rowid LIMIT 64""", (act_id, act_id, GAZETTE_REVISION, GAZETTE_REVISION)).fetchall()
        for id_, listing, previous_sha, previous_url, previous_date in rows:
            record = json.loads(listing)
            viewer = record.get("urlPublicacaoDO") or ""
            if urlsplit(viewer).hostname != "dobuscadireta.imprensaoficial.com.br":
                continue_row = (id_, viewer, None, None, None, None, "no_legacy_publication")
                with db:
                    db.execute("INSERT OR REPLACE INTO gazette_records VALUES(?,?,?,?,?,?,?)", continue_row)
                continue
            source = {"sha": previous_sha, "pdf_url": previous_url, "fetched": previous_date}
            candidates, excerpt = [], None
            try:
                pages = get_publications(root, viewer)
                candidates = [item for item, _ in pages]
                matches = [(item, text) for item, raw in pages if (text := extract_from_gazette(raw, record))]
                if len(matches) == 1:
                    source, excerpt = matches[0]
                    status = "verified_segment"
                elif len(pages) == 1:
                    source = pages[0][0]
                    status = "gazette_page_only"
                else:
                    status = "gazette_page_candidates"
            except (OSError, ValueError, http.client.HTTPException, subprocess.TimeoutExpired) as exc:
                status = str(exc)
            with db:
                if TRANSIENT_ERROR.search(status):
                    db.execute("""INSERT INTO gazette_retries VALUES(?,1,unixepoch()+60)
                        ON CONFLICT(id) DO UPDATE SET attempts=attempts+1,
                            retry_at=unixepoch()+min(86400,60*(1<<min(attempts,11)))""", (id_,))
                else:
                    db.execute("DELETE FROM gazette_retries WHERE id=?", (id_,))
                if len(candidates) > 1:
                    db.execute("INSERT OR REPLACE INTO gazette_candidates VALUES(?,?)", (id_, json.dumps(candidates)))
                db.execute("INSERT OR REPLACE INTO gazette_records VALUES(?,?,?,?,?,?,?)",
                           (id_, viewer, source.get("pdf_url"), source.get("sha"), source.get("fetched"), excerpt, status))
                db.execute("INSERT OR REPLACE INTO gazette_revision VALUES(?,?)", (id_, GAZETTE_REVISION))
                if previous_sha and not excerpt:
                    db.execute("""UPDATE acts SET state='unavailable',url=NULL,sha=NULL,fetched=NULL
                                  WHERE id=? AND sha=? AND state='captured'""", (id_, previous_sha))
                if excerpt:
                    db.execute("""UPDATE acts SET state='captured',url=?,sha=?,fetched=?,error=NULL
                                  WHERE id=? AND (state IN ('no_link','unavailable') OR sha=?)""",
                               (source["pdf_url"], source["sha"], source["fetched"], id_, previous_sha))
        if not rows:
            if not follow:
                break
            time.sleep(15)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("--follow", action="store_true")
    cli.add_argument("--act-id", help="Process one official idNorma")
    args = cli.parse_args()
    recover(args.directory, args.follow, args.act_id)
