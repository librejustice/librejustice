"""Export cumulative normalized JSONL inputs to a new native state directory."""

import argparse
import hashlib
import json
import sqlite3
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory

from overlay.loader.corpus import VALIDATOR, corpus_document


def native_document(record):
    doc = corpus_document(record)
    # Segmentation can omit preambles, signatures, annexes and line breaks.
    # Preserve the undivided observed text as its own addressable piece.
    if record["articles"] and record["text"]:
        body = corpus_document({**record, "articles": []})["articles"][0]
        body["num_key"] = "jl-source-body"
        if any(a.get("num_key", a["num"]) == body["num_key"] for a in doc["articles"]):
            raise ValueError(f"reserved source body key in {record['id']}")
        doc["articles"].append(body)
    return doc


def export(paths, state):
    dest = state / "ingest/corpus"
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists():
        raise ValueError("use an empty state directory for each generation")
    counts = Counter()
    with TemporaryDirectory(dir=dest.parent) as temp:
        staged = Path(temp) / "corpus"
        staged.mkdir()
        with sqlite3.connect(Path(temp) / "seen") as db:
            db.execute("CREATE TABLE seen(id TEXT PRIMARY KEY, digest TEXT)")
            for path in paths:
                with path.open(encoding="utf-8") as rows:
                    for line in rows:
                        record = json.loads(line)
                        availability = record.get("availability", "full_text")
                        counts[record["source_id"], availability] += 1
                        if availability == "metadata_only":
                            continue
                        VALIDATOR.validate(record)
                        uid = record["id"]
                        digest = hashlib.sha256(
                            json.dumps(record, sort_keys=True).encode()
                        ).hexdigest()
                        previous = db.execute(
                            "SELECT digest FROM seen WHERE id=?", (uid,)
                        ).fetchone()
                        if previous:
                            if previous[0] == digest:
                                continue
                            # Different snapshots are both source evidence. Never silently
                            # replace a richer observation with a partial update.
                            raise ValueError(
                                f"conflicting observations require reconciliation: {uid}"
                            )
                        db.execute("INSERT INTO seen VALUES(?,?)", (uid, digest))
                        filename = hashlib.sha256(uid.encode()).hexdigest() + ".json"
                        (staged / filename).write_text(
                            json.dumps(native_document(record), ensure_ascii=False)
                        )
        staged.rename(dest)
    return {"/".join(k): v for k, v in sorted(counts.items())}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("state", type=Path)
    parser.add_argument("inputs", type=Path, nargs="+")
    args = parser.parse_args()
    print(json.dumps(export(args.inputs, args.state)))
