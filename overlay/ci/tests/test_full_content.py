import hashlib
import io
import json

from overlay.ci.full_content import audit_source


def write_store(path, docs):
    path.mkdir(exist_ok=True)
    (path / "federal.jsonl").write_text("".join(json.dumps(doc) + "\n" for doc in docs))


def check(tmp_path, docs, original_id="law-1"):
    original = dict(docs[0], id=original_id)
    baseline = tmp_path / "baseline"
    write_store(baseline, [original])
    write_store(tmp_path, docs)
    (tmp_path / "reports").mkdir()
    report = dict(source_id="federal", status="ok", inventory_count=len(docs),
                  store_count=len(docs), full_text=len(docs), metadata_only=0, failed=0,
                  invalid=0, missing_core_set=[])
    receipts = tmp_path / "reports/federal-annexes.jsonl"
    receipts.write_text("".join(json.dumps(dict(id=d["id"], publication_sha256=d["capture"]["sha256"],
                                                 status="complete", assets=[], gaps=[])) + "\n" for d in docs))
    report["annex_inventory"] = dict(receipts=receipts.name, sha256=hashlib.sha256(receipts.read_bytes()).hexdigest(),
                                      inspected=len(docs), complete_acts=len(docs), unresolved_acts=0)
    (tmp_path / "reports/federal.json").write_text(json.dumps(report))
    (baseline / "reports").mkdir()
    (baseline / "reports/federal.json").write_text(json.dumps(report))
    gaps = io.StringIO()
    result = audit_source("federal", tmp_path, baseline, gaps)
    return result, gaps.getvalue()


def law():
    return dict(source_id="federal", id="law-1", availability="full_text",
                source_url="https://example.org/law", text="Art. 1º Texto da lei.",
                capture={"role": "original_text", "sha256": hashlib.sha256(b"source").hexdigest()})


def test_verified_text_and_identity_pass(tmp_path):
    result, gaps = check(tmp_path, [law()])
    assert result["complete"] and result["with_text"] == 1 and not gaps


def test_same_count_cannot_hide_swapped_id(tmp_path):
    result, gaps = check(tmp_path, [dict(law(), id="another-law")])
    assert not result["complete"] and "missing_inventory_id" in gaps


def test_false_full_text_label_fails(tmp_path):
    result, gaps = check(tmp_path, [dict(law(), text=" ")])
    assert not result["complete"] and "empty_text" in gaps


def test_corroborated_senate_date_correction_resolves_original_inventory_id(tmp_path):
    old = "urn:lex:br:federal:lei:2000-01-01;42"
    new = "urn:lex:br:federal:lei:2000-01-02;42"
    lookup = {"url": "https://legis.senado.leg.br/dadosabertos/legislacao/lista?numero=42",
              "sha256": hashlib.sha256(b"register").hexdigest()}
    corrected = dict(law(), id=new, discovery={"id": old, "identity_lookup": lookup})
    result, gaps = check(tmp_path, [corrected], original_id=old)
    assert result["complete"] and not gaps


def test_distinct_full_text_coverage_with_duplicate_raw_observations(tmp_path):
    check(tmp_path, [law()])
    for root in (tmp_path, tmp_path / "baseline"):
        path = root / "reports/federal.json"
        report = json.loads(path.read_text())
        report.update(inventory_count=2, duplicate=1)
        path.write_text(json.dumps(report))
    result = audit_source("federal", tmp_path, tmp_path / "baseline", io.StringIO())
    assert result["complete"] and result["inventory"] == 2 and result["distinct"] == 1
    path = tmp_path / "reports/federal.json"
    report.update(inventory_count=3, duplicate=2)
    path.write_text(json.dumps(report))
    assert not audit_source("federal", tmp_path, tmp_path / "baseline", io.StringIO())["complete"]


def test_annex_gate_rejects_removed_receipts_and_forged_publication_identity(tmp_path):
    _, _ = check(tmp_path, [law()])
    receipts = tmp_path / "reports/federal-annexes.jsonl"
    row = json.loads(receipts.read_text())
    row.update(publication_sha256="0" * 64)
    receipts.write_text(json.dumps(row) + "\n")
    result = audit_source("federal", tmp_path, tmp_path / "baseline", io.StringIO())
    assert not result["complete"] and result["gaps"]["invalid_annex_receipt"] == 1
    receipts.unlink()
    result = audit_source("federal", tmp_path, tmp_path / "baseline", io.StringIO())
    assert result["gaps"]["annex_inventory_unverified"] == 1
