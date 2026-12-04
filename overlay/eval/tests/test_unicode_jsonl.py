import json

from overlay.eval.runner import _read_store
from overlay.ingest.core.store import JsonlStore


def test_jsonl_keeps_unicode_line_separators_inside_a_statutory_string(tmp_path, monkeypatch):
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(tmp_path))
    doc = {"id": "act", "text": "Art. 1º\u2028Caput\u2029Inciso\u0085Fim"}
    (tmp_path / "federal.jsonl").write_text(json.dumps(doc, ensure_ascii=False) + "\n")
    assert _read_store({"act"}) == {"act": doc}
    assert JsonlStore("federal", tmp_path).records() == [doc]


def test_only_requested_evidence_is_retained_and_unrequested_duplicates_fail(tmp_path, monkeypatch):
    import pytest

    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(tmp_path))
    source = tmp_path / "federal.jsonl"
    source.write_text('{"id":"unused","text":"long"}\n{"id":"cited","text":"body"}\n')
    assert _read_store({"cited", "unknown"}) == {"cited": {"id": "cited", "text": "body"}}
    (tmp_path / "cvm.jsonl").write_text('{"id":"unused","text":"different"}\n')
    with pytest.raises(ValueError, match="Ambiguous duplicate document ID unused"):
        _read_store({"cited"})
