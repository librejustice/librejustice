"""Tier 3 (cross-feature pairwise) E2E tests: Ingest Core (F2) × Parsers (F3–F6) × Contracts (F1)."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
    load_captures,
    load_dated_lookups,
    make_tar_gz,
    raw_fixture_path,
    read_jsonl_store,
    read_report_file,
    run_overlay_cli,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_manifest(repo_root: Path, source_id: str) -> dict[str, Any]:
    path = repo_root / "overlay" / "manifests" / f"{source_id}.yaml"
    assert path.is_file(), f"Missing manifest: {path}"
    return yaml.safe_load(path.read_text(encoding="utf-8"))


def _capture_sha(rel_path: str) -> str:
    for entry in load_captures()["captures"]:
        if entry["path"] == rel_path:
            return str(entry["sha256"])
    raise KeyError(f"Missing capture entry: {rel_path}")


def _dated_lookup(case_id: str) -> dict[str, Any]:
    for case in load_dated_lookups()["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup: {case_id}")


def test_t3_f1_f2_f3_federal_cli_ingest_filters_pl_and_preserves_lgpd_versions(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    """T3-01: F1 × F2 × F3 — Federal CLI ingest filters PL bills, buckets metadata_only, and preserves LGPD DL-1/DL-2 versions."""
    enacted_text = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(
        encoding="utf-8"
    )
    pl_text = raw_fixture_path("federal/pl_bill_sample.md").read_text(encoding="utf-8")
    tarball = make_tar_gz(
        tmp_path,
        {
            "legalize-br-main/br/000787952.md": enacted_text,
            "legalize-br-main/br/CAMARA-2616963.md": pl_text,
        },
    )

    base_manifest = _load_manifest(repo_root, "federal")
    manifest_tar = {
        **base_manifest,
        "url": f"file://{tarball}",
        "core_set": ["urn:lex:br:federal:decreto:1988-04-28;95985"],
        "index_count_query": {
            **base_manifest["index_count_query"],
            "official_gap_fill": False,
            "expected_count": 1,
        },
    }
    m1_path = write_manifest_yaml(tmp_path, manifest_tar, filename="federal_tar.yaml")

    proc1 = run_overlay_cli(
        ["--manifest", str(m1_path), "--store-dir", str(isolated_store_dir)]
    )
    assert proc1.returncode == 0, f"stderr={proc1.stderr}\nstdout={proc1.stdout}"
    rep1 = json.loads(proc1.stdout)
    assert rep1["status"] == "ok"
    assert rep1["inventory_count"] == 1
    assert rep1["metadata_only"] == 1
    assert rep1["full_text"] == 0
    assert rep1["failed"] == 0
    assert_three_bucket_invariants(rep1)

    docs_after_tar = read_jsonl_store(isolated_store_dir, "federal")
    assert len(docs_after_tar) == 1
    enacted_doc = docs_after_tar[0]
    validate_normalized_doc(enacted_doc)
    assert enacted_doc["id"] == "urn:lex:br:federal:decreto:1988-04-28;95985"
    assert enacted_doc["availability"] == "metadata_only"
    assert not any("2616963" in d["id"] or ":pl:" in d["id"] for d in docs_after_tar)

    # Second CLI ingest adding LGPD full_text capture from Câmara HTML
    lgpd_rel = "overlay/fixtures/raw/federal/lgpd_camara_updated.html"
    lgpd_path = repo_root / lgpd_rel
    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    manifest_lgpd = {
        **manifest_tar,
        "core_set": [lgpd_urn],
    }
    m2_path = write_manifest_yaml(tmp_path, manifest_lgpd, filename="federal_lgpd.yaml")

    proc2 = run_overlay_cli(
        [
            "--manifest",
            str(m2_path),
            "--store-dir",
            str(isolated_store_dir),
            "--raw-input",
            str(lgpd_path),
        ]
    )
    assert proc2.returncode == 0, f"stderr={proc2.stderr}\nstdout={proc2.stdout}"
    rep2 = json.loads(proc2.stdout)
    assert rep2["status"] == "ok"
    assert rep2["full_text"] == 1
    assert rep2["metadata_only"] == 0
    assert rep2["failed"] == 0
    assert_three_bucket_invariants(rep2)

    stored_by_id = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "federal")}
    assert len(stored_by_id) == 2
    assert stored_by_id["urn:lex:br:federal:decreto:1988-04-28;95985"]["availability"] == "metadata_only"
    assert lgpd_urn in stored_by_id

    lgpd_doc = stored_by_id[lgpd_urn]
    validate_normalized_doc(lgpd_doc)
    assert lgpd_doc["availability"] == "full_text"
    assert lgpd_doc["capture"]["sha256"] == _capture_sha(lgpd_rel)

    art52 = next(a for a in lgpd_doc["articles"] if a["number"] == "52")
    assert art52["history"] == "verified"
    versions = art52["versions"]
    assert any(
        v["status"] == "not_yet_in_force" and v["effective_to"] == "2021-07-31"
        for v in versions
    )
    assert any(
        v["status"] == "in_force"
        and v["effective_from"] == "2021-08-01"
        and v["effective_to"] is None
        for v in versions
    )


def test_t3_f2_f4_alesp_cli_ingest_inventory_datado_and_truncated_rollback(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    """T3-02: F2 × F4 — ALESP XML CLI ingest captures <dataDO> publication_date and rolls back on truncated XML."""
    xml_path = raw_fixture_path("sp_estadual/alesp_normas_excerpt.xml")
    ce_urn = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"

    base_manifest = _load_manifest(repo_root, "sp_estadual")
    manifest = {
        **base_manifest,
        "url": f"file://{xml_path}",
        "core_set": [ce_urn],
        "index_count_query": {
            "source": "alesp_normas_xml",
            "expected_count": 5,
            "fetch_acts": False,
        },
    }
    m_path = write_manifest_yaml(tmp_path, manifest, filename="sp_estadual_xml.yaml")

    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
    rep = json.loads(proc.stdout)
    assert rep["status"] == "ok"
    assert rep["inventory_count"] == 5
    assert rep["core_set_coverage"] == pytest.approx(1.0)
    assert_three_bucket_invariants(rep)

    stored = read_jsonl_store(isolated_store_dir, "sp_estadual")
    assert len(stored) == 5
    for doc in stored:
        validate_normalized_doc(doc)

    by_num = {str(d["number"]): d for d in stored}
    assert by_num["863"]["date"] == "1999-12-29"
    assert by_num["863"]["publication_date"] == "1999-12-30"
    assert by_num["944"]["date"] == "2003-06-26"
    assert by_num["944"]["publication_date"] == "2003-06-27"
    ce_doc = next(d for d in stored if d["id"] == ce_urn)
    assert ce_doc["date"] == "1989-10-05"
    assert ce_doc["publication_date"] == "1989-10-06"

    store_file = isolated_store_dir / "sp_estadual.jsonl"
    prior_bytes = store_file.read_bytes()

    # Truncated XML cut before </normas> must abort cleanly without mutating store
    xml_text = xml_path.read_text(encoding="utf-8")
    trunc_xml = tmp_path / "alesp_truncated.xml"
    trunc_xml.write_text(xml_text[: xml_text.rfind("</normas>")], encoding="utf-8")
    trunc_manifest = {**manifest, "url": f"file://{trunc_xml}"}
    trunc_mpath = write_manifest_yaml(tmp_path, trunc_manifest, filename="sp_estadual_trunc.yaml")

    proc_trunc = run_overlay_cli(
        ["--manifest", str(trunc_mpath), "--store-dir", str(isolated_store_dir)]
    )
    assert proc_trunc.returncode != 0
    rep_trunc = json.loads(proc_trunc.stdout)
    assert rep_trunc["status"] == "error"
    assert store_file.read_bytes() == prior_bytes


def test_t3_f2_f5_municipal_cli_ingest_separates_struck_text_and_reports_buckets(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    """T3-03: F2 × F5 — Municipal CLI ingest separates <del> struck text and editorial notes while keeping DL-5/DL-6 versions."""
    lei_path = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    lei_urn = "urn:jl:sp_municipal:lei:2002-07-17;13392"

    base_manifest = _load_manifest(repo_root, "sp_municipal")
    manifest = {
        **base_manifest,
        "url": f"file://{lei_path}",
        "core_set": [lei_urn],
        "index_count_query": {**base_manifest["index_count_query"], "expected_count": 1},
    }
    m_path = write_manifest_yaml(tmp_path, manifest, filename="sp_municipal_cli.yaml")

    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
    rep = json.loads(proc.stdout)
    assert rep["status"] == "ok"
    assert rep["full_text"] == 1
    assert rep["metadata_only"] == 0
    assert rep["failed"] == 0
    assert rep["core_set_coverage"] == pytest.approx(1.0)
    assert_three_bucket_invariants(rep)

    docs = read_jsonl_store(isolated_store_dir, "sp_municipal")
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)
    assert doc["id"] == lei_urn

    art2_i = next(a for a in doc["articles"] if a["number"] == "2, I")
    assert "R$ 1.000,00" in art2_i["text"]
    assert "R$ 897,50" not in art2_i["text"]
    assert "Redação dada" not in art2_i["text"]
    assert art2_i.get("editorial_notes")

    versions = art2_i["versions"]
    assert any(
        v["effective_to"] == "2022-12-31" and "R$ 897,50" in v["text"] for v in versions
    )
    assert any(
        v["effective_from"] == "2023-01-01"
        and v["effective_to"] is None
        and "R$ 1.000,00" in v["text"]
        for v in versions
    )


def test_t3_f2_f6_cvm_cli_ingest_preserves_revoked_and_unverified_licence_warning(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    """T3-04: F2 × F6 — CVM CLI ingest preserves revoked ICVM 400, warns on unverified licence, and gates restricted."""
    sample_rel = "overlay/fixtures/raw/cvm/sample.json"
    sample_path = repo_root / sample_rel

    base_manifest = _load_manifest(repo_root, "cvm")
    unverified_manifest = {
        **base_manifest,
        "url": f"file://{sample_path}",
        "licence_status": "unverified",
        "core_set": [
            "urn:jl:cvm:resolucao:2022-07-13;160",
            "urn:jl:cvm:resolucao:2022-12-23;175",
            "urn:jl:cvm:instrucao:2003-12-29;400",
        ],
        "index_count_query": {**base_manifest["index_count_query"], "expected_count": 3},
    }
    m_unver = write_manifest_yaml(tmp_path, unverified_manifest, filename="cvm_unverified.yaml")

    proc = run_overlay_cli(["--manifest", str(m_unver), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, f"stderr={proc.stderr}\nstdout={proc.stdout}"
    assert "unverified" in proc.stderr.lower()

    rep = json.loads(proc.stdout)
    assert rep["licence_warning"] is True
    assert rep["full_text"] == 3
    assert rep["failed"] == 0
    assert_three_bucket_invariants(rep)

    stored_by_id = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "cvm")}
    assert stored_by_id["urn:jl:cvm:resolucao:2022-07-13;160"]["status"] == "in_force"
    assert stored_by_id["urn:jl:cvm:resolucao:2022-12-23;175"]["status"] == "in_force"
    assert stored_by_id["urn:jl:cvm:instrucao:2003-12-29;400"]["status"] == "revoked"
    for doc in stored_by_id.values():
        validate_normalized_doc(doc)
        assert len(doc["capture"]["sha256"]) == 64
        for art in doc["articles"]:
            assert art.get("history") in (None, "unavailable")

    store_file = isolated_store_dir / "cvm.jsonl"
    pre_bytes = store_file.read_bytes()

    restricted_manifest = {**unverified_manifest, "licence_status": "restricted"}
    m_rest = write_manifest_yaml(tmp_path, restricted_manifest, filename="cvm_restricted.yaml")
    proc_rest = run_overlay_cli(
        ["--manifest", str(m_rest), "--store-dir", str(isolated_store_dir)]
    )
    assert proc_rest.returncode == 2
    assert store_file.read_bytes() == pre_bytes


def test_t3_f2_f3_f4_f5_cross_source_dl_store_isolation_and_replay_equivalence(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path
) -> None:
    """T3-05: F2 × F3 × F4 × F5 × F6 — Multi-source ingest keeps JSONL stores isolated and replay-equivalent across JL_FIXED_NOW."""
    lgpd_path = raw_fixture_path("federal/lgpd_camara_updated.html")
    lc863_path = raw_fixture_path("sp_estadual/lc863_1999_versioned.html")
    lei13392_path = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    cvm_path = raw_fixture_path("cvm/sample.json")

    fed_base = _load_manifest(repo_root, "federal")
    sp_est_base = _load_manifest(repo_root, "sp_estadual")
    sp_mun_base = _load_manifest(repo_root, "sp_municipal")
    cvm_base = _load_manifest(repo_root, "cvm")

    # Small local dummy tarball so federal count_index stays 100% offline
    enacted_md = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(
        encoding="utf-8"
    )
    fed_tar = make_tar_gz(tmp_path, {"legalize-br-main/br/000787952.md": enacted_md})

    specs: list[tuple[str, Path, list[str]]] = [
        (
            "federal",
            write_manifest_yaml(
                tmp_path,
                {
                    **fed_base,
                    "url": f"file://{fed_tar}",
                    "core_set": ["urn:lex:br:federal:lei:2018-08-14;13709"],
                    "index_count_query": {
                        **fed_base["index_count_query"],
                        "official_gap_fill": False,
                        "expected_count": 1,
                    },
                },
                filename="m_fed.yaml",
            ),
            ["--raw-input", str(lgpd_path)],
        ),
        (
            "sp_estadual",
            write_manifest_yaml(
                tmp_path,
                {
                    **sp_est_base,
                    "url": f"file://{lc863_path}",
                    "core_set": ["urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"],
                    "index_count_query": {**sp_est_base["index_count_query"], "expected_count": 1},
                },
                filename="m_sp_est.yaml",
            ),
            [],
        ),
        (
            "sp_municipal",
            write_manifest_yaml(
                tmp_path,
                {
                    **sp_mun_base,
                    "url": f"file://{lei13392_path}",
                    "core_set": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
                    "index_count_query": {**sp_mun_base["index_count_query"], "expected_count": 1},
                },
                filename="m_sp_mun.yaml",
            ),
            [],
        ),
        (
            "cvm",
            write_manifest_yaml(
                tmp_path,
                {
                    **cvm_base,
                    "url": f"file://{cvm_path}",
                    "core_set": [
                        "urn:jl:cvm:resolucao:2022-07-13;160",
                        "urn:jl:cvm:resolucao:2022-12-23;175",
                        "urn:jl:cvm:instrucao:2003-12-29;400",
                    ],
                    "index_count_query": {**cvm_base["index_count_query"], "expected_count": 3},
                },
                filename="m_cvm.yaml",
            ),
            [],
        ),
    ]

    for source_id, mpath, extra_args in specs:
        proc = run_overlay_cli(
            ["--manifest", str(mpath), "--store-dir", str(isolated_store_dir), *extra_args]
        )
        assert proc.returncode == 0, f"{source_id} failed: {proc.stderr}\n{proc.stdout}"
        rep = json.loads(proc.stdout)
        assert_three_bucket_invariants(rep)
        assert read_report_file(isolated_store_dir, source_id)["source_id"] == source_id

    def _snapshot(source_id: str) -> list[tuple[str, Any, str]]:
        rows = read_jsonl_store(isolated_store_dir, source_id)
        assert all(r["source_id"] == source_id for r in rows)
        return sorted(
            (r["id"], r["articles"], r.get("capture", {}).get("sha256", ""))
            for r in rows
        )

    before = {src: _snapshot(src) for src, _, _ in specs}

    # Replay all 4 sources under a shifted JL_FIXED_NOW timestamp
    for source_id, mpath, extra_args in specs:
        proc2 = run_overlay_cli(
            ["--manifest", str(mpath), "--store-dir", str(isolated_store_dir), *extra_args],
            env={"JL_FIXED_NOW": "2026-12-03T12:00:00Z"},
        )
        assert proc2.returncode == 0, f"{source_id} replay failed: {proc2.stderr}"
        rep2 = json.loads(proc2.stdout)
        assert rep2["new"] == 0
        assert rep2["updated"] == 0
        assert rep2["duplicate"] == rep2["total"]

    after = {src: _snapshot(src) for src, _, _ in specs}
    assert after == before


def test_t3_f1_f3_f4_f5_dated_lookups_match_parser_outputs_for_dl1_through_dl7(
    repo_root: Path,
) -> None:
    """T3-06: F1 × F3 × F4 × F5 — All DL-1..DL-7 ground-truth fixtures match parser resolve_article_at outputs."""
    federal = import_target("overlay.ingest.parsers.federal")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")

    manifests = {
        "br.federal": _load_manifest(repo_root, "federal"),
        "br.sp.estadual": _load_manifest(repo_root, "sp_estadual"),
        "br.sp.municipal.sao_paulo": _load_manifest(repo_root, "sp_municipal"),
    }
    parsers = {
        "br.federal": federal,
        "br.sp.estadual": sp_estadual,
        "br.sp.municipal.sao_paulo": sp_municipal,
    }

    cases_by_id = {c["id"]: c for c in load_dated_lookups()["cases"]}
    assert set(cases_by_id.keys()) == {"DL-1", "DL-2", "DL-3", "DL-4", "DL-5", "DL-6", "DL-7"}

    # Preload LC 863 versioned doc to pair DL-3 original capture with DL-4 consolidated version history
    lc863_ver_doc = list(
        sp_estadual.parse(
            repo_root / cases_by_id["DL-4"]["capture_file"],
            manifests["br.sp.estadual"],
        )
    )[0]

    resolved_map: dict[str, dict[str, Any]] = {}
    for dl_id in ("DL-1", "DL-2", "DL-3", "DL-4", "DL-5", "DL-6", "DL-7"):
        case = cases_by_id[dl_id]
        jur = case["expected_jurisdiction"]
        parser_mod = parsers[jur]
        capture_path = repo_root / case["capture_file"]
        parsed_docs = list(parser_mod.parse(capture_path, manifests[jur]))
        assert len(parsed_docs) == 1
        doc = parsed_docs[0]
        validate_normalized_doc(doc)
        assert doc["id"] == case["doc_id"]
        assert doc["jurisdiction"] == jur

        if dl_id == "DL-3":
            # Original HTML lacks version history (history=unavailable), while versioned HTML carries the verified 1999-12-29..2003-07-26 superseded window
            orig_art6 = next(a for a in doc["articles"] if a["number"] == case["article"])
            assert case["expected_text_contains"] in orig_art6["text"]
            assert case["expected_text_excludes"] not in orig_art6["text"]
            res = parser_mod.resolve_article_at(lc863_ver_doc, case["article"], case["as_of"])
        else:
            res = parser_mod.resolve_article_at(doc, case["article"], case["as_of"])

        assert res["status"] == case["expected_status"], f"{dl_id} status mismatch: {res}"
        assert res["history"] == case["expected_history"], f"{dl_id} history mismatch: {res}"
        assert case["expected_text_contains"] in res["text"], f"{dl_id} missing expected text"
        if "expected_text_excludes" in case:
            assert case["expected_text_excludes"] not in res["text"], (
                f"{dl_id} leaked excluded text"
            )
        resolved_map[dl_id] = res

    # Strict distinction: DL-1 (verified not_yet_in_force) vs DL-7 (unavailable unknown) at same as_of
    assert resolved_map["DL-1"]["status"] == "not_yet_in_force"
    assert resolved_map["DL-1"]["history"] == "verified"
    assert resolved_map["DL-7"]["status"] == "unknown"
    assert resolved_map["DL-7"]["history"] == "unavailable"
