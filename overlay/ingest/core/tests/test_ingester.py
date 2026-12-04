from __future__ import annotations

import io
import json
import socket
import sys
import tarfile
import urllib.request
from pathlib import Path
from typing import Any

import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[4]
TESTDATA_DIR = Path(__file__).resolve().parents[1] / "testdata"
FIXTURE_STUB_MANIFEST = TESTDATA_DIR / "fixture_stub.yaml"
FIXTURE_STUB_SAMPLE = REPO_ROOT / "overlay" / "fixtures" / "raw" / "fixture_stub" / "sample.json"


def _load_fixture_records() -> list[dict[str, Any]]:
    payload = json.loads(FIXTURE_STUB_SAMPLE.read_text(encoding="utf-8"))
    return [dict(item) for item in payload["records"]]


def _write_manifest(tmp_path: Path, overrides: dict[str, Any] | None = None) -> Path:
    manifest = yaml.safe_load(FIXTURE_STUB_MANIFEST.read_text(encoding="utf-8"))
    if overrides:
        manifest.update(overrides)
    path = tmp_path / "manifest.yaml"
    path.write_text(yaml.safe_dump(manifest, sort_keys=False), encoding="utf-8")
    return path


def _write_raw(tmp_path: Path, records: list[dict[str, Any]], name: str = "raw.json") -> Path:
    path = tmp_path / name
    path.write_text(json.dumps({"records": records}, ensure_ascii=False), encoding="utf-8")
    return path


def _read_store(store_dir: Path, source_id: str = "fixture_stub") -> list[dict[str, Any]]:
    jsonl_path = store_dir / f"{source_id}.jsonl"
    if not jsonl_path.exists():
        return []
    return [
        json.loads(line)
        for line in jsonl_path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]


def _run_cli(args: list[str], capsys: pytest.CaptureFixture[str]) -> tuple[int, dict[str, Any], str]:
    from overlay.ingest.core.__main__ import main

    exit_code = main(args)
    captured = capsys.readouterr()
    report = json.loads(captured.out)
    return exit_code, report, captured.err


