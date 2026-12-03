"""Archive embedded source pages and transcribe them without losing the original."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import gzip
import hashlib
from datetime import datetime, timezone
import http.client
from pathlib import Path
import sqlite3
import subprocess
import time
from urllib.parse import urljoin, urlsplit

from .acquire import atomic_gzip, database_path, fetch_bytes
from .normalize import ActBody
from .transcribe import extract


def asset_urls(raw, source):
    if raw.startswith(b"%PDF-"):
        return []
    page = ActBody()
    page.feed(raw.decode("utf-8", "replace"))
    return [urljoin(source, link) for link in page.attachments]


def asset_path(url):
    key = hashlib.sha256(url.encode()).hexdigest()
    return Path("assets") / key[:2] / (key + ".gz")


def media_type(raw):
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
        return url, digest, media_type(raw), stamp, None
    except (OSError, ValueError, http.client.HTTPException) as exc:
        return url, None, None, None, str(exc)


def asset(root, url, fetch=fetch_bytes, transcribe=extract):
    _, digest, _, _, error = capture(root, url, fetch)
    if error:
        return url, None, None, None, error
    try:
        with gzip.open(root / asset_path(url)) as raw:
            text, method = transcribe(raw.read())
        return url, digest, method, text, None
    except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
        return url, digest, None, None, str(exc)


def schema(db):
    db.executescript("""
        CREATE TABLE IF NOT EXISTS ordered_asset_scan(id TEXT PRIMARY KEY, sha TEXT);
        CREATE TABLE IF NOT EXISTS source_assets(id TEXT, position INTEGER, url TEXT,
            PRIMARY KEY(id,position));
        CREATE INDEX IF NOT EXISTS source_asset_url ON source_assets(url);
        CREATE TABLE IF NOT EXISTS archives(url TEXT PRIMARY KEY, sha TEXT, mime TEXT, fetched TEXT, error TEXT);
        CREATE TABLE IF NOT EXISTS assets(url TEXT PRIMARY KEY, sha TEXT, method TEXT, text TEXT, error TEXT);
    """)


def discover_assets(db, root):
    rows = db.execute("""SELECT a.id,a.sha,a.url FROM acts a LEFT JOIN ordered_asset_scan s ON s.id=a.id
        WHERE a.state='captured' AND (s.sha IS NULL OR s.sha!=a.sha) ORDER BY a.rowid LIMIT 128""").fetchall()
    for id_, sha, source in rows:
        with gzip.open(root / "blobs" / sha[:2] / (sha + ".gz")) as f:
            urls = asset_urls(f.read(), source)
        with db:
            db.execute("DELETE FROM source_assets WHERE id=?", (id_,))
            db.executemany("INSERT INTO source_assets VALUES(?,?,?)",
                           [(id_, i, url) for i, url in enumerate(urls)])
            db.execute("INSERT OR REPLACE INTO ordered_asset_scan VALUES(?,?)", (id_, sha))
    return len(rows)


def process(root, workers=2, follow=False, stage="all"):
    db = sqlite3.connect(database_path(root), timeout=60)
    schema(db)
    with ThreadPoolExecutor(max_workers=workers) as pool:
        while True:
            active = 0
            if stage in ("all", "archive"):
                active += discover_assets(db, root)
                urls = [row[0] for row in db.execute("""SELECT DISTINCT r.url FROM source_assets r
                    LEFT JOIN archives a ON a.url=r.url WHERE a.url IS NULL LIMIT ?""", (workers * 4,))]
                for result in pool.map(lambda url: capture(root, url), urls):
                    with db:
                        db.execute("INSERT OR REPLACE INTO archives VALUES(?,?,?,?,?)", result)
                active += len(urls)
            if stage in ("all", "transcribe"):
                urls = [row[0] for row in db.execute("""SELECT r.url FROM archives r
                    LEFT JOIN assets a ON a.url=r.url WHERE r.sha IS NOT NULL AND a.url IS NULL LIMIT ?""",
                    (workers * 2,))]
                for result in pool.map(lambda url: asset(root, url), urls):
                    with db:
                        db.execute("INSERT OR REPLACE INTO assets VALUES(?,?,?,?,?)", result)
                active += len(urls)
            if not active:
                if not follow:
                    break
                time.sleep(5)


def attachments(db, id_):
    rows = db.execute("""SELECT r.position,r.url,c.sha,c.mime,c.fetched,c.error,a.method,a.text,a.error
        FROM source_assets r LEFT JOIN archives c ON c.url=r.url LEFT JOIN assets a ON a.url=r.url
        WHERE r.id=? ORDER BY r.position""", (id_,)).fetchall()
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
    cli.add_argument("--stage", choices=["all", "archive", "transcribe"], default="all")
    cli.add_argument("--follow", action="store_true")
    args = cli.parse_args()
    process(args.directory, args.workers, args.follow, args.stage)
