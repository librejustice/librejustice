"""Archive embedded source pages and transcribe them without losing the original."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import gzip
import hashlib
import json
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
    return list(dict.fromkeys(urljoin(source, link) for link in page.attachments))


def asset(root, url, fetch=fetch_bytes, transcribe=extract):
    key = hashlib.sha256(url.encode()).hexdigest()
    cache = root / "assets" / key[:2] / (key + ".gz")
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
        text, method = transcribe(raw)
        return url, digest, method, text, None
    except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
        return url, digest, None, None, str(exc)


def process(root, workers=2, follow=False):
    db = sqlite3.connect(database_path(root), timeout=60)
    db.executescript("""
        CREATE TABLE IF NOT EXISTS asset_scan(id TEXT PRIMARY KEY, sha TEXT);
        CREATE TABLE IF NOT EXISTS referenced_assets(id TEXT, url TEXT, position INTEGER,
            PRIMARY KEY(id,url));
        CREATE TABLE IF NOT EXISTS assets(url TEXT PRIMARY KEY, sha TEXT, method TEXT, text TEXT, error TEXT);
    """)
    with ThreadPoolExecutor(max_workers=workers) as pool:
        while True:
            rows = db.execute("""SELECT a.id,a.sha,a.url FROM acts a LEFT JOIN asset_scan s ON s.id=a.id
                WHERE a.state='captured' AND (s.sha IS NULL OR s.sha!=a.sha) ORDER BY a.rowid LIMIT 256""").fetchall()
            with db:
                for id_, sha, source in rows:
                    with gzip.open(root / "blobs" / sha[:2] / (sha + ".gz")) as f:
                        urls = asset_urls(f.read(), source)
                    db.execute("DELETE FROM referenced_assets WHERE id=?", (id_,))
                    db.executemany("INSERT INTO referenced_assets VALUES(?,?,?)",
                                   [(id_, url, i) for i, url in enumerate(urls)])
                    db.execute("INSERT OR REPLACE INTO asset_scan VALUES(?,?)", (id_, sha))
            todo = [row[0] for row in db.execute("""SELECT DISTINCT r.url FROM referenced_assets r
                LEFT JOIN assets a ON a.url=r.url WHERE a.url IS NULL LIMIT ?""", (workers * 2,))]
            for result in pool.map(lambda url: asset(root, url), todo):
                with db:
                    db.execute("INSERT OR REPLACE INTO assets VALUES(?,?,?,?,?)", result)
            if not rows and not todo:
                unfinished = db.execute("SELECT 1 FROM acts WHERE state='pending' LIMIT 1").fetchone()
                if not follow or not unfinished:
                    break
                time.sleep(5)


def attachments(db, id_):
    rows = db.execute("""SELECT r.url,a.sha,a.method,a.text,a.error FROM referenced_assets r
        LEFT JOIN assets a ON a.url=r.url WHERE id=? ORDER BY r.position""", (id_,)).fetchall()
    if not rows or any(not row[3] for row in rows):
        return None, []
    evidence = [{"url": url, "sha256": sha, "method": method} for url, sha, method, _, _ in rows]
    return "\n\n".join(row[3] for row in rows), evidence


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("--workers", type=int, default=2, choices=range(1, 9))
    cli.add_argument("--follow", action="store_true")
    args = cli.parse_args()
    process(args.directory, args.workers, args.follow)
