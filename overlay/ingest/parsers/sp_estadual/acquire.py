"""Resume acquisition of the official ALESP/Baleg inventory and linked source bytes."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import gzip
import http.client
import threading
import email.utils
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import tempfile
import time
from urllib.error import HTTPError
from urllib.parse import quote, urljoin, urlsplit

API = "https://baleg-api-prd.al.sp.gov.br"
MAX_BYTES = 128 * 1024 * 1024


_connections = threading.local()


def http_get(url, redirects=4):
    addr = urlsplit(url)
    official_host = (addr.hostname or "").endswith(".sp.gov.br") or addr.hostname in {
        "dobuscadireta.imprensaoficial.com.br", "www.imprensaoficial.com.br",
    }
    if addr.scheme not in ("http", "https") or not official_host:
        raise ValueError("Source redirect leaves official state domains")
    target = (addr.scheme, addr.netloc)
    pool = getattr(_connections, "pool", None)
    if pool is None:
        pool = _connections.pool = {}
    conn = pool.get(target)
    if conn is None:
        protocol = http.client.HTTPSConnection if addr.scheme == "https" else http.client.HTTPConnection
        conn = pool[target] = protocol(addr.hostname, addr.port, timeout=35)
    path = quote(addr.path or "/", safe="/%:@-._~!$&'()*+,;=")
    if addr.query:
        path += "?" + quote(addr.query, safe="=&/%:+;,@-._~")
    try:
        conn.request("GET", path, headers={"User-Agent": "LibreJustice/1.0 (public legislation archive)",
                                            "Accept-Encoding": "gzip"})
        response = conn.getresponse()
        if response.status in (301, 302, 303, 307, 308) and redirects:
            link = response.headers["Location"]
            response.read()
            return http_get(urljoin(url, link), redirects - 1)
        if response.status != 200:
            raise HTTPError(url, response.status, response.reason, response.headers, None)
        stream = gzip.GzipFile(fileobj=response) if response.headers.get("Content-Encoding") == "gzip" else response
        raw = stream.read(MAX_BYTES + 1)
        if not raw or len(raw) > MAX_BYTES:
            raise ValueError("Empty or oversized source response")
        return raw
    except Exception:
        conn.close()
        pool.pop(target, None)
        raise


def fetch_bytes(url):
    for attempt in range(3):
        try:
            return http_get(url)
        except HTTPError as exc:
            if exc.code not in (429, 500, 502, 503, 504) or attempt == 2:
                raise
            retry = exc.headers.get("Retry-After", "")
            delay = 2 ** attempt
            if retry.isdigit():
                delay = int(retry)
            elif retry:
                try:
                    delay = max(0, email.utils.parsedate_to_datetime(retry).timestamp() - time.time())
                except (TypeError, ValueError):
                    pass
            time.sleep(delay)
        except (OSError, http.client.HTTPException):
            if attempt == 2:
                raise
            time.sleep(2 ** attempt)


def atomic_gzip(path, raw):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        name = tmp.name
        try:
            with gzip.GzipFile(fileobj=tmp, mode="wb", compresslevel=2, mtime=0) as out:
                out.write(raw)
            tmp.flush()
            os.replace(name, path)
        finally:
            Path(name).unlink(missing_ok=True)


def database_path(root):
    return Path(os.environ.get("JL_ALESP_DATABASE", root / "acquisition.sqlite"))


def discover(root, fetch=fetch_bytes):
    root.mkdir(parents=True, exist_ok=True)
    db = sqlite3.connect(database_path(root), timeout=60)
    db.execute("PRAGMA journal_mode=WAL")
    db.execute("""CREATE TABLE IF NOT EXISTS acts(
        id TEXT PRIMARY KEY, listing TEXT NOT NULL, state TEXT DEFAULT 'pending',
        url TEXT, sha TEXT, fetched TEXT, error TEXT)""")
    db.execute("CREATE INDEX IF NOT EXISTS acts_by_state ON acts(state)")
    page = 0
    while True:
        path = root / "listing" / f"{page:04}.json.gz"
        raw = gzip.open(path).read() if path.exists() else fetch(f"{API}/normas?page={page}&size=1000")
        obj = json.loads(raw)
        if obj["number"] != page or not obj["content"]:
            raise ValueError(f"Incomplete official inventory page {page}")
        with db:
            db.executemany("INSERT OR IGNORE INTO acts(id,listing) VALUES(?,?)",
                           [(str(r["idNorma"]), json.dumps(r, ensure_ascii=False)) for r in obj["content"]])
        if not path.exists():
            atomic_gzip(path, raw)
        page += 1
        if page == obj["totalPages"]:
            break
    count = db.execute("SELECT COUNT(*) FROM acts").fetchone()[0]
    if count != obj["totalElements"]:
        raise ValueError(f"Inventory changed while paging: {count} unique IDs vs {obj['totalElements']}")
    return db


def source_urls(record):
    urls = []
    for key in ("urlTextoAtualizado", "urlIntegraAtualizada", "urlIntegraListaPesquisa", "urlIntegraOriginal"):
        url = record.get(key)
        if not url or url in urls:
            continue
        parts = urlsplit(url)
        if parts.scheme in ("http", "https") and parts.hostname and parts.hostname.endswith(".sp.gov.br"):
            urls.append(url)
    return urls


def retrieve(root, row, fetch):
    act_id, listing = row
    record = json.loads(listing)
    urls = source_urls(record)
    tried = set()
    used = ""
    try:
        for detail in (False, True):
            if detail:
                payload = fetch(f"{API}/norma/{act_id}")
                record = json.loads(payload)
                if str(record["idNorma"]) != act_id:
                    raise ValueError("Official detail identifies a different act")
                atomic_gzip(root / "detail" / act_id[-2:] / f"{act_id}.json.gz", payload)
                urls = source_urls(record)
            for used in urls:
                if used in tried:
                    continue
                tried.add(used)
                try:
                    raw = fetch(used)
                except HTTPError as exc:
                    if exc.code in (404, 410):
                        continue
                    raise
                digest = hashlib.sha256(raw).hexdigest()
                path = root / "blobs" / digest[:2] / (digest + ".gz")
                if not path.exists():
                    atomic_gzip(path, raw)
                return ("captured", used, digest, datetime.now(timezone.utc).isoformat(), None, act_id)
        return ("unavailable" if tried else "no_link", used, None, None, None, act_id)
    except (OSError, http.client.HTTPException, ValueError, KeyError) as exc:
        return ("error", used, None, None, str(exc), act_id)


def acquire(root, db, *, workers=6, fetch=fetch_bytes, limit=None):
    count = 0
    with ThreadPoolExecutor(max_workers=workers) as pool:
        while limit is None or count < limit:
            size = workers * 4 if limit is None else min(workers * 4, limit - count)
            # Release the read transaction before concurrent asset writers commit.
            batch = db.execute("SELECT id,listing FROM acts WHERE state='pending' ORDER BY rowid LIMIT ?",
                               (size,)).fetchall()
            if not batch:
                break
            for result in pool.map(lambda row: retrieve(root, row, fetch), batch):
                with db:
                    db.execute("UPDATE acts SET state=?,url=?,sha=?,fetched=?,error=? WHERE id=?", result)
            count += len(batch)
    return dict(db.execute("SELECT state,COUNT(*) FROM acts GROUP BY state"))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("--workers", type=int, choices=range(1, 17), default=6)
    cli.add_argument("--limit", type=int)
    cli.add_argument("--retry-errors", action="store_true")
    cli.add_argument("--follow", action="store_true", help="Keep a restartable worker available after the current queue drains")
    args = cli.parse_args()
    db = discover(args.directory)
    if args.retry_errors:
        with db:
            db.execute("UPDATE acts SET state='pending' WHERE state='error'")
    while True:
        print(acquire(args.directory, db, workers=args.workers, limit=args.limit), flush=True)
        if not args.follow:
            break
        time.sleep(60)


if __name__ == "__main__":
    main()
