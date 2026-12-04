"""Join one STJ Diário da Justiça metadata delivery to its matching text archive."""
import argparse
import gzip
import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path


def replay(metadata, archive, url, output=sys.stdout):
    opener = gzip.open if metadata.suffix == ".gz" else open
    with opener(metadata, "rb") as source:
        records = json.load(source)
    rows = {str(row["SeqDocumento"]): row for row in records}
    if len(rows) != len(records):
        raise ValueError("duplicate SeqDocumento in metadata")
    with zipfile.ZipFile(archive) as texts:
        seen = set()
        for member in texts.infolist():
            match = re.fullmatch(r"([0-9]+)\.txt", member.filename)
            if not match or match[1] in seen or match[1] not in rows:
                raise ValueError(f"unexpected text member {member.filename}")
            seen.add(match[1])
            raw = texts.read(member)
            body = raw.decode("utf-8-sig")
            if not body.strip():
                raise ValueError(f"empty text member {member.filename}")
            print(json.dumps(dict(metadata=rows[match[1]], html=body, archive_url=url,
                                  member_sha256=hashlib.sha256(raw).hexdigest()), ensure_ascii=False), file=output)
    print(f"{len(rows)} metadata, {len(seen)} matched texts, "
          f"{len(rows) - len(seen)} without supplied text", file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("metadata", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("archive_url")
    args = parser.parse_args()
    replay(args.metadata, args.archive, args.archive_url)
