"""Compare original full captures with the export, native BM25 index and HTTP reader."""

import csv
import hashlib
import json
import re
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import time
from collections import Counter
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import Request, urlopen


def sha(value):
    return hashlib.sha256(value.encode()).hexdigest()


def native_hash(value):
    # Mirrors lj_core::normalizer::normalize_chars at the repository write boundary.
    value = value.translate({0: None, 0x85: "…", 0x2028: "\n", 0x2029: "\n"})
    value = re.sub(r"[ \t\xa0\u202f]+", " ", value)
    lines = "\n".join(line.strip() for line in value.split("\n"))
    return sha(re.sub(r"\n{3,}", "\n\n", lines).strip())


def check_inputs(conn, state, paths):
    conn.execute(
        "CREATE TABLE expected(uid, pos, day, digest, PRIMARY KEY(uid,pos,day))"
    )
    conn.execute("CREATE TABLE bodies(uid PRIMARY KEY, digest, source, day, term)")
    for path in paths:
        with open(path, encoding="utf8") as lines:
            for raw in lines:
                doc = json.loads(raw)
                if doc.get("availability") == "metadata_only":
                    continue
                uid = doc["id"]
                native = json.loads(
                    (state / "ingest/corpus" / (sha(uid) + ".json")).read_bytes()
                )
                if uid != native["text_uid"] or doc["title"] != native["title"]:
                    raise ValueError(f"wrong native document for {uid}")
                body = native["articles"][-1]
                exact = (
                    body["texte"] if "texte" in body else body["versions"][0]["texte"]
                )
                if exact != doc["text"]:
                    raise ValueError(f"incomplete source body for {uid}")
                # Check structured source provisions independently of the exporter.
                # Legacy strings can share an unnumbered body in the wire format.
                if doc["articles"] and all(
                    isinstance(a, dict) for a in doc["articles"]
                ):
                    source_articles = doc["articles"]
                    for original, article in zip(
                        source_articles, native["articles"][:-1], strict=True
                    ):
                        original_versions = original.get("versions") or [
                            {"text": original["text"]}
                        ]
                        exported_versions = article.get("versions") or [
                            {"texte": article["texte"]}
                        ]
                        if original["number"] != article["num"] or any(
                            old["text"] != new["texte"]
                            for old, new in zip(
                                original_versions, exported_versions, strict=True
                            )
                        ):
                            raise ValueError(
                                f"source article changed during export: {uid}"
                            )
                day = doc["fetched_at"][:10]
                term = re.search(r"[^\W\d_]{5,}", exact)
                conn.execute(
                    "INSERT OR IGNORE INTO bodies VALUES(?,?,?,?,?)",
                    (
                        uid,
                        native_hash(exact),
                        doc["source_id"],
                        day,
                        term[0] if term else "",
                    ),
                )
                for pos, article in enumerate(native["articles"]):
                    versions = article.get("versions") or [
                        {"texte": article["texte"], "date_debut": day}
                    ]
                    for v in versions:
                        conn.execute(
                            "INSERT OR IGNORE INTO expected VALUES(?,?,?,?)",
                            (
                                uid,
                                pos,
                                v["date_debut"] or "0001-01-01",
                                native_hash(v["texte"]),
                            ),
                        )
    conn.commit()


def verify_lexical(conn, psql):
    """Look up a word from every original body in the native text index."""
    for (term,) in conn.execute("SELECT DISTINCT term FROM bodies"):
        if not term:
            raise ValueError("no indexable source term")
        # SQL literal constructed from UTF-8 hex, including for non-ASCII terms.
        encoded = term.encode().hex()
        query = f"""SELECT text_uid FROM legal_article
                    WHERE texte @@@ convert_from(decode('{encoded}','hex'),'UTF8')
                    AND searchable AND num_key IN ('body','jl-source-body')"""
        hits = subprocess.check_output(psql, input=query, text=True).splitlines()
        conn.execute("CREATE TEMP TABLE IF NOT EXISTS hits(uid PRIMARY KEY)")
        conn.execute("DELETE FROM hits")
        conn.executemany(
            "INSERT OR IGNORE INTO hits VALUES(?)", ((uid,) for uid in hits)
        )
        missing = conn.execute(
            "SELECT uid FROM bodies WHERE term=? AND uid NOT IN (SELECT uid FROM hits) LIMIT 1",
            (term,),
        ).fetchone()
        if missing:
            raise ValueError(f"native search missed {missing[0]} for {term!r}")


