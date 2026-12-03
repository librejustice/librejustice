import json

import pytest

from overlay.loader.corpus import OVERLAY
from overlay.native.export import export


def write(path, records):
    path.write_text("".join(json.dumps(record) + "\n" for record in records))
    return path


def read_export(state):
    return {
        d["text_uid"]: d
        for path in (state / "ingest/corpus").glob("*.json")
        for d in [json.loads(path.read_bytes())]
    }


def test_metadata_promotion_duplicate_and_prose(tmp_path):
    first, promoted = json.loads(
        (OVERLAY / "fixtures/raw/fixture_stub/sample.json").read_bytes()
    )["records"]
    first.update(
        articles=[], text="Deliberação sem artigos numerados.", status="revoked"
    )
    promoted["text"] = "Preâmbulo\n" + promoted["text"] + "\nAssinatura"
    inventory = {
        **promoted,
        "availability": "metadata_only",
        "articles": [],
        "text": promoted["title"],
    }
    base = write(tmp_path / "base", [first, inventory])
    delta = write(tmp_path / "delta", [promoted, first, inventory])
    for name in ["first", "replay"]:
        state = tmp_path / name
        export([base, delta], state)
        docs = read_export(state)
        assert set(docs) == {first["id"], promoted["id"]}
        (prose,) = docs[first["id"]]["articles"]
        assert (prose["num"], prose["versions"][0]["texte"]) == ("body", first["text"])
        article, body = docs[promoted["id"]]["articles"]
        assert article["texte"] == promoted["articles"][0]["text"]
        assert body["texte"] == promoted["text"]
        assert body["num_key"] == "jl-source-body"
    assert read_export(tmp_path / "first") == read_export(tmp_path / "replay")


def test_conflicting_increment_leaves_no_publishable_export(tmp_path):
    record = json.loads(
        (OVERLAY / "fixtures/raw/fixture_stub/sample.json").read_bytes()
    )["records"][0]
    conflicting = write(
        tmp_path / "conflict", [record, {**record, "text": "partial update"}]
    )
    with pytest.raises(ValueError, match="conflicting observations"):
        export([conflicting], tmp_path / "generation")
    assert not (tmp_path / "generation/ingest/corpus").exists()


def test_lexical_probe_uses_complete_hyphenated_native_token():
    from overlay.native.verify import lexical_probe

    assert lexical_probe("1\nDECRETO-LEI Nº 2.414") == "DECRETO-LEI"
