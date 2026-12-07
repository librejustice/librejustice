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


def test_explicit_document_type_filters_before_the_candidate_limit(tmp_path):
    import sqlite3
    from overlay.loader.snapshot import build, query

    store = tmp_path / "store"
    store.mkdir()
    def act(number, kind):
        return {"id": str(number), "number": str(number), "jurisdiction": "br.sp.estadual",
                "doc_type": kind, "title": "Licenciamento", "text": "Regula o licenciamento."}
    decrees = [act(i, "decreto") for i in range(70)]
    statute = dict(act(100, "lei"), title="Lei estadual", text="Temas diversos. " * 200 + "Licenciamento.")
    (store / "sp_estadual.jsonl").write_text("".join(json.dumps(d) + "\n" for d in [*decrees, statute]))
    database = tmp_path / "search.sqlite"
    with sqlite3.connect(database) as db:
        build(db, store, lambda doc: None, "signature")
    assert list(query(database, {"licenciamento"}, jurisdiction="br.sp.estadual", kind="lei")) == [statute]


def test_older_search_snapshot_still_filters_by_kind(tmp_path):
    import sqlite3
    from overlay.loader.snapshot import query

    database = tmp_path / "legacy.sqlite"
    doc = {"id": "a", "doc_type": "lei"}
    with sqlite3.connect(database) as db:
        db.execute("CREATE TABLE docs(id TEXT, jurisdiction TEXT, number TEXT, payload TEXT)")
        db.execute("INSERT INTO docs VALUES(?,?,?,?)", ("a", "br.federal", "10", json.dumps(doc)))
    assert list(query(database, number="10", kind="lei")) == [doc]
    assert not list(query(database, number="10", kind="decreto"))


def test_generic_lei_includes_complementary_legislation(tmp_path):
    import sqlite3
    from overlay.loader.snapshot import build, query

    store = tmp_path / "store"
    store.mkdir()
    doc = dict(id="a", number="15", jurisdiction="br.sp.estadual", doc_type="lei.complementar",
               title="Lei Complementar", text="Disciplina o licenciamento.")
    (store / "state.jsonl").write_text(json.dumps(doc) + "\n")
    database = tmp_path / "index.sqlite"
    with sqlite3.connect(database) as db:
        build(db, store, lambda doc: None, "signature")
    assert list(query(database, {"licenciamento"}, kind="lei")) == [doc]
    assert not list(query(database, {"licenciamento"}, kind="decreto"))
