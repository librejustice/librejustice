import json

from overlay.loader import answer, export_corpus
from overlay.loader.corpus import OVERLAY


def test_export_prepares_reusable_full_text_snapshot(tmp_path, monkeypatch):
    store = tmp_path / "store"
    state = tmp_path / "state"
    store.mkdir()
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(state))
    record = json.loads(
        (OVERLAY / "fixtures/raw/fixture_stub/sample.json").read_text()
    )["records"][0]
    file = store / "stub.jsonl"
    file.write_text(json.dumps(record) + "\n")
    export_corpus(store, state)
    snapshots = list((state / "ingest").glob("*.sqlite"))
    assert len(snapshots) == 1
    published = snapshots[0].stat()
    assert answer("Qual a lei 100?", store_dir=store)["citations"] == [record["id"]]
    assert snapshots[0].stat().st_mtime_ns == published.st_mtime_ns

    # An atomic ingest replacement with the same id must invalidate the previous snapshot.
    update = store / "update"
    update.write_text(
        json.dumps(
            {**record, "availability": "metadata_only", "articles": [], "text": ""}
        )
        + "\n"
    )
    update.replace(file)
    assert answer("Qual a lei 100?", store_dir=store)["citations"] == []
