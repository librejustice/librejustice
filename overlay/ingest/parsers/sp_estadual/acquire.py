"""Resume acquisition of the official ALESP/Baleg inventory and linked source bytes."""
import argparse
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from datetime import datetime, timezone
import gzip
import http.client
import threading
import email.utils
import hashlib
import json
import os
import re
from pathlib import Path
import sqlite3
import tempfile
import time
from urllib.error import HTTPError
from urllib.parse import quote, urljoin, urlsplit

API = "https://baleg-api-prd.al.sp.gov.br"
MAX_BYTES = 128 * 1024 * 1024
TRANSIENT_ERROR = re.compile(r"timed out|temporar|connection|remote end|HTTP Error (?:429|5\d\d)|reset|incomplete|empty (?:or oversized )?source response", re.I)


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
        if not raw:
            raise ConnectionError("Empty source response")
        if len(raw) > MAX_BYTES:
            raise ValueError("Oversized source response")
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


def linked_ficha(raw):
    match = re.search(rb"""<a\b[^>]*href=["']([^"']+)["'][^>]*>\s*Ficha\s+informativa\s*</a>""",
                      raw[:128_000], re.I)
    if not match:
        return None
    link = match[1].decode("ascii", "ignore")
    return id_match[1] if (id_match := re.search(r"/norma(?:/|/?\?id=)(\d+)(?:$|[?&#])", link)) else None


def dated_alternatives(record, official_urls):
    date = str(record.get("data") or "").replace("/", ".")
    if not re.fullmatch(r"\d{2}\.\d{2}\.\d{4}", date):
        return []
    found = []
    for url in official_urls:
        parts = urlsplit(url)
        if parts.hostname != "www.al.sp.gov.br" or not parts.path.startswith("/repositorio/legislacao/"):
            continue
        parent, _, file = parts.path.rpartition("/")
        if not re.search(r"\d{2}\.\d{2}\.\d{4}\.html$", file):
            continue
        parent = re.sub(r"/\d{4}$", "/" + date[-4:], parent)
        file = re.sub(r"^(?:original-|compilacao-)", "", file)
        file = re.sub(r"\d{2}\.\d{2}\.\d{4}\.html$", date + ".html", file)
        for prefix in ("", "original-", "compilacao-"):
            found.append(parts._replace(path=parent + "/" + prefix + file, query="", fragment="").geturl())
    return list(dict.fromkeys(found))


def retrieve(root, row, fetch):
    act_id, listing = row
    record = json.loads(listing)
    urls = source_urls(record)
    tried = set()
    mismatched = False
    inferred = set()
    used = ""
    try:
        for stage in ("listing", "detail", "alternatives"):
            if stage == "alternatives":
                if not mismatched:
                    break
                urls = dated_alternatives(record, urls)
                inferred.update(urls)
            if stage == "detail":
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
                ficha = linked_ficha(raw) if not raw.startswith(b"%PDF-") else None
                if used in inferred and ficha != act_id:
                    continue
                if ficha and ficha != act_id:
                    mismatched = True
                    rejected = {"url": used, "sha256": digest, "expected_id": act_id, "observed_id": ficha}
                    atomic_gzip(root / "mismatches" / act_id / (digest + ".json.gz"), json.dumps(rejected).encode())
                    continue
                return ("captured", used, digest, datetime.now(timezone.utc).isoformat(), None, act_id)
        return ("unavailable" if tried else "no_link", used, None, None, None, act_id)
    except (OSError, http.client.HTTPException, ValueError, KeyError) as exc:
        return ("error", used, None, None, str(exc), act_id)


def acquire(root, db, *, workers=6, fetch=fetch_bytes, limit=None):
    db.execute("CREATE TABLE IF NOT EXISTS body_retries(id TEXT PRIMARY KEY, attempts INTEGER, retry_at INTEGER)")
    with db:
        prior_errors = db.execute("""SELECT a.id,a.error FROM acts a LEFT JOIN body_retries r ON r.id=a.id
                                     WHERE a.state='error' AND r.id IS NULL""").fetchall()
        db.executemany("INSERT INTO body_retries VALUES(?,0,0)",
                       [(id_,) for id_, error in prior_errors if TRANSIENT_ERROR.search(str(error))])
        db.execute("UPDATE acts SET state='pending' WHERE state='error' AND id IN (SELECT id FROM body_retries WHERE retry_at<=unixepoch())")
    submitted = 0
    cursor = 0
    exhausted = False
    with ThreadPoolExecutor(max_workers=workers) as pool:
        pending = set()
        while True:
            allowance = workers * 2 - len(pending)
            if limit is not None:
                allowance = min(allowance, limit - submitted)
            if not exhausted and allowance:
                rows = db.execute("""SELECT rowid,id,listing FROM acts
                    WHERE state='pending' AND rowid>? ORDER BY rowid LIMIT ?""", (cursor, allowance)).fetchall()
                for cursor, id_, listing in rows:
                    pending.add(pool.submit(retrieve, root, (id_, listing), fetch))
                submitted += len(rows)
                exhausted = len(rows) < allowance
            if not pending:
                break
            ready, pending = wait(pending, return_when=FIRST_COMPLETED)
            with db:
                for future in ready:
                    result = future.result()
                    state, _, _, _, error, id_ = result
                    updated = db.execute("UPDATE acts SET state=?,url=?,sha=?,fetched=?,error=? WHERE id=? AND state='pending'", result)
                    if updated.rowcount:
                        if state == "error" and TRANSIENT_ERROR.search(str(error)):
                            db.execute("""INSERT INTO body_retries VALUES(?,1,unixepoch()+60)
                                ON CONFLICT(id) DO UPDATE SET attempts=attempts+1,
                                    retry_at=unixepoch()+min(86400,60*(1<<min(attempts,11)))""", (id_,))
                        else:
                            db.execute("DELETE FROM body_retries WHERE id=?", (id_,))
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
