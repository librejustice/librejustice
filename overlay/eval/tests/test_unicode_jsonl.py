import json

from overlay.eval.runner import _read_store
from overlay.ingest.core.store import JsonlStore


def test_jsonl_keeps_unicode_line_separators_inside_a_statutory_string(tmp_path, monkeypatch):
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(tmp_path))
    doc = {"id": "act", "text": "Art. 1º\u2028Caput\u2029Inciso\u0085Fim"}
    (tmp_path / "federal.jsonl").write_text(json.dumps(doc, ensure_ascii=False) + "\n")
    assert _read_store() == {"act": doc}
    assert JsonlStore("federal", tmp_path).records() == [doc]