def test_stub_ingest_end_to_end_and_idempotent(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    store_dir = tmp_path / "store"
    code1, rep1, _ = _run_cli(
        ["--manifest", str(FIXTURE_STUB_MANIFEST), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code1 == 0
    assert rep1["total"] == 2
    assert rep1["valid"] == 2
    assert rep1["invalid"] == 0
    assert rep1["new"] == 2
    assert rep1["updated"] == 0
    assert rep1["duplicate"] == 0

    code2, rep2, _ = _run_cli(
        ["--manifest", str(FIXTURE_STUB_MANIFEST), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code2 == 0
    assert rep2["total"] == 2
    assert rep2["invalid"] == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 0
    assert rep2["duplicate"] == 2
    assert len(_read_store(store_dir)) == 2


def test_invalid_doc_rejected(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    records = _load_fixture_records()
    bad_missing_title = dict(records[0])
    del bad_missing_title["title"]

    bad_trailing_newline_id = dict(records[0], id=records[0]["id"] + "\n")
    valid_doc = records[1]

    raw_path = _write_raw(tmp_path, [bad_missing_title, bad_trailing_newline_id, valid_doc])
    manifest_path = _write_manifest(
        tmp_path,
        {
            "url": f"file://{raw_path}",
            "invalid_ratio_threshold": 1.0,
        },
    )
    store_dir = tmp_path / "store"
    code, report, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code == 0
    assert report["total"] == 3
    assert report["valid"] == 1
    assert report["invalid"] == 2

    stored = _read_store(store_dir)
    assert [doc["id"] for doc in stored] == [valid_doc["id"]]


def test_threshold_exceeded_exits_nonzero(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    bad_doc = dict(records[1], status="repealed")
    raw_path = _write_raw(tmp_path, [records[0], bad_doc])
    manifest_path = _write_manifest(
        tmp_path,
        {
            "url": f"file://{raw_path}",
            "invalid_ratio_threshold": 0.25,
        },
    )
    store_dir = tmp_path / "store"
    code, report, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code != 0
    assert report["invalid"] == 1
    assert report["invalid_ratio"] == pytest.approx(0.5)
    stored_ids = {doc["id"] for doc in _read_store(store_dir)}
    assert bad_doc["id"] not in stored_ids or len(stored_ids) == 1


def test_threshold_not_exceeded_exits_zero(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    bad_doc = dict(records[1], id="not-a-valid-urn")
    raw_path = _write_raw(tmp_path, [records[0], bad_doc])
    manifest_path = _write_manifest(
        tmp_path,
        {
            "url": f"file://{raw_path}",
            "invalid_ratio_threshold": 0.5,
        },
    )
    store_dir = tmp_path / "store"
    code, report, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code == 0
    assert report["valid"] == 1
    assert report["invalid"] == 1
    stored = _read_store(store_dir)
    assert [doc["id"] for doc in stored] == [records[0]["id"]]


def test_unknown_parser_errors(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    manifest_path = _write_manifest(tmp_path, {"parser": "nonexistent_parser_xyz"})
    store_dir = tmp_path / "store"
    code, report, err = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code != 0
    combined = (err + " " + " ".join(report["errors"])).lower()
    assert "nonexistent_parser_xyz" in combined
    assert "parser" in combined


def test_bad_manifest_errors(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    bad_manifest = tmp_path / "bad_manifest.yaml"
    bad_manifest.write_text(
        yaml.safe_dump({"source_id": "broken", "jurisdiction": "br.rj.estadual"}),
        encoding="utf-8",
    )
    store_dir = tmp_path / "store"
    code, report, err = _run_cli(
        ["--manifest", str(bad_manifest), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code != 0
    combined = (err + " " + " ".join(report["errors"])).lower()
    assert "manifest" in combined


def test_dedupe_by_id(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    records = _load_fixture_records()
    raw_path = _write_raw(tmp_path, [records[0], dict(records[0]), records[1]])
    manifest_path = _write_manifest(tmp_path, {"url": f"file://{raw_path}"})
    store_dir = tmp_path / "store"
    code, report, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code == 0
    assert report["total"] == 3
    assert report["valid"] == 3
    assert report["new"] == 2
    assert report["duplicate"] == 1
    assert report["updated"] == 0
    assert len(_read_store(store_dir)) == 2


def test_incremental_update_changed_doc(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    raw_v1 = _write_raw(tmp_path, records, name="v1.json")
    manifest_v1 = _write_manifest(tmp_path, {"url": f"file://{raw_v1}"})
    store_dir = tmp_path / "store"

    code1, rep1, _ = _run_cli(
        ["--manifest", str(manifest_v1), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code1 == 0
    assert rep1["new"] == 2

    updated_second = dict(
        records[1],
        title="Lei Stub de Teste nº 101 (Atualizada)",
        text="Art. 1º Texto atualizado para verificar atualização incremental.",
    )
    raw_v2 = _write_raw(tmp_path, [records[0], updated_second], name="v2.json")
    manifest_v2 = _write_manifest(tmp_path, {"url": f"file://{raw_v2}"})

    code2, rep2, _ = _run_cli(
        ["--manifest", str(manifest_v2), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code2 == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 1
    assert rep2["duplicate"] == 1

    stored = {doc["id"]: doc for doc in _read_store(store_dir)}
    assert len(stored) == 2
    assert stored[records[1]["id"]]["title"] == "Lei Stub de Teste nº 101 (Atualizada)"


def test_restricted_licence_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    restricted_manifest = _write_manifest(tmp_path, {"licence_status": "restricted"})
    restricted_store = tmp_path / "restricted_store"
    code_r, rep_r, err_r = _run_cli(
        ["--manifest", str(restricted_manifest), "--store-dir", str(restricted_store)],
        capsys,
    )
    assert code_r != 0
    assert _read_store(restricted_store) == []
    combined = (err_r + " " + " ".join(rep_r["errors"])).lower()
    assert "restricted" in combined

    unverified_manifest = _write_manifest(tmp_path, {"licence_status": "unverified"})
    unverified_store = tmp_path / "unverified_store"
    code_u, rep_u, _ = _run_cli(
        ["--manifest", str(unverified_manifest), "--store-dir", str(unverified_store)],
        capsys,
    )
    assert code_u == 0
    assert rep_u["licence_status"] == "unverified"
    assert rep_u["licence_warning"] is True


def test_coverage_report_core_set(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    non_consolidated_doc = dict(
        records[1],
        id="urn:jl:fixture_stub:lei:2024-03-01;102",
        number="102",
        date="2024-03-01",
        consolidated=False,
    )
    raw_path = _write_raw(tmp_path, [records[0], non_consolidated_doc])
    manifest_path = _write_manifest(
        tmp_path,
        {
            "url": f"file://{raw_path}",
            "core_set": [
                records[0]["id"],
                records[1]["id"],
            ],
            "index_count_query": {"expected_count": 4},
        },
    )
    store_dir = tmp_path / "store"
    code, report, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code == 0
    assert report["core_set_total"] == 2
    assert report["core_set_present"] == 1
    assert report["missing_core_set"] == [records[1]["id"]]
    assert report["core_set_coverage"] == pytest.approx(0.5)
    assert report["index_count"] == 4
    assert report["coverage_ratio"] == pytest.approx(0.5)
    assert report["non_consolidated_count"] == 1


# ---------------------------------------------------------------------------
# Amendment 1 (AC-2.5..AC-2.8)
# ---------------------------------------------------------------------------


def _make_1_1_0_records(
    *,
    fetched_at: str = "2026-12-01T10:00:00Z",
    retrieved_at: str = "2026-12-01T10:00:00Z",
) -> list[dict[str, Any]]:
    """Build 3 schema_version 1.1.0 records in unsorted id order."""
    specs = [
        ("300", "2024-03-01", "Art. 1º Terceiro texto vigente.", "c" * 64),
        ("100", "2024-01-15", "Art. 1º Primeiro texto vigente.", "a" * 64),
        ("200", "2024-02-20", "Art. 1º Segundo texto vigente.", "b" * 64),
    ]
    records: list[dict[str, Any]] = []
    for num, dt, art_text, sha in specs:
        records.append(
            {
                "id": f"urn:jl:fixture_stub:lei:{dt};{num}",
                "source_id": "fixture_stub",
                "jurisdiction": "br.federal",
                "doc_type": "lei",
                "number": num,
                "date": dt,
                "publication_date": dt,
                "title": f"Lei Stub 1.1.0 nº {num}",
                "text": art_text,
                "articles": [
                    {
                        "number": "1",
                        "text": art_text,
                        "versions": [
                            {
                                "text": f"Art. 1º Versão anterior da lei {num}.",
                                "effective_from": dt,
                                "effective_to": "2024-06-30",
                                "status": "superseded",
                                "amended_by": "Lei 999/2024",
                                "evidence": "publisher_note",
                            },
                            {
                                "text": art_text,
                                "effective_from": "2024-07-01",
                                "effective_to": None,
                                "status": "in_force",
                                "amended_by": None,
                                "evidence": "commencement_clause",
                            },
                        ],
                        "editorial_notes": ["Redação atualizada pela Lei 999/2024."],
                        "history": "verified",
                    }
                ],
                "consolidated": True,
                "status": "in_force",
                "availability": "full_text",
                "capture": {
                    "sha256": sha,
                    "media_type": "application/json",
                    "role": "consolidated_text",
                    "retrieved_at": retrieved_at,
                },
                "licence": "Public Domain (Test Fixture)",
                "source_url": f"https://example.test/leis/{num}",
                "fetched_at": fetched_at,
                "schema_version": "1.1.0",
            }
        )
    return records


def test_buckets_sum_to_inventory(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    metadata_doc = dict(
        records[1],
        id="urn:jl:fixture_stub:lei:2024-03-10;102",
        number="102",
        date="2024-03-10",
        text="",
        availability="metadata_only",
    )
    failed_item = {
        "_ingest_status": "failed",
        "id": "urn:jl:fixture_stub:lei:2024-03-11;103",
        "error": "HTTP 503",
    }
    raw_ok = tmp_path / "ok.json"
    raw_ok.write_text(
        json.dumps(
            {
                "inventory_count": 3,
                "records": [records[0], metadata_doc, failed_item],
            },
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    manifest_ok = _write_manifest(
        tmp_path,
        {"url": f"file://{raw_ok}", "invalid_ratio_threshold": 0.5},
    )
    store_dir = tmp_path / "store_ok"
    code, rep, _ = _run_cli(
        ["--manifest", str(manifest_ok), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code == 0
    assert rep["inventory_count"] == 3
    assert rep["full_text"] == 1
    assert rep["metadata_only"] == 1
    assert rep["failed"] == 1
    assert rep["full_text"] + rep["metadata_only"] + rep["failed"] == rep["inventory_count"]
    assert rep["total"] == 3
    assert rep["valid"] == 2
    assert rep["invalid"] == 1
    assert rep["new"] == 2
    assert rep["duplicate"] == 0
    assert rep["updated"] == 0

    # Bucket mismatch (declared inventory_count=5 vs 2 records) must exit non-zero and not save store.
    raw_bad = tmp_path / "mismatch.json"
    raw_bad.write_text(
        json.dumps({"inventory_count": 5, "records": records}, ensure_ascii=False),
        encoding="utf-8",
    )
    manifest_bad = _write_manifest(tmp_path, {"url": f"file://{raw_bad}"})
    store_bad = tmp_path / "store_bad"
    code_bad, rep_bad, err_bad = _run_cli(
        ["--manifest", str(manifest_bad), "--store-dir", str(store_bad)],
        capsys,
    )
    assert code_bad != 0
    combined = (err_bad + " " + " ".join(rep_bad["errors"])).lower()
    assert "mismatch" in combined or "inventory_count" in combined
    assert not (store_bad / "fixture_stub.jsonl").exists()


def test_metadata_only_bucket(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    empty_text_doc = dict(
        records[0],
        id="urn:jl:fixture_stub:lei:2024-04-01;201",
        number="201",
        date="2024-04-01",
        text="   ",
    )
    empty_text_doc.pop("availability", None)

    explicit_meta_doc = dict(
        records[1],
        id="urn:jl:fixture_stub:lei:2024-04-02;202",
        number="202",
        date="2024-04-02",
        text="Ementa disponível apenas em catálogo LexML.",
        availability="metadata_only",
        schema_version="1.1.0",
    )
    full_doc = dict(records[0])

    raw_path = _write_raw(tmp_path, [full_doc, empty_text_doc, explicit_meta_doc])
    manifest_path = _write_manifest(tmp_path, {"url": f"file://{raw_path}"})
    store_dir = tmp_path / "store"
    code, rep, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code == 0
    assert rep["inventory_count"] == 3
    assert rep["full_text"] == 1
    assert rep["metadata_only"] == 2
    assert rep["failed"] == 0

    stored = {doc["id"]: doc for doc in _read_store(store_dir)}
    assert stored[empty_text_doc["id"]]["availability"] == "metadata_only"
    assert stored[explicit_meta_doc["id"]]["availability"] == "metadata_only"


def test_failed_fetch_recorded(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    records = _load_fixture_records()
    failed_entry = {
        "_ingest_status": "failed",
        "id": "urn:jl:fixture_stub:lei:2024-05-01;404",
        "error": "HTTP 404 Not Found",
        "source_url": "https://example.test/norma/404",
    }
    raw_path = _write_raw(tmp_path, [records[0], failed_entry])

    manifest_ok = _write_manifest(
        tmp_path,
        {"url": f"file://{raw_path}", "invalid_ratio_threshold": 0.5},
    )
    store_ok = tmp_path / "store_ok"
    code_ok, rep_ok, _ = _run_cli(
        ["--manifest", str(manifest_ok), "--store-dir", str(store_ok)],
        capsys,
    )
    assert code_ok == 0
    assert rep_ok["inventory_count"] == 2
    assert rep_ok["full_text"] == 1
    assert rep_ok["metadata_only"] == 0
    assert rep_ok["failed"] == 1
    assert rep_ok["invalid"] == 1
    assert rep_ok["total"] == 2
    assert len(rep_ok["failed_records"]) == 1
    assert rep_ok["failed_records"][0]["id"] == failed_entry["id"]
    assert "404" in rep_ok["failed_records"][0]["error"]
    stored_ids = {doc["id"] for doc in _read_store(store_ok)}
    assert stored_ids == {records[0]["id"]}

    manifest_strict = _write_manifest(
        tmp_path,
        {"url": f"file://{raw_path}", "invalid_ratio_threshold": 0.0},
    )
    store_strict = tmp_path / "store_strict"
    code_strict, rep_strict, _ = _run_cli(
        ["--manifest", str(manifest_strict), "--store-dir", str(store_strict)],
        capsys,
    )
    assert code_strict != 0
    assert rep_strict["failed"] == 1
    assert _read_store(store_strict) == []


def test_incomplete_inventory_fails(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # 1. Truncated JSON bulk file
    truncated_json = tmp_path / "truncated.json"
    truncated_json.write_text('{"records": [{"id": "urn:jl:fixture_stub:lei:2024', encoding="utf-8")
    manifest_json = _write_manifest(tmp_path, {"url": f"file://{truncated_json}"})
    code_json, rep_json, err_json = _run_cli(
        ["--manifest", str(manifest_json), "--store-dir", str(tmp_path / "s_json")],
        capsys,
    )
    assert code_json != 0
    assert rep_json["errors"]
    assert err_json

    # 2. Truncated .tar.gz bulk archive
    buf = io.BytesIO()
    sample_bytes = json.dumps({"records": _load_fixture_records()}).encode("utf-8")
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        info = tarfile.TarInfo(name="records.json")
        info.size = len(sample_bytes)
        tf.addfile(info, io.BytesIO(sample_bytes))
    full_tar_bytes = buf.getvalue()
    truncated_tar = tmp_path / "truncated.tar.gz"
    truncated_tar.write_bytes(full_tar_bytes[: max(10, len(full_tar_bytes) // 2)])
    manifest_tar = _write_manifest(tmp_path, {"url": f"file://{truncated_tar}"})
    code_tar, rep_tar, _ = _run_cli(
        ["--manifest", str(manifest_tar), "--store-dir", str(tmp_path / "s_tar")],
        capsys,
    )
    assert code_tar != 0
    assert rep_tar["errors"]

    # 3. Missing results page in paginated payload
    missing_page_json = tmp_path / "missing_page.json"
    missing_page_json.write_text(
        json.dumps(
            {
                "total_pages": 2,
                "pages": [{"page": 1, "records": _load_fixture_records()}],
            },
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    manifest_page = _write_manifest(tmp_path, {"url": f"file://{missing_page_json}"})
    code_page, rep_page, err_page = _run_cli(
        ["--manifest", str(manifest_page), "--store-dir", str(tmp_path / "s_page")],
        capsys,
    )
    assert code_page != 0
    combined_page = (err_page + " " + " ".join(rep_page["errors"])).lower()
    assert "page" in combined_page or "incomplete" in combined_page


def test_failed_refresh_keeps_previous_store(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    store_dir = tmp_path / "store"
    code_init, _, _ = _run_cli(
        ["--manifest", str(FIXTURE_STUB_MANIFEST), "--store-dir", str(store_dir)],
        capsys,
    )
    assert code_init == 0
    jsonl_path = store_dir / "fixture_stub.jsonl"
    pre_bytes = jsonl_path.read_bytes()
    assert pre_bytes

    records = _load_fixture_records()
    bad_doc = dict(records[1], status="repealed")

    truncated_json = tmp_path / "truncated_refresh.json"
    truncated_json.write_text('{"records": [', encoding="utf-8")

    missing_page_json = tmp_path / "missing_page_refresh.json"
    missing_page_json.write_text(
        json.dumps({"total_pages": 2, "pages": [{"page": 1, "records": records}]}),
        encoding="utf-8",
    )

    mismatch_json = tmp_path / "mismatch_refresh.json"
    mismatch_json.write_text(
        json.dumps({"inventory_count": 5, "records": records}),
        encoding="utf-8",
    )

    threshold_json = _write_raw(tmp_path, [records[0], bad_doc], name="threshold_refresh.json")

    for bad_path, threshold in [
        (truncated_json, 0.0),
        (missing_page_json, 0.0),
        (mismatch_json, 0.0),
        (threshold_json, 0.0),
    ]:
        manifest_path = _write_manifest(
            tmp_path,
            {"url": f"file://{bad_path}", "invalid_ratio_threshold": threshold},
        )
        code, _, _ = _run_cli(
            ["--manifest", str(manifest_path), "--store-dir", str(store_dir)],
            capsys,
        )
        assert code != 0
        assert jsonl_path.read_bytes() == pre_bytes
        stray_temps = list(store_dir.glob(f".{jsonl_path.name}.*"))
        assert stray_temps == []


def test_replay_equivalence(tmp_path: Path) -> None:
    from overlay.ingest.core.runner import run_ingest

    docs_t1 = _make_1_1_0_records(
        fetched_at="2026-12-01T00:00:00Z",
        retrieved_at="2026-12-01T00:00:00Z",
    )
    docs_t2 = _make_1_1_0_records(
        fetched_at="2026-12-02T12:34:56Z",
        retrieved_at="2026-12-02T12:34:56Z",
    )

    raw_t1 = _write_raw(tmp_path, docs_t1, name="replay_t1.json")
    raw_t2 = _write_raw(tmp_path, docs_t2, name="replay_t2.json")
    manifest_t1 = _write_manifest(
        tmp_path,
        {
            "url": f"file://{raw_t1}",
            "schema_version": "1.1.0",
            "core_set": sorted(doc["id"] for doc in docs_t1),
            "index_count_query": {"expected_count": 3},
        },
    )

    # 1. Clean import
    store_clean = tmp_path / "store_clean"
    code_clean, rep_clean = run_ingest(manifest_path=manifest_t1, store_dir=store_clean)
    assert code_clean == 0
    assert rep_clean["new"] == 3

    # 2. Duplicate import with newer fetched_at and capture.retrieved_at
    store_dup = tmp_path / "store_dup"
    code_dup_1, rep_dup_1 = run_ingest(manifest_path=manifest_t1, store_dir=store_dup)
    assert code_dup_1 == 0
    assert rep_dup_1["new"] == 3

    code_dup_2, rep_dup_2 = run_ingest(
        manifest_path=manifest_t1,
        store_dir=store_dup,
        raw_input=raw_t2,
    )
    assert code_dup_2 == 0
    assert rep_dup_2["new"] == 0
    assert rep_dup_2["updated"] == 0
    assert rep_dup_2["duplicate"] == 3

    # 3. Interrupted after first committed batch, then resumed
    store_resumed = tmp_path / "store_resumed"

    def _kill_after_first_batch(batch_num: int, _state: dict[str, Any]) -> None:
        if batch_num == 1:
            raise RuntimeError("simulated kill after batch 1")

    with pytest.raises(RuntimeError, match="simulated kill after batch 1"):
        run_ingest(
            manifest_path=manifest_t1,
            store_dir=store_resumed,
            batch_size=1,
            on_batch_commit=_kill_after_first_batch,
        )

    checkpoint_file = store_resumed / ".checkpoints" / "fixture_stub.checkpoint.json"
    assert checkpoint_file.exists()
    assert not (store_resumed / "fixture_stub.jsonl").exists()

    code_resumed, rep_resumed = run_ingest(
        manifest_path=manifest_t1,
        store_dir=store_resumed,
        raw_input=raw_t2,
        batch_size=1,
        resume=True,
    )
    assert code_resumed == 0
    assert rep_resumed["new"] == 3
    assert rep_resumed["full_text"] == 3
    assert not checkpoint_file.exists()

    def _comparable_rows(store_dir: Path) -> list[tuple[Any, ...]]:
        rows = _read_store(store_dir)
        assert [r["id"] for r in rows] == sorted(r["id"] for r in rows)
        return [
            (
                r["id"],
                r["articles"],
                r["source_url"],
                r["capture"]["sha256"],
            )
            for r in rows
        ]

    rows_clean = _comparable_rows(store_clean)
    rows_dup = _comparable_rows(store_dup)
    rows_resumed = _comparable_rows(store_resumed)

    assert len(rows_clean) == 3
    assert rows_clean == rows_dup == rows_resumed


def test_offline_fixed_clock_identical_reports(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    monkeypatch.setenv("JL_FIXED_NOW", "2026-12-02T00:00:00Z")

    def _block_network(*_args: Any, **_kwargs: Any) -> Any:
        raise AssertionError("Network access is blocked in offline test")

    monkeypatch.setattr(socket, "socket", _block_network)
    monkeypatch.setattr(socket, "create_connection", _block_network)
    monkeypatch.setattr(urllib.request, "urlopen", _block_network)

    records = _load_fixture_records()
    for rec in records:
        rec.pop("fetched_at", None)
    raw_path = _write_raw(tmp_path, records, name="offline.json")
    manifest_path = _write_manifest(tmp_path, {"url": f"file://{raw_path}"})

    code1, rep1, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(tmp_path / "store1")],
        capsys,
    )
    code2, rep2, _ = _run_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(tmp_path / "store2")],
        capsys,
    )
    assert code1 == 0
    assert code2 == 0
    assert rep1["generated_at"] == "2026-12-02T00:00:00Z"
    assert rep1 == rep2
    assert rep1["inventory_count"] == 2
    assert rep1["full_text"] == 2
    assert rep1["metadata_only"] == 0
    assert rep1["failed"] == 0


def test_checkpoint_bytes_scale_with_records(tmp_path, monkeypatch):
    from overlay.ingest.core.runner import run_ingest
    from overlay.ingest.core.store import JsonlStore

    written = 0
    atomic_write = JsonlStore._atomic_write

    def measure(target, content):
        nonlocal written
        atomic_write(target, content)
        if ".checkpoints" in target.parts:
            written += target.stat().st_size

    monkeypatch.setattr(JsonlStore, "_atomic_write", staticmethod(measure))
    fixture = _load_fixture_records()[0]
    docs = [dict(fixture, id=f"urn:jl:fixture_stub:lei:2024-01-15;{i}") for i in range(10000)]
    code, report = run_ingest(manifest_path=FIXTURE_STUB_MANIFEST, raw_input=docs,
                              store_dir=tmp_path, batch_size=500)
    assert code == 0 and report["new"] == len(docs)
    snapshot_bytes = (tmp_path / "fixture_stub.jsonl").stat().st_size
    print(f"checkpoint={written} bytes snapshot={snapshot_bytes} bytes")
    assert written < 2 * snapshot_bytes


@pytest.mark.parametrize("legacy", [False, True])
def test_replay_after_interrupted_checkpoint_replacement(tmp_path, monkeypatch, legacy):
    from overlay.ingest.core.runner import run_ingest
    from overlay.ingest.core.store import JsonlStore

    first, last = _load_fixture_records()
    records = [first, {}, first, dict(first, title="Updated"), last]
    manifest = _write_manifest(tmp_path, {"invalid_ratio_threshold": 0.5})
    store_dir = tmp_path / "store"
    args = dict(manifest_path=manifest, raw_input=records, batch_size=2, store_dir=store_dir)
    store = JsonlStore("fixture_stub", store_dir)
    snapshots = []

    def interrupt(number, state):
        assert state == store.load_checkpoint()
        snapshots.append(state)
        raise InterruptedError

    with pytest.raises(InterruptedError):
        run_ingest(**args, on_batch_commit=interrupt)
    if legacy:
        store.save_checkpoint(snapshots[0])
        for batch in store.checkpoint_dir.glob("*.batch.json"):
            batch.unlink()
    original = store.checkpoint_path.read_bytes()

    def fail_publish(self, state):
        raise OSError("interrupted before replace")

    with monkeypatch.context() as patch:
        patch.setattr(JsonlStore, "save_checkpoint", fail_publish)
        with pytest.raises(OSError, match="interrupted before replace"):
            run_ingest(**args, resume=True)
    assert store.checkpoint_path.read_bytes() == original
    assert not store.path.exists()

    with pytest.raises(InterruptedError):
        run_ingest(**args, resume=True, on_batch_commit=interrupt)
    state = snapshots[-1]
    assert state["batch_num"] == 2
    assert state["committed_docs"] == [first, first, records[3]]
    assert state["errors"] == snapshots[0]["errors"]
    assert state["failed_records"] == snapshots[0]["failed_records"]

    monkeypatch.setenv("JL_FIXED_NOW", "2026-01-01T00:00:00Z")
    resumed = run_ingest(**args, resume=True)
    clean = tmp_path / "clean"
    assert resumed[0] == 0
    assert resumed == run_ingest(**dict(args, store_dir=clean))
    assert store.path.read_bytes() == (clean / store.path.name).read_bytes()
    assert not store.checkpoint_dir.exists()
