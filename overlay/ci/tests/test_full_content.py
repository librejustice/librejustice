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
