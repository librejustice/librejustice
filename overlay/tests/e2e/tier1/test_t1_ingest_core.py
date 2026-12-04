"""Tier 1 (happy-path) E2E tests for F2: Shared Ingester CLI & 3-Bucket Accounting."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

from overlay.tests.e2e.harness import (
    FIXED_NOW,
    assert_three_bucket_invariants,
    import_target,
    raw_fixture_path,
    read_jsonl_store,
    read_report_file,
    run_overlay_cli,
    write_manifest_yaml,
)


def _make_stub_doc(
    doc_id: str,
    *,
    number: str = "100",
    title: str = "Lei Teste",
    text: str = "Art. 1º Texto integral da norma.",
    fetched_at: str = "2026-12-02T00:00:00Z",
    availability: str | None = None,
    capture_sha: str | None = None,
    retrieved_at: str | None = None,
) -> dict[str, Any]:
    doc: dict[str, Any] = {
        "id": doc_id,
        "source_id": "fixture_stub",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": number,
        "date": "2024-01-15",
        "title": title,
        "text": text,
        "articles": [{"number": "1", "text": text}] if text.strip() else [],
        "consolidated": bool(text.strip()),
        "status": "in_force",
        "licence": "Public Domain (Test Fixture)",
        "source_url": f"https://example.org/{number}",
        "fetched_at": fetched_at,
        "schema_version": "1.1.0" if (availability or capture_sha) else "1.0.0",
    }
    if availability is not None:
        doc["availability"] = availability
    if capture_sha is not None:
        doc["capture"] = {
            "sha256": capture_sha,
            "media_type": "application/json",
            "role": "act_record",
            "retrieved_at": retrieved_at or fetched_at,
        }
    return doc


def _stub_manifest(url: str, **overrides: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "source_id": "fixture_stub",
        "url": url,
        "format": "json",
        "parser": "fixture_stub",
        "jurisdiction": "br.federal",
        "update_cadence": "manual",
        "licence_note": "Public Domain (Test Fixture)",
        "licence_status": "verified",
        "invalid_ratio_threshold": 0.0,
        "core_set": [
            "urn:jl:fixture_stub:lei:2024-01-15;100",
            "urn:jl:fixture_stub:lei:2024-02-20;101",
        ],
        "index_count_query": {"expected_count": 2},
        "schema_version": "1.1.0",
    }
    base.update(overrides)
    return base


def test_t1_f2_cli_manifest_env_resolution_and_idempotency(
    repo_root: Path, isolated_store_dir: Path
) -> None:
    manifest_rel = "overlay/ingest/core/testdata/fixture_stub.yaml"

    proc1 = run_overlay_cli(["--manifest", manifest_rel])
    assert proc1.returncode == 0, f"stderr={proc1.stderr}\nstdout={proc1.stdout}"
    report1 = json.loads(proc1.stdout)
    assert report1["status"] == "ok"
    assert report1["generated_at"] == FIXED_NOW
    assert report1["new"] == 2
    assert report1["duplicate"] == 0
    assert report1["updated"] == 0
    assert report1["full_text"] == 2
    assert report1["metadata_only"] == 0
    assert report1["failed"] == 0
    assert report1["core_set_coverage"] == pytest.approx(1.0)
    assert report1["coverage_ratio"] == pytest.approx(1.0)
    assert_three_bucket_invariants(report1)

    stored = read_jsonl_store(isolated_store_dir, "fixture_stub")
    assert [d["id"] for d in stored] == sorted(d["id"] for d in stored)
    assert read_report_file(isolated_store_dir, "fixture_stub") == report1

    # Replay must classify both existing records as duplicates with zero updates
    proc2 = run_overlay_cli(["--manifest", manifest_rel])
    assert proc2.returncode == 0, proc2.stderr
    report2 = json.loads(proc2.stdout)
    assert report2["duplicate"] == 2
    assert report2["new"] == 0
    assert report2["updated"] == 0


def test_t1_f2_incremental_update_and_timestamp_digest_invariance(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    raw_file = tmp_path / "payload.json"
    doc_a = _make_stub_doc(
        "urn:jl:fixture_stub:lei:2024-01-15;100",
        number="100",
        fetched_at="2026-12-01T10:00:00Z",
        availability="full_text",
        capture_sha="a" * 64,
        retrieved_at="2026-12-01T10:00:00Z",
    )
    doc_b = _make_stub_doc(
        "urn:jl:fixture_stub:lei:2024-02-20;101",
        number="101",
        fetched_at="2026-12-01T10:00:00Z",
        availability="full_text",
        capture_sha="b" * 64,
        retrieved_at="2026-12-01T10:00:00Z",
    )
    raw_file.write_text(json.dumps({"records": [doc_a, doc_b]}), encoding="utf-8")
    manifest_path = write_manifest_yaml(tmp_path, _stub_manifest(f"file://{raw_file}"))

    r1 = json.loads(run_overlay_cli(["--manifest", str(manifest_path)]).stdout)
    assert r1["new"] == 2

    # Change ONLY fetched_at and capture.retrieved_at -> must remain duplicate
    doc_a_t2 = {**doc_a, "fetched_at": "2026-12-02T12:00:00Z", "capture": {**doc_a["capture"], "retrieved_at": "2026-12-02T12:00:00Z"}}
    doc_b_t2 = {**doc_b, "fetched_at": "2026-12-02T12:00:00Z", "capture": {**doc_b["capture"], "retrieved_at": "2026-12-02T12:00:00Z"}}
    raw_file.write_text(json.dumps({"records": [doc_a_t2, doc_b_t2]}), encoding="utf-8")
    r2 = json.loads(run_overlay_cli(["--manifest", str(manifest_path)]).stdout)
    assert r2["duplicate"] == 2
    assert r2["updated"] == 0

    # Change substantive title + capture.sha256 -> must count updated == 2
    doc_a_t3 = {**doc_a_t2, "title": "Lei Teste Atualizada"}
    doc_b_t3 = {**doc_b_t2, "capture": {**doc_b_t2["capture"], "sha256": "c" * 64}}
    raw_file.write_text(json.dumps({"records": [doc_a_t3, doc_b_t3]}), encoding="utf-8")
    r3 = json.loads(run_overlay_cli(["--manifest", str(manifest_path)]).stdout)
    assert r3["updated"] == 2
    assert r3["duplicate"] == 0

    by_id = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "fixture_stub")}
    assert by_id["urn:jl:fixture_stub:lei:2024-01-15;100"]["title"] == "Lei Teste Atualizada"
    assert by_id["urn:jl:fixture_stub:lei:2024-02-20;101"]["capture"]["sha256"] == "c" * 64


def test_t1_f2_three_bucket_accounting_and_metadata_only_classification(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    raw_file = tmp_path / "mixed.json"
    full_doc = _make_stub_doc(
        "urn:jl:fixture_stub:lei:2024-01-15;100",
        number="100",
        availability="full_text",
    )
    blank_text_doc = _make_stub_doc(
        "urn:jl:fixture_stub:lei:2024-02-20;101",
        number="101",
        text="   \n\t ",
    )
    explicit_meta_doc = _make_stub_doc(
        "urn:jl:fixture_stub:lei:2024-03-01;102",
        number="102",
        text="Ementa resumida apenas.",
        availability="metadata_only",
    )
    failed_item = {
        "_ingest_status": "failed",
        "id": "urn:jl:fixture_stub:lei:2024-04-01;103",
        "error": "HTTP 503 upstream",
        "source_url": "https://example.org/103",
    }
    raw_file.write_text(
        json.dumps(
            {
                "inventory_count": 4,
                "records": [full_doc, blank_text_doc, explicit_meta_doc, failed_item],
            }
        ),
        encoding="utf-8",
    )
    manifest_path = write_manifest_yaml(
        tmp_path,
        _stub_manifest(
            f"file://{raw_file}",
            invalid_ratio_threshold=0.5,
            index_count_query={"expected_count": 4, "inventory_count": 4},
        ),
    )

    proc = run_overlay_cli(["--manifest", str(manifest_path)])
    assert proc.returncode == 0, proc.stderr
    report = json.loads(proc.stdout)
    assert report["inventory_count"] == 4
    assert report["full_text"] == 1
    assert report["metadata_only"] == 2
    assert report["failed"] == 1
    assert len(report["failed_records"]) == 1
    assert report["failed_records"][0]["id"] == "urn:jl:fixture_stub:lei:2024-04-01;103"
    assert_three_bucket_invariants(report)

    stored = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "fixture_stub")}
    assert stored["urn:jl:fixture_stub:lei:2024-02-20;101"]["availability"] == "metadata_only"
    assert stored["urn:jl:fixture_stub:lei:2024-03-01;102"]["availability"] == "metadata_only"


def test_t1_f2_unverified_licence_warns_and_exact_threshold_boundary_passes(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    raw_file = tmp_path / "boundary.json"
    valid_doc = _make_stub_doc("urn:jl:fixture_stub:lei:2024-01-15;100", number="100")
    invalid_doc = {"id": "urn:jl:fixture_stub:lei:2024-02-20;101", "source_id": "fixture_stub"}
    raw_file.write_text(json.dumps({"records": [valid_doc, invalid_doc]}), encoding="utf-8")

    manifest_path = write_manifest_yaml(
        tmp_path,
        _stub_manifest(
            f"file://{raw_file}",
            licence_status="unverified",
            invalid_ratio_threshold=0.5,
            core_set=["urn:jl:fixture_stub:lei:2024-01-15;100"],
        ),
    )
    proc = run_overlay_cli(["--manifest", str(manifest_path)])
    assert proc.returncode == 0, proc.stderr
    assert "WARNING:" in proc.stderr

    report = json.loads(proc.stdout)
    assert report["licence_warning"] is True
    assert report["valid"] == 1
    assert report["invalid"] == 1
    assert report["invalid_ratio"] == pytest.approx(0.5)
    assert_three_bucket_invariants(report)

    stored = read_jsonl_store(isolated_store_dir, "fixture_stub")
    assert [d["id"] for d in stored] == ["urn:jl:fixture_stub:lei:2024-01-15;100"]


def test_t1_f2_checkpoint_resume_equivalence(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    core_mod = import_target("overlay.ingest.core")

    docs = [
        _make_stub_doc("urn:jl:fixture_stub:lei:2024-01-15;100", number="100"),
        _make_stub_doc("urn:jl:fixture_stub:lei:2024-02-20;101", number="101"),
        _make_stub_doc("urn:jl:fixture_stub:lei:2024-03-01;102", number="102"),
    ]
    raw_file = tmp_path / "three.json"
    raw_file.write_text(json.dumps({"records": docs}), encoding="utf-8")
    manifest_path = write_manifest_yaml(
        tmp_path,
        _stub_manifest(
            f"file://{raw_file}",
            core_set=[d["id"] for d in docs],
            index_count_query={"expected_count": 3},
        ),
    )

    def _crash_on_first_batch(batch_num: int, _state: dict[str, Any]) -> None:
        if batch_num == 1:
            raise RuntimeError("simulated crash after batch 1")

    with pytest.raises(RuntimeError, match="simulated crash"):
        core_mod.run_ingest(
            manifest_path=manifest_path,
            store_dir=isolated_store_dir,
            batch_size=1,
            on_batch_commit=_crash_on_first_batch,
        )

    checkpoint_file = isolated_store_dir / ".checkpoints" / "fixture_stub.checkpoint.json"
    assert checkpoint_file.is_file()
    assert not (isolated_store_dir / "fixture_stub.jsonl").exists()

    proc_resume = run_overlay_cli(
        ["--manifest", str(manifest_path), "--resume", "--batch-size", "1"]
    )
    assert proc_resume.returncode == 0, proc_resume.stderr
    report_resume = json.loads(proc_resume.stdout)
    assert report_resume["new"] == 3
    assert report_resume["store_count"] == 3
    assert not checkpoint_file.exists()

    resumed_bytes = (isolated_store_dir / "fixture_stub.jsonl").read_bytes()

    clean_store = tmp_path / "clean_store"
    clean_store.mkdir()
    proc_clean = run_overlay_cli(
        ["--manifest", str(manifest_path), "--store-dir", str(clean_store)]
    )
    assert proc_clean.returncode == 0, proc_clean.stderr
    assert (clean_store / "fixture_stub.jsonl").read_bytes() == resumed_bytes
    assert raw_fixture_path("fixture_stub/sample.json").is_file()
