"""Archive embedded source pages and transcribe them without losing the original."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import gzip
import hashlib
import json
import re
from datetime import datetime, timezone
import http.client
from pathlib import Path
import sqlite3
import subprocess
import time
from xml.etree.ElementTree import ParseError
from urllib.parse import urljoin, urlsplit

from .acquire import atomic_gzip, database_path, fetch_bytes
from .normalize import ActBody, decode_html
from .office import office_text
from .transcribe import extract, TranscriptionReview


SCAN_REVISION = 6
TRANSCRIPTION_REVISION = 4


def asset_urls(raw, source):
    if raw.startswith(b"%PDF-"):
        return []
    page = ActBody()
    try:
        html = decode_html(raw)
    except UnicodeDecodeError:
        # An undecodable body remains unverified. ASCII links can still be archived.
        html = raw.decode("latin-1")
    page.feed(html)
    return [urljoin(source, link) for link in page.attachments]


def asset_path(url):
    key = hashlib.sha256(url.encode()).hexdigest()
    return Path("assets") / key[:2] / (key + ".gz")


def media_type(raw, url=""):
    path = urlsplit(url).path.lower()
    if raw.startswith(b"PK"):
        for suffix, mime in {".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                             ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                             ".ods": "application/vnd.oasis.opendocument.spreadsheet", ".odt": "application/vnd.oasis.opendocument.text"}.items():
            if path.endswith(suffix):
                return mime
        return "application/zip"
    if path.endswith(".csv") and b"\x00" not in raw[:1024]:
        return "text/csv"
    for prefix, media in [(b"%PDF-", "application/pdf"), (b"\x89PNG", "image/png"),
                          (b"\xff\xd8", "image/jpeg"), (b"GIF8", "image/gif"),
                          (b"II*", "image/tiff"), (b"MM\x00*", "image/tiff"), (b"BM", "image/bmp")]:
        if raw.startswith(prefix):
            return media
    return "application/octet-stream"


def capture(root, url, fetch=fetch_bytes):
    cache = root / asset_path(url)
    digest = None
    try:
        host = urlsplit(url)
        if host.scheme not in ("http", "https") or not (host.hostname or "").endswith(".sp.gov.br"):
            raise ValueError("unverified_attachment_origin")
        if cache.exists():
            with gzip.open(cache) as f:
                raw = f.read()
        else:
            raw = fetch(url)
            atomic_gzip(cache, raw)
        digest = hashlib.sha256(raw).hexdigest()
        stamp = datetime.fromtimestamp(cache.stat().st_mtime, timezone.utc).isoformat()
        return url, digest, media_type(raw, url), stamp, None
    except (OSError, ValueError, http.client.HTTPException) as exc:
        return url, None, None, None, str(exc)


def asset(root, url, fetch=fetch_bytes, transcribe=extract):
    _, digest, _, _, error = capture(root, url, fetch)
    if error:
        return url, None, None, None, error
    try:
        with gzip.open(root / asset_path(url)) as raw:
            payload = raw.read()
            name = urlsplit(url).path
            if re.search(r"\.(?:docx?|xlsx?|xlsm|csv|ods|odt|zip)$", name, re.I):
                text, method = office_text(payload, name)
            else:
                text, method = transcribe(payload)
            if not text.strip():
                raise ValueError("empty_attachment_text")
        return url, digest, method, text, None
    except TranscriptionReview as exc:
        draft = {**exc.draft, "source_sha256": digest, "source_url": url}
        atomic_gzip(root / "reviews" / digest[:2] / (digest + ".json.gz"), json.dumps(draft, ensure_ascii=False).encode())
        return url, digest, None, None, str(exc)
    except (OSError, ValueError, KeyError, IndexError, ParseError, subprocess.TimeoutExpired) as exc:
        return url, digest, None, None, str(exc)


def schema(db):
    db.executescript("""
        CREATE TABLE IF NOT EXISTS ordered_asset_scan(id TEXT PRIMARY KEY, sha TEXT);
        CREATE TABLE IF NOT EXISTS source_assets(id TEXT, position INTEGER, url TEXT,
            PRIMARY KEY(id,position));
        CREATE INDEX IF NOT EXISTS source_asset_url ON source_assets(url);
        CREATE TABLE IF NOT EXISTS archives(url TEXT PRIMARY KEY, sha TEXT, mime TEXT, fetched TEXT, error TEXT);
        CREATE TABLE IF NOT EXISTS assets(url TEXT PRIMARY KEY, sha TEXT, method TEXT, text TEXT, error TEXT);
        CREATE TABLE IF NOT EXISTS asset_retries(url TEXT, stage TEXT, attempts INTEGER, retry_at INTEGER,
            PRIMARY KEY(url, stage));
        CREATE TABLE IF NOT EXISTS asset_scan_revision(id TEXT PRIMARY KEY, revision INTEGER);
        CREATE TABLE IF NOT EXISTS transcription_revision(url TEXT PRIMARY KEY, revision INTEGER);
    """)


def discover_assets(db, root, pool=None):
    rows = db.execute("""SELECT a.id,a.sha,a.url FROM acts a LEFT JOIN ordered_asset_scan s ON s.id=a.id
        LEFT JOIN asset_scan_revision v ON v.id=a.id
        WHERE a.state='captured' AND (s.sha IS NULL OR s.sha!=a.sha OR v.revision IS NULL OR v.revision!=?)
        ORDER BY a.rowid LIMIT 128""", (SCAN_REVISION,)).fetchall()
    def read_source(row):
        id_, sha, source = row
        with gzip.open(root / "blobs" / sha[:2] / (sha + ".gz")) as blob:
            prefix = blob.read(5)
            urls = [] if prefix == b"%PDF-" else asset_urls(prefix + blob.read(), source)
        return id_, sha, urls

    # Do all filesystem reads before acquiring the write lock shared with other workers.
    completed = list(pool.map(read_source, rows) if pool else map(read_source, rows))
    with db:
        for id_, sha, urls in completed:
            db.execute("DELETE FROM source_assets WHERE id=?", (id_,))
            db.executemany("INSERT INTO source_assets VALUES(?,?,?)",
                           [(id_, i, url) for i, url in enumerate(urls)])
            db.execute("INSERT OR REPLACE INTO ordered_asset_scan VALUES(?,?)", (id_, sha))
            db.execute("INSERT OR REPLACE INTO asset_scan_revision VALUES(?,?)", (id_, SCAN_REVISION))
    return len(rows)


def retry_after(db, stage, result):
    url, _, _, _, error = result
    if not error:
        db.execute("DELETE FROM asset_retries WHERE stage=? AND url=?", (stage, url))
        return
    if not re.search(r"timed out|temporar|connection|remote end|HTTP Error (?:429|5\d\d)|reset|incomplete", error, re.I):
        return
    previous = db.execute("SELECT attempts FROM asset_retries WHERE stage=? AND url=?", (stage, url)).fetchone()
    attempts = 1 + (previous[0] if previous else 0)
    delay = min(86400, 30 * 2 ** min(attempts - 1, 12))
    db.execute("INSERT OR REPLACE INTO asset_retries VALUES(?,?,?,?)", (url, stage, attempts, int(time.time()) + delay))


def process(root, workers=2, follow=False, stage="all"):
    db = sqlite3.connect(database_path(root), timeout=60)
    schema(db)
    with db:
        for table, stage_name in (("archives", "archive"), ("assets", "transcribe")):
            errors = db.execute(f"""SELECT a.url,a.error FROM {table} a LEFT JOIN asset_retries t
                    ON a.url=t.url AND t.stage=? WHERE a.error IS NOT NULL AND t.url IS NULL""", (stage_name,)).fetchall()
            for url, error in errors:
                retry_after(db, stage_name, (url, None, None, None, error))
    with ThreadPoolExecutor(max_workers=workers) as pool:
        while True:
            active = 0
            if stage in ("all", "archive", "discover"):
                active += discover_assets(db, root, pool)
            if stage in ("all", "archive", "download"):
                urls = [row[0] for row in db.execute("""SELECT DISTINCT r.url FROM source_assets r
                    LEFT JOIN archives a ON a.url=r.url LEFT JOIN asset_retries t ON t.url=r.url AND t.stage='archive'
                    WHERE a.url IS NULL OR (a.sha IS NULL AND t.retry_at<=unixepoch()) LIMIT ?""", (workers * 4,))]
                for result in pool.map(lambda url: capture(root, url), urls):
                    with db:
                        db.execute("INSERT OR REPLACE INTO archives VALUES(?,?,?,?,?)", result)
                        retry_after(db, "archive", result)
                active += len(urls)
            if stage in ("all", "transcribe"):
                urls = [row[0] for row in db.execute("""SELECT r.url FROM archives r
                    LEFT JOIN assets a ON a.url=r.url LEFT JOIN asset_retries t ON t.url=r.url AND t.stage='transcribe'
                    LEFT JOIN transcription_revision v ON v.url=r.url
                    WHERE r.sha IS NOT NULL AND (a.url IS NULL OR a.sha!=r.sha OR v.revision IS NULL OR v.revision!=? OR
                    (a.error IS NOT NULL AND t.retry_at<=unixepoch())) LIMIT ?""",
                    (TRANSCRIPTION_REVISION, workers * 2))]
                for result in pool.map(lambda url: asset(root, url), urls):
                    with db:
                        db.execute("INSERT OR REPLACE INTO assets VALUES(?,?,?,?,?)", result)
                        retry_after(db, "transcribe", result)
                        db.execute("INSERT OR REPLACE INTO transcription_revision VALUES(?,?)", (result[0], TRANSCRIPTION_REVISION))
                active += len(urls)
            if not active:
                if not follow:
                    break
                time.sleep(5)


def attachments(db, id_):
    has_revision = db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='transcription_revision'").fetchone()
    verified = ("EXISTS (SELECT 1 FROM transcription_revision v WHERE v.url=r.url AND v.revision=?)"
                if has_revision else "0")
    params = (TRANSCRIPTION_REVISION, id_) if has_revision else (id_,)
    rows = db.execute(f"""SELECT r.position,r.url,c.sha,c.mime,c.fetched,c.error,a.method,a.text,a.error
        FROM source_assets r LEFT JOIN archives c ON c.url=r.url LEFT JOIN assets a ON a.url=r.url AND a.sha=c.sha AND {verified}
        WHERE r.id=? ORDER BY r.position""", params).fetchall()
    evidence = []
    for position, url, sha, mime, fetched, fetch_error, method, text, error in rows:
        evidence.append({"sequence": position + 1, "url": url, "media_type": mime, "sha256": sha,
                         "retrieved_at": fetched, "file": str(asset_path(url)) if sha else None,
                         "extraction_method": method,
                         "status": "transcribed" if text else error or fetch_error or ("awaiting_transcription" if sha else "awaiting_download")})
    text = "\n\n".join(row[7] for row in rows) if rows and all(row[7] for row in rows) else None
    return text, evidence


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("--workers", type=int, default=2, choices=range(1, 17))
    cli.add_argument("--stage", choices=["all", "archive", "discover", "download", "transcribe"], default="all")
    cli.add_argument("--follow", action="store_true")
    args = cli.parse_args()
    process(args.directory, args.workers, args.follow, args.stage)
