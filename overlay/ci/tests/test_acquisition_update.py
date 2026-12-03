import hashlib
import json
import sqlite3
import zlib

import pytest

from overlay.ingest import update


def municipal(tmp_path, doc, status, body):
    root = tmp_path / "city"
    (root / "acquisition").mkdir(parents=True)
    inventory = root / "inventory.jsonl"
    inventory.write_text(json.dumps(doc) + "\n")
    with sqlite3.connect(root / "acquisition/state.sqlite") as db:
        db.executescript("CREATE TABLE snapshot(digest TEXT); CREATE TABLE acts(id TEXT,item TEXT,status TEXT,body BLOB,error TEXT)")
        db.execute("INSERT INTO snapshot VALUES(?)", (hashlib.sha256(inventory.read_bytes()).hexdigest(),))
        db.execute("INSERT INTO acts VALUES(?,?,?,?,?)", (doc["id"], json.dumps(doc), status, body, None))
    return root


def test_municipal_checkpoint_keeps_pending_metadata_and_rejects_wrong_inventory(tmp_path):
    doc = {"id": "law", "availability": "metadata_only"}
    root = municipal(tmp_path, doc, "pending", None)
    emitted = list(update.municipal_rows(root))
    assert emitted == [dict(doc, acquisition_status="pending")]
    (root / "inventory.jsonl").write_text("{}\n")
    with pytest.raises(ValueError, match="digest"):
        list(update.municipal_rows(root))


def test_municipal_checkpoint_rejects_wrong_completed_identity(tmp_path):
    root = municipal(tmp_path, {"id": "law"}, "full_text", zlib.compress(b'{"id":"other"}'))
    with pytest.raises(ValueError, match="identity"):
        list(update.municipal_rows(root))


def test_facsimile_needs_matching_publisher_bytes(tmp_path):
    import gzip
    raw = b"%PDF-original"
    url = "https://www.saopaulo.sp.leg.br/file.pdf"
    catalogue = "https://www.saopaulo.sp.leg.br/catalogue"
    def cache(url, data):
        key = hashlib.sha256(url.encode()).hexdigest()
        path = tmp_path / "captures" / key[:2] / (key + ".gz")
        path.parent.mkdir(parents=True)
        path.write_bytes(gzip.compress(data))
        return path
    compressed = cache(url, raw)
    cache(catalogue, b"catalogue")
    receipt = {"id": "law", "media_type": "application/pdf", "pages": 1,
               "source_url": url, "catalogue_url": catalogue,
               "catalogue_sha256": hashlib.sha256(b"catalogue").hexdigest(),
               "sha256": hashlib.sha256(raw).hexdigest(),
               "capture_path": str(compressed.relative_to(tmp_path))}
    update.verify_facsimile(tmp_path, receipt, "law")
    compressed.write_bytes(gzip.compress(b"different"))
    with pytest.raises(ValueError, match="digest"):
        update.verify_facsimile(tmp_path, receipt, "law")
