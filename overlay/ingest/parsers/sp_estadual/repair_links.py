"""Audit captured reciprocal ficha IDs and replace misdirected links with validated editions."""
import argparse
import gzip
from pathlib import Path
import sqlite3

from .acquire import database_path, fetch_bytes, linked_ficha, retrieve


def audit(root, ids=()):
    db = sqlite3.connect(database_path(root), timeout=60)
    db.execute("CREATE TABLE IF NOT EXISTS link_audit(id TEXT PRIMARY KEY, sha TEXT, status TEXT)")
    cursor = 0
    repaired = 0
    while True:
        params = [cursor]
        selected = ""
        if ids:
            selected = " AND a.id IN (" + ",".join("?" for _ in ids) + ")"
            params.extend(ids)
        rows = db.execute("""SELECT a.rowid,a.id,a.listing,a.sha FROM acts a LEFT JOIN link_audit l ON l.id=a.id
            WHERE a.state='captured' AND a.rowid>? AND (l.sha IS NULL OR l.sha!=a.sha)""" + selected +
            " ORDER BY a.rowid LIMIT 128", params).fetchall()
        if not rows:
            return repaired
        for cursor, id_, listing, sha in rows:
            with gzip.open(root / "blobs" / sha[:2] / (sha + ".gz")) as saved:
                head = saved.read(128_000)
            linked = None if head.startswith(b"%PDF-") else linked_ficha(head)
            state = "matched_or_unmarked"
            replacement = None
            if linked and linked != id_:
                replacement = retrieve(root, (id_, listing), fetch_bytes)
                state = replacement[0]
                repaired += int(state == "captured")
            with db:
                if replacement:
                    db.execute("UPDATE acts SET state=?,url=?,sha=?,fetched=?,error=? WHERE id=? AND sha=?",
                               (*replacement, sha))
                db.execute("INSERT OR REPLACE INTO link_audit VALUES(?,?,?)", (id_, sha, state))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("id", nargs="*")
    args = cli.parse_args()
    print(audit(args.directory, args.id))
