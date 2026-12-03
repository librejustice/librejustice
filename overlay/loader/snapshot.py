"""Atomically publish a validated full-text search database for one store."""

import fcntl
import hashlib
import json
import os
import sqlite3
import tempfile
from contextlib import closing
from pathlib import Path

from overlay.ingest.core.store import resolve_store_dir


def fingerprint(root):
    files = []
    for path in sorted(root.glob("*.jsonl")):
        stat = path.stat()
        files.append(
            (path.name, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns)
        )
    return json.dumps(files)


def open_database(path):
    return sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)


def current(path, signature):
    if not path.exists():
        return False
    with closing(open_database(path)) as db:
        return db.execute("SELECT signature FROM snapshot").fetchone() == (signature,)


def build(db, root, validate, signature):
    db.execute("CREATE TABLE snapshot(signature TEXT)")
    db.execute("INSERT INTO snapshot VALUES (?)", (signature,))
    db.execute(
        "CREATE TABLE docs(id TEXT PRIMARY KEY, jurisdiction TEXT, number TEXT, payload TEXT, kind TEXT)"
    )
    db.execute("CREATE INDEX by_number ON docs(number, jurisdiction)")
    db.execute("CREATE INDEX by_kind ON docs(kind, jurisdiction)")
    db.execute("PRAGMA user_version=2")
    for source in sorted(root.glob("*.jsonl")):
        with source.open(encoding="utf-8") as lines:
            for raw in lines:
                if not raw.strip():
                    continue
                doc = json.loads(raw)
                validate(doc)
                if doc.get("availability") == "metadata_only":
                    db.execute("DELETE FROM docs WHERE id=?", (doc["id"],))
                else:
                    db.execute(
                        "INSERT OR REPLACE INTO docs VALUES(?,?,?,?,?)",
                        (
                            doc["id"],
                            doc["jurisdiction"],
                            doc["number"].replace(".", ""),
                            raw,
                            doc["doc_type"],
                        ),
                    )
    db.execute("CREATE VIRTUAL TABLE terms USING fts5(title, body, number, content='')")
    db.execute("""INSERT INTO terms(rowid,title,body,number)
                  SELECT rowid,json_extract(payload, '$.title'),json_extract(payload, '$.text'),number
                  FROM docs""")
    db.commit()


def snapshot(store_dir, state_dir, validate):
    root = resolve_store_dir(store_dir).resolve()
    state_dir = (
        state_dir
        or os.environ.get("LIBREJUSTICE_STATE_DIR")
        or Path.home() / ".local/share/librejustice"
    )
    directory = Path(state_dir).resolve() / "ingest"
    directory.mkdir(parents=True, exist_ok=True)
    key = hashlib.sha256(str(root).encode()).hexdigest()[:24]
    path = directory / f".jl-search-v1-{key}.sqlite"
    if current(path, fingerprint(root)):
        return path
    with path.with_suffix(".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for _ in range(3):
            signature = fingerprint(root)
            if current(path, signature):
                return path
            with tempfile.TemporaryDirectory(dir=directory) as temp:
                staged = Path(temp) / "snapshot"
                with closing(sqlite3.connect(staged)) as db:
                    build(db, root, validate, signature)
                # Ingest replaces JSONL files atomically. Publish only if the
                # source generation remained unchanged while indexing all files.
                if fingerprint(root) == signature:
                    staged.replace(path)
                    return path
    raise RuntimeError("overlay store changed repeatedly during snapshot creation")


def query(path, words=None, number=None, jurisdiction=None, kind=None):
    params = []
    if words is None or number:
        sql = "SELECT payload FROM docs WHERE 1"
        if number:
            sql += " AND number=?"
            params.append(number)
    else:
        if not words:
            return
        sql = "SELECT payload FROM terms JOIN docs ON docs.rowid=terms.rowid WHERE terms MATCH ?"
        params.append(
            " OR ".join(
                f'"{word}"'
                for word in sorted(words, key=lambda word: (-len(word), word))[:128]
            )
        )
    if jurisdiction is not None:
        sql += " AND jurisdiction=?"
        params.append(jurisdiction)
    with closing(open_database(path)) as db:
        if kind is not None:
            # Older snapshots stored the type only inside the complete JSON body.
            version = db.execute("PRAGMA user_version").fetchone()[0]
            field = "kind" if version >= 2 else "json_extract(payload, '$.doc_type')"
            # A generic request for a lei also covers complementary and organic laws.
            kinds = ("lei", "lei.complementar", "lei_complementar", "lei_organica", "lei.delegada") if kind == "lei" else (kind,)
            sql += f" AND {field} IN ({','.join('?' for _ in kinds)})"
            params.extend(kinds)
        if words is not None and not number:
            sql += " ORDER BY bm25(terms,3,1,12), id LIMIT 64"
        else:
            sql += " ORDER BY id"
        for (payload,) in db.execute(sql, params):
            yield json.loads(payload)
