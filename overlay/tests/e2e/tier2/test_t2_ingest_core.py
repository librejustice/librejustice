"""Tier 2 (boundary & invalid-input) E2E tests for F2: Shared Ingester CLI & Error Recovery."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    make_tar_gz,
    read_jsonl_store,
    read_report_file,
    run_overlay_cli,
    write_manifest_yaml,
)


def _valid_doc(doc_id: str = "urn:jl:fixture_stub:lei:2024-01-15;100") -> dict[str, Any]:
    return {
        "id": doc_id,
        "source_id": "fixture_stub",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "100",
        "date": "2024-01-15",
        "title": "Lei Stub Válida",
        "text": "Art. 1º Conteúdo válido.",
        "articles": [{"number": "1", "text": "Art. 1º Conteúdo válido."}],
        "consolidated": True,
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://example.org/100",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.0.0",
    }


def _manifest_dict(url: str, **overrides: Any) -> dict[str, Any]:
    data: dict[str, Any] = {
        "source_id": "fixture_stub",
        "url": url,
        "format": "json",
        "parser": "fixture_stub",
        "jurisdiction": "br.federal",
        "update_cadence": "manual",
        "licence_note": "Public Domain",
        "licence_status": "verified",
        "invalid_ratio_threshold": 0.0,
        "core_set": ["urn:jl:fixture_stub:lei:2024-01-15;100"],
        "index_count_query": {"expected_count": 1},
        "schema_version": "1.0.0",
    }
    data.update(overrides)
    return data


def test_t2_f2_restricted_licence_gate_and_invalid_cli_args(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    manifest_path = write_manifest_yaml(
        tmp_path,
        _manifest_dict("fixture://overlay/fixtures/raw/fixture_stub/sample.json", licence_status="restricted"),
    )
    proc = run_overlay_cli(["--manifest", str(manifest_path)])
    assert proc.returncode == 2
    report = json.loads(proc.stdout)
    assert report["status"] == "error"
    assert any("restricted" in err.lower() for err in report["errors"])
    assert "restricted" in proc.stderr.lower()
    assert not (isolated_store_dir / "fixture_stub.jsonl").exists()
    assert not (isolated_store_dir / "reports" / "fixture_stub.json").exists()

    # --batch-size 0 rejected with exit 1
    valid_manifest = write_manifest_yaml(
        tmp_path,
        _manifest_dict("fixture://overlay/fixtures/raw/fixture_stub/sample.json"),
        filename="valid.yaml",
    )
    proc_bs = run_overlay_cli(["--manifest", str(valid_manifest), "--batch-size", "0"])
    assert proc_bs.returncode == 1
    assert "batch_size" in proc_bs.stderr

    # Missing required --manifest / --source rejected by argparse with exit 2
    proc_missing = run_overlay_cli([])
    assert proc_missing.returncode == 2


def test_t2_f2_invalid_doc_rejection_including_trailing_newline_urn(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    missing_title = _valid_doc("urn:jl:fixture_stub:lei:2024-01-15;101")
    del missing_title["title"]

    bad_date = _valid_doc("urn:jl:fixture_stub:lei:2024-01-15;102")
    bad_date["date"] = "2024/01/15"

    newline_urn = _valid_doc("urn:jl:fixture_stub:lei:2024-01-15;103\n")
    good = _valid_doc("urn:jl:fixture_stub:lei:2024-01-15;100")

    raw_file = tmp_path / "mixed_invalid.json"
    raw_file.write_text(
        json.dumps({"records": [missing_title, bad_date, newline_urn, good]}),
        encoding="utf-8",
    )
    manifest_path = write_manifest_yaml(
        tmp_path, _manifest_dict(f"file://{raw_file}", invalid_ratio_threshold=1.0)
    )
    proc = run_overlay_cli(["--manifest", str(manifest_path)])
    assert proc.returncode == 0, proc.stderr
    report = json.loads(proc.stdout)
    assert report["valid"] == 1
    assert report["invalid"] == 3
    assert report["failed"] == 3
    assert len(report["failed_records"]) == 3
    assert_three_bucket_invariants(report)

    stored = read_jsonl_store(isolated_store_dir, "fixture_stub")
    assert [d["id"] for d in stored] == ["urn:jl:fixture_stub:lei:2024-01-15;100"]


def test_t2_f2_threshold_exceeded_zero_docs_and_bucket_mismatch_preserve_store(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    seed_file = tmp_path / "seed.json"
    seed_file.write_text(json.dumps({"records": [_valid_doc()]}), encoding="utf-8")
    manifest_path = write_manifest_yaml(
        tmp_path, _manifest_dict(f"file://{seed_file}", invalid_ratio_threshold=0.25)
    )
    assert run_overlay_cli(["--manifest", str(manifest_path)]).returncode == 0
    store_file = isolated_store_dir / "fixture_stub.jsonl"
    pre_bytes = store_file.read_bytes()

    # (a) invalid ratio 0.5 > 0.25
    bad_rec = {"id": "urn:jl:fixture_stub:lei:2024-01-15;101", "source_id": "fixture_stub"}
    seed_file.write_text(json.dumps({"records": [_valid_doc(), bad_rec]}), encoding="utf-8")
    p_thresh = run_overlay_cli(["--manifest", str(manifest_path)])
    assert p_thresh.returncode == 1
    assert store_file.read_bytes() == pre_bytes
    assert read_report_file(isolated_store_dir, "fixture_stub")["status"] == "error"

    # (b) zero documents emitted
    seed_file.write_text(json.dumps({"records": []}), encoding="utf-8")
    p_zero = run_overlay_cli(["--manifest", str(manifest_path)])
    assert p_zero.returncode == 1
    assert "No documents emitted" in p_zero.stderr
    assert store_file.read_bytes() == pre_bytes

    # (c) bucket sum mismatch vs explicit inventory_count
    seed_file.write_text(
        json.dumps({"inventory_count": 5, "records": [_valid_doc()]}), encoding="utf-8"
    )
    p_mismatch = run_overlay_cli(["--manifest", str(manifest_path)])
    assert p_mismatch.returncode == 1
    assert "Bucket sum mismatch" in p_mismatch.stderr
    assert store_file.read_bytes() == pre_bytes
    assert not list(isolated_store_dir.glob(".fixture_stub.jsonl.*"))


def test_t2_f2_incomplete_inventory_aborts_cleanly_across_formats(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    seed_file = tmp_path / "seed.json"
    seed_file.write_text(json.dumps({"records": [_valid_doc()]}), encoding="utf-8")
    seed_manifest = write_manifest_yaml(tmp_path, _manifest_dict(f"file://{seed_file}"))
    assert run_overlay_cli(["--manifest", str(seed_manifest)]).returncode == 0
    store_file = isolated_store_dir / "fixture_stub.jsonl"
    pre_bytes = store_file.read_bytes()

    # (a) Truncated JSON
    trunc_json = tmp_path / "trunc.json"
    trunc_json.write_text('{"records": [{"id": "urn:jl:fixture_stub', encoding="utf-8")

    # (b) Truncated tar.gz
    good_tar = make_tar_gz(tmp_path, {"sample.json": json.dumps({"records": [_valid_doc()]})})
    trunc_tar = tmp_path / "trunc.tar.gz"
    raw_tar = good_tar.read_bytes()
    trunc_tar.write_bytes(raw_tar[: max(8, len(raw_tar) // 2)])

    # (c) Missing page 2 of paginated inventory
    missing_page = tmp_path / "missing_page.json"
    missing_page.write_text(
        json.dumps({"total_pages": 2, "pages": [{"page": 1, "records": [_valid_doc()]}]}),
        encoding="utf-8",
    )

    # (d) truncated: true flag
    flagged_trunc = tmp_path / "flagged_trunc.json"
    flagged_trunc.write_text(
        json.dumps({"truncated": True, "records": [_valid_doc()]}), encoding="utf-8"
    )

    # (e) trailing has_next: true
    has_next = tmp_path / "has_next.json"
    has_next.write_text(
        json.dumps({"has_next": True, "records": [_valid_doc()]}), encoding="utf-8"
    )

    for idx, bad_input in enumerate((trunc_json, trunc_tar, missing_page, flagged_trunc, has_next)):
        m_path = write_manifest_yaml(
            tmp_path, _manifest_dict(f"file://{bad_input}"), filename=f"bad_{idx}.yaml"
        )
        proc = run_overlay_cli(["--manifest", str(m_path)])
        assert proc.returncode == 1, f"Expected exit 1 for {bad_input}"
        rep = json.loads(proc.stdout)
        assert rep["status"] == "error"
        assert rep["errors"]
        assert store_file.read_bytes() == pre_bytes


def test_t2_f2_resume_rejects_manifest_mismatch_and_corrupt_checkpoint(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    docs = [
        _valid_doc("urn:jl:fixture_stub:lei:2024-01-15;100"),
        _valid_doc("urn:jl:fixture_stub:lei:2024-02-20;101"),
    ]
    raw_file = tmp_path / "two.json"
    raw_file.write_text(json.dumps({"records": docs}), encoding="utf-8")
    manifest_data = _manifest_dict(f"file://{raw_file}", invalid_ratio_threshold=0.0)
    manifest_path = write_manifest_yaml(tmp_path, manifest_data)

    # Seed checkpoint manually by running batch_size=1 and injecting failure on batch 2 via invalid doc
    # Instead, craft valid 1-batch run that fails on item 2 after batch 1 commits checkpoint
    docs_crash = [docs[0], {"id": "urn:jl:fixture_stub:lei:2024-02-20;101"}]
    raw_file.write_text(json.dumps({"records": docs_crash}), encoding="utf-8")
    proc_fail = run_overlay_cli(["--manifest", str(manifest_path), "--batch-size", "1"])
    assert proc_fail.returncode == 1
    cp_path = isolated_store_dir / ".checkpoints" / "fixture_stub.checkpoint.json"
    assert cp_path.is_file()

    # (a) Modify manifest and attempt --resume -> checkpoint mismatch
    manifest_data["invalid_ratio_threshold"] = 0.5
    write_manifest_yaml(tmp_path, manifest_data)
    proc_mismatch = run_overlay_cli(["--manifest", str(manifest_path), "--resume"])
    assert proc_mismatch.returncode == 1
    assert "checkpoint mismatch" in proc_mismatch.stderr.lower()

    # (b) Corrupt checkpoint JSON -> failed to load checkpoint
    cp_path.write_text("{not valid json", encoding="utf-8")
    proc_corrupt = run_overlay_cli(["--manifest", str(manifest_path), "--resume"])
    assert proc_corrupt.returncode == 1
    assert "failed to load checkpoint" in proc_corrupt.stderr.lower()


def test_t2_f2_bad_manifest_unknown_parser_and_missing_source_file(
    tmp_path: Path, isolated_store_dir: Path
) -> None:
    bad_manifest = write_manifest_yaml(
        tmp_path,
        _manifest_dict(f"file://{tmp_path / 'x.json'}", jurisdiction="br.unknown"),
        filename="bad_j.yaml",
    )
    unknown_parser = write_manifest_yaml(
        tmp_path,
        _manifest_dict(f"file://{tmp_path / 'x.json'}", parser="no_such_parser"),
        filename="bad_p.yaml",
    )
    missing_src = write_manifest_yaml(
        tmp_path,
        _manifest_dict(f"file://{tmp_path / 'does_not_exist.json'}"),
        filename="missing_src.yaml",
    )

    for cmd_args in (
        ["--manifest", str(bad_manifest)],
        ["--manifest", str(unknown_parser)],
        ["--manifest", str(missing_src)],
        ["--source", "nonexistent_source_id"],
    ):
        proc = run_overlay_cli(cmd_args)
        assert proc.returncode == 1, f"Expected exit 1 for {cmd_args}"
        assert proc.stderr.strip()
        assert not (isolated_store_dir / "fixture_stub.jsonl").exists()