def http_verify():
    token = sys.stdin.readline().strip()

    def get(path):
        for attempt in range(5):
            req = Request(
                "http://localhost:3000" + path,
                headers={"Authorization": "Bearer " + token},
            )
            try:
                with urlopen(req, timeout=90) as res:
                    return json.load(res)
            except HTTPError as error:
                if error.code != 429 or attempt == 4:
                    raise
                time.sleep(int(error.headers.get("Retry-After", "60")))

    counts = Counter()
    searched = set()
    for line in sys.stdin:
        uid, slug, piece, digest, source, day, term = json.loads(line)
        response = get(f"/api/norm/br/{slug}/{piece}?as_of={day}")
        if response["code"] != slug or sha(response.get("text") or "") != digest:
            raise ValueError(f"reader content mismatch for {uid}")
        counts[source] += 1
        if sum(counts.values()) % 250 == 0:
            print(f"Verified {sum(counts.values())} reader bodies", flush=True)
        if source not in searched and term:
            query = urlencode(
                {"query": term, "jurisdiction": "BR", "code": slug, "as_of": day}
            )
            hits = get("/api/search-textes?" + query)["hits"]
            if any(
                f"/norm/br/{slug}/" in hit["url"] and hit["source"] == source
                for hit in hits
            ):
                searched.add(source)
    if set(counts) != searched:
        raise ValueError(f"missing native search results for {set(counts) - searched}")
    print("Verified reader bodies and source-scoped search", dict(counts), flush=True)


def verify(db, api, state, paths):
    psql = [
        "docker",
        "exec",
        "-i",
        db,
        "psql",
        "-XqAt",
        "-U",
        "postgres",
        "-v",
        "ON_ERROR_STOP=1",
    ]

    def sql(query):
        subprocess.run(
            psql, input=query, text=True, check=True, stdout=subprocess.DEVNULL
        )

    with (
        tempfile.TemporaryDirectory() as temp,
        sqlite3.connect(Path(temp) / "audit") as conn,
    ):
        check_inputs(conn, state, paths)
        verify_lexical(conn, psql)
        count = conn.execute("SELECT count(*) FROM expected").fetchone()[0]
        if not count:
            raise ValueError("no full text supplied")
        with (
            tempfile.TemporaryFile(mode="w+") as rows,
            tempfile.TemporaryFile(mode="w+") as jobs,
        ):
            query = """COPY (SELECT text_uid,position,date_debut,encode(sha256(convert_to(texte,'UTF8')),'hex'),
                       slug,num_key,searchable FROM legal_article WHERE id @@@ paradedb.all()) TO STDOUT WITH CSV"""
            subprocess.run(psql, input=query, text=True, stdout=rows, check=True)
            rows.seek(0)
            for uid, pos, day, digest, slug, piece, searchable in csv.reader(rows):
                changed = conn.execute(
                    "DELETE FROM expected WHERE uid=? AND pos=? AND day=? AND digest=?",
                    (uid, int(pos), day, digest),
                ).rowcount
                if changed != 1 or not slug or searchable != "t":
                    raise ValueError(
                        f"native index mismatch: {uid} piece {piece} on {day}"
                    )
                if piece in {"body", "jl-source-body"}:
                    body = conn.execute(
                        "SELECT digest,source,day,term FROM bodies WHERE uid=?", (uid,)
                    ).fetchone()
                    if body and body[0] == digest:
                        jobs.write(json.dumps([uid, slug, piece, *body]) + "\n")
                        conn.execute("DELETE FROM bodies WHERE uid=?", (uid,))
            for table in ("expected", "bodies"):
                missing = conn.execute(f"SELECT uid FROM {table} LIMIT 1").fetchone()
                if missing:
                    raise ValueError(f"missing {table} for {missing[0]}")
            print(f"Verified {count} native BM25 rows against export", flush=True)
            token = "ljk_" + secrets.token_urlsafe(32)
            user = "native-audit-" + secrets.token_hex(12)
            sql(
                f"INSERT INTO users(sub) VALUES('{user}'); INSERT INTO api_keys(key_sha256,user_sub,label,prefix) "
                f"VALUES(decode('{sha(token)}','hex'),'{user}','native import verification','ljk_test');"
            )
            try:
                jobs.seek(0)
                with tempfile.TemporaryFile(mode="w+") as request:
                    request.write(token + "\n")
                    for job in jobs:
                        request.write(job)
                    request.seek(0)
                    subprocess.run(
                        [
                            "docker",
                            "exec",
                            "-i",
                            api,
                            "python",
                            "-c",
                            Path(__file__).read_text(),
                            "--http",
                        ],
                        stdin=request,
                        check=True,
                    )
            finally:
                sql(f"DELETE FROM users WHERE sub='{user}'")


if __name__ == "__main__":
    if sys.argv[1] == "--http":
        http_verify()
    else:
        verify(sys.argv[1], sys.argv[2], Path(sys.argv[3]), sys.argv[4:])
