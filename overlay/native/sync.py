"""Synchronize publisher JSONL into the configured native database from packaged cron."""

import argparse
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

import psycopg

from overlay.native.export import VALIDATOR, native_document
from overlay.native.verify import version_hashes

SETUP = """
INSERT INTO facet_value(uid,facet,label,sort) VALUES('geo:BR','geo','Brasil',0)
ON CONFLICT(uid) DO NOTHING;
CREATE TABLE IF NOT EXISTS jl_native_observation(
    uid text NOT NULL, digest text NOT NULL, observed timestamptz NOT NULL,
    payload jsonb NOT NULL, PRIMARY KEY(uid,digest), UNIQUE(uid,observed));
CREATE TABLE IF NOT EXISTS jl_native_applied(uid text PRIMARY KEY, digest text NOT NULL);
CREATE TABLE IF NOT EXISTS jl_native_handoff(singleton boolean PRIMARY KEY CHECK(singleton), digest text NOT NULL);
"""


def inputs(store):
    return [(p, p.stat()) for p in sorted(store.glob("*.jsonl"))]


def signature(files):
    return [(p, s.st_ino, s.st_size, s.st_mtime_ns, s.st_ctime_ns) for p, s in files]


def fingerprint(files):
    digest = hashlib.sha256()
    for path, _ in files:
        digest.update(path.name.encode() + b"\x00")
        with path.open("rb") as source:
            digest.update(hashlib.file_digest(source, "sha256").digest())
    return digest.hexdigest()


def observe(db, files, store):
    # COPY bypasses a client/server round-trip per capture. No metadata-only
    # inventory row can replace a full observation.
    with db.transaction():
        db.execute(
            "CREATE TEMP TABLE incoming(uid text,digest text,observed timestamptz,payload jsonb) ON COMMIT DROP"
        )
        with db.cursor().copy("COPY incoming FROM STDIN") as stream:
            for path, _ in files:
                with path.open(encoding="utf-8") as lines:
                    for line in lines:
                        record = json.loads(line)
                        if record.get("availability") == "metadata_only":
                            continue
                        VALIDATOR.validate(record)
                        raw = json.dumps(record, ensure_ascii=False, sort_keys=True)
                        digest = hashlib.sha256(raw.encode()).hexdigest()
                        stream.write_row(
                            (record["id"], digest, record["fetched_at"], raw)
                        )
        if signature(inputs(store)) != signature(files):
            raise ValueError("publisher handoff changed during capture")
        # Different payloads claiming the same observation time are ambiguous.
        # The second unique constraint rejects the whole transaction.
        db.execute("""INSERT INTO jl_native_observation SELECT * FROM incoming
                      ON CONFLICT(uid,digest) DO NOTHING""")


def verify_pending(db, corpus):
    db.execute(
        "CREATE TEMP TABLE expected(uid text,pos int,day date,digest text, PRIMARY KEY(uid,pos,day))"
    )
    with db.cursor().copy("COPY expected FROM STDIN") as copy:
        for file in corpus.glob("*.json"):
            for version in version_hashes(json.loads(file.read_bytes())):
                copy.write_row(version)
    mismatch = db.execute("""
        WITH indexed AS (
            SELECT a.text_uid, a.position, a.date_debut, encode(sha256(convert_to(a.texte,'UTF8')),'hex')
            FROM legal_article a JOIN pending p ON p.uid=a.text_uid
            WHERE a.searchable AND a.id @@@ paradedb.all()
        ), missing AS (TABLE expected EXCEPT ALL TABLE indexed),
           extra AS (TABLE indexed EXCEPT ALL TABLE expected)
        SELECT uid FROM missing UNION ALL SELECT text_uid FROM extra LIMIT 1
        """).fetchone()
    if mismatch:
        raise ValueError(f"native rows do not match exported content for {mismatch[0]}")


def synchronize(db, store, state, run=subprocess.run):
    db.execute("SELECT pg_advisory_lock(hashtextextended('overlay.native.sync',0))")
    db.execute(SETUP)
    # Pin one published generation for the duration of this import.
    store = store.resolve(strict=True)
    files = inputs(store)
    if not files:
        raise ValueError("no published JSONL files")
    handoff = fingerprint(files)
    if signature(inputs(store)) != signature(files):
        raise ValueError("publisher handoff changed during fingerprinting")
    previous = db.execute(
        "SELECT digest FROM jl_native_handoff WHERE singleton"
    ).fetchone()
    if previous != (handoff,):
        observe(db, files, store)

    db.execute("""CREATE TEMP TABLE pending AS
        SELECT latest.uid,latest.digest FROM
          (SELECT DISTINCT ON(uid) uid,digest FROM jl_native_observation ORDER BY uid,observed DESC) latest
        LEFT JOIN jl_native_applied a USING(uid)
        LEFT JOIN legal_text t ON t.text_uid=latest.uid
        WHERE a.digest IS DISTINCT FROM latest.digest OR t.text_uid IS NULL""")
    count = db.execute("SELECT count(*) FROM pending").fetchone()[0]
    if count:
        parent = state / "ingest"
        parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=parent) as stage:
            corpus = Path(stage) / "ingest/corpus"
            corpus.mkdir(parents=True)
            with db.transaction(), db.cursor(name="full_captures") as rows:
                rows.itersize = 1
                rows.execute(
                    "SELECT o.payload FROM jl_native_observation o JOIN pending USING(uid,digest)"
                )
                for (record,) in rows:
                    name = hashlib.sha256(record["id"].encode()).hexdigest()
                    (corpus / (name + ".json")).write_text(
                        json.dumps(native_document(record), ensure_ascii=False)
                    )
            env = dict(os.environ, LIBREJUSTICE_STATE_DIR=stage)
            run(["lj-ingest", "load-legal-corpus"], env=env, check=True)
            verify_pending(db, corpus)
            run(["lj-ingest", "precompute"], env=env, check=True)
    with db.transaction():
        db.execute("""INSERT INTO jl_native_applied SELECT * FROM pending ON CONFLICT(uid)
                      DO UPDATE SET digest=EXCLUDED.digest""")
        db.execute(
            """INSERT INTO jl_native_handoff VALUES(true,%s) ON CONFLICT(singleton)
                      DO UPDATE SET digest=EXCLUDED.digest""",
            (handoff,),
        )
    print(f"Native handoff applied {count} documents", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--setup",
        action="store_true",
        help="run native migrations before synchronizing",
    )
    args = parser.parse_args()
    if args.setup:
        subprocess.run(["lj-ingest", "migrate"], check=True)
    with psycopg.connect(os.environ["LIBREJUSTICE_DB_URL"], autocommit=True) as db:
        synchronize(
            db,
            Path(os.environ.get("JL_OVERLAY_STORE_DIR", "/data/store")),
            Path(os.environ.get("LIBREJUSTICE_STATE_DIR", "/var/lib/librejustice")),
        )


if __name__ == "__main__":
    main()
