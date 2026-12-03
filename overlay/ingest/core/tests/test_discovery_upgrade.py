from overlay.ingest.core.store import JsonlStore


def test_verified_discovery_alias_replaces_matching_metadata_and_replays(tmp_path):
    store = JsonlStore("federal", tmp_path)
    old = {"id": "old", "availability": "metadata_only", "source_url": "archive", "capture": {"sha256": "a"}}
    store.upsert(old)
    alias = {"id": "old", "source_url": "archive", "capture": {"sha256": "a", "retrieved_at": "t1"}, "identity_lookup": {"sha256": "b"}}
    new = {"id": "canonical", "availability": "full_text", "discovery": alias}
    assert store.upsert(new) == "updated"
    assert store.ids() == ["canonical"]
    assert store.upsert({**new, "discovery": {**alias, "capture": {"sha256": "a", "retrieved_at": "t2"}}}) == "duplicate"


def test_discovery_alias_cannot_replace_a_different_capture(tmp_path):
    store = JsonlStore("federal", tmp_path)
    store.upsert({"id": "old", "availability": "metadata_only", "source_url": "archive", "capture": {"sha256": "a"}})
    store.upsert({"id": "new", "availability": "full_text", "discovery": {"id": "old", "source_url": "archive", "capture": {"sha256": "other"}, "identity_lookup": {"sha256": "b"}}})
    assert set(store.ids()) == {"old", "new"}
