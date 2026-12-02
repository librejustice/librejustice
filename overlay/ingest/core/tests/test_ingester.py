from __future__ import annotations

import json
import sys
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
