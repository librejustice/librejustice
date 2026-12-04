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
    heading = {k: v for k, v in receipt.items() if not k.startswith("catalogue")}
    update.verify_facsimile(tmp_path, dict(heading, identity_method="official_pdf_heading"), "law")
    with pytest.raises(ValueError, match="identity evidence"):
        update.verify_facsimile(tmp_path, heading, "law")
    compressed.write_bytes(gzip.compress(b"different"))
    with pytest.raises(ValueError, match="digest"):
        update.verify_facsimile(tmp_path, receipt, "law")


def test_incomplete_snapshot_retains_prior_complete_pointer_and_census(tmp_path, monkeypatch):
    manifests = tmp_path / "manifests"
    manifests.mkdir()
    monkeypatch.setattr(update, "MANIFESTS", manifests)
    census = tmp_path / "baseline"
    accepted = tmp_path / "accepted"
    for directory in (census, accepted):
        (directory / "reports").mkdir(parents=True)
    for source in update.SOURCES:
        (manifests / f"{source}.yaml").write_text("core_set: []\n")
        doc = dict(id=f"urn:{source}", source_id=source, availability="full_text", text="Art. 1º",
                   source_url="https://example.org/law", capture={"role": "original_text", "sha256": "a" * 64})
        report = dict(source_id=source, status="ok", inventory_count=1)
        for directory in (census, accepted):
            (directory / f"{source}.jsonl").write_text(json.dumps(doc) + "\n")
            if source in {"federal", "cvm"}:
                receipts = directory / "reports" / f"{source}-annexes.jsonl"
                receipts.write_text(json.dumps(dict(id=doc["id"], publication_sha256="a"*64,
                                                      status="complete", assets=[], gaps=[])) + "\n")
                report["annex_inventory"] = dict(receipts=receipts.name, sha256=update.digest(receipts),
                                                  inspected=1, complete_acts=1, unresolved_acts=0)
            (directory / "reports" / f"{source}.json").write_text(json.dumps(report))
    root = tmp_path / "output"
    args = ["snapshot", "--root", str(root), "--baseline", str(census), "--accepted", str(accepted),
            "--city", str(tmp_path / "city"), "--state", str(tmp_path / "state")]
    assert update.main(args) == 0
    original = (root / "complete").resolve()
    municipal = accepted / "sp_municipal.jsonl"
    doc = json.loads(municipal.read_text())
    doc.update(availability="metadata_only", text="summary")
    municipal.write_text(json.dumps(doc) + "\n")
    assert update.main(args) == 1
    assert (root / "complete").resolve() == original
    latest = (root / "latest").resolve()
    assert latest != original
    assert {p.stem for p in latest.glob("*.jsonl")} == set(update.SOURCES)
    assert (latest / "reports/gaps.jsonl").is_file()
    assert json.loads((latest / "sp_municipal.jsonl").read_text())["id"] == doc["id"]
    report = json.loads((latest / "reports/sp_municipal.json").read_text())
    assert report["inventory_count"] == 1 and report["full_text"] == 0
    assert report["metadata_only"] == 1 and report["snapshot_sha256"] == update.digest(latest / "sp_municipal.jsonl")
