"""Tier 4 real-world scenarios T4-01..T4-03: Offline multi-jurisdiction ingest, DL-1..DL-7 & prompts, recovery."""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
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
    assert path.is_file(), f"Missing manifest {path}"
    return yaml.safe_load(path.read_text(encoding="utf-8"))


def _strip_volatile_timestamps(docs: list[dict[str, Any]]) -> list[dict[str, Any]]:
    cleaned: list[dict[str, Any]] = []
    for doc in sorted(docs, key=lambda d: d["id"]):
        copy_doc = json.loads(json.dumps(doc))
        copy_doc.pop("fetched_at", None)
        if isinstance(copy_doc.get("capture"), dict):
            copy_doc["capture"].pop("retrieved_at", None)
        cleaned.append(copy_doc)
    return cleaned


def test_t4_01_multi_jurisdiction_offline_ingest_and_3_bucket_compliance(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
) -> None:
    """T4-01: Full 4-source offline ingest, 3-bucket invariants, bill filtering & replay equivalence."""
    check_captures = import_target("overlay.contracts.tests.check_captures")
    assert check_captures.verify_captures(repo_root) == []

    # 1. Federal: tarball (enacted metadata_only + PL bill excluded) + LGPD + CDC
    enacted_md = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")
    pl_md = raw_fixture_path("federal/pl_bill_sample.md").read_text(encoding="utf-8")
    fed_tar = make_tar_gz(
        tmp_path,
        {
            "legalize-br-main/br/000787952.md": enacted_md,
            "legalize-br-main/br/CAMARA-2616963.md": pl_md,
        },
        name="federal_sample.tar.gz",
    )
    fed_base = _load_manifest(repo_root, "federal")
    fed_tar_manifest = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": ["urn:lex:br:federal:decreto:1988-04-28;95985"],
            "index_count_query": {
                **fed_base["index_count_query"],
                "official_gap_fill": False,
                "expected_count": 1,
            },
        },
        filename="fed_tar.yaml",
    )
    fed_lgpd_manifest = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": ["urn:lex:br:federal:lei:2018-08-14;13709"],
            "index_count_query": {**fed_base["index_count_query"], "official_gap_fill": False},
        },
        filename="fed_lgpd.yaml",
    )
    fed_cdc_manifest = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": ["urn:lex:br:federal:lei:1990-09-11;8078"],
            "index_count_query": {**fed_base["index_count_query"], "official_gap_fill": False},
        },
        filename="fed_cdc.yaml",
    )

    p_fed_tar = run_overlay_cli(
        ["--manifest", str(fed_tar_manifest), "--store-dir", str(isolated_store_dir)]
    )
    assert p_fed_tar.returncode == 0, p_fed_tar.stderr
    rep_fed_tar = json.loads(p_fed_tar.stdout)
    assert_three_bucket_invariants(rep_fed_tar)
    assert rep_fed_tar["metadata_only"] == 1
    assert rep_fed_tar["full_text"] == 0
    assert rep_fed_tar["failed"] == 0

    lgpd_raw = raw_fixture_path("federal/lgpd_camara_updated.html")
    p_fed_lgpd = run_overlay_cli(
        [
            "--manifest",
            str(fed_lgpd_manifest),
            "--raw-input",
            str(lgpd_raw),
            "--store-dir",
            str(isolated_store_dir),
        ]
    )
    assert p_fed_lgpd.returncode == 0, p_fed_lgpd.stderr
    rep_fed_lgpd = json.loads(p_fed_lgpd.stdout)
    assert_three_bucket_invariants(rep_fed_lgpd)
    assert rep_fed_lgpd["full_text"] == 1
    assert rep_fed_lgpd["core_set_coverage"] == pytest.approx(1.0)

    cdc_raw = raw_fixture_path("federal/sample.json")
    p_fed_cdc = run_overlay_cli(
        [
            "--manifest",
            str(fed_cdc_manifest),
            "--raw-input",
            str(cdc_raw),
            "--store-dir",
            str(isolated_store_dir),
        ]
    )
    assert p_fed_cdc.returncode == 0, p_fed_cdc.stderr
    rep_fed_cdc = json.loads(p_fed_cdc.stdout)
    assert_three_bucket_invariants(rep_fed_cdc)
    assert rep_fed_cdc["full_text"] == 1
    assert rep_fed_cdc["core_set_coverage"] == pytest.approx(1.0)

    # 2. SP Estadual: ALESP XML inventory (5 records) + LC 863/1999 full_text
    alesp_xml = raw_fixture_path("sp_estadual/alesp_normas_excerpt.xml")
    lc863_html = raw_fixture_path("sp_estadual/lc863_1999_versioned.html")
    sp_est_base = _load_manifest(repo_root, "sp_estadual")
    sp_est_xml_manifest = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{alesp_xml}",
            "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
            "index_count_query": {"source": "alesp_normas_xml", "expected_count": 5, "fetch_acts": False},
        },
        filename="sp_est_xml.yaml",
    )
    sp_est_lc_manifest = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{lc863_html}",
            "core_set": ["urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"],
            "index_count_query": {"source": "alesp_normas_xml", "expected_count": 1, "fetch_acts": False},
        },
        filename="sp_est_lc.yaml",
    )

    p_est_xml = run_overlay_cli(
        ["--manifest", str(sp_est_xml_manifest), "--store-dir", str(isolated_store_dir)]
    )
    assert p_est_xml.returncode == 0, p_est_xml.stderr
    rep_est_xml = json.loads(p_est_xml.stdout)
    assert_three_bucket_invariants(rep_est_xml)
    assert rep_est_xml["inventory_count"] == 5

    # Replay ALESP XML before upgrading LC 863 to full_text
    p_est_xml_replay = run_overlay_cli(
        ["--manifest", str(sp_est_xml_manifest), "--store-dir", str(isolated_store_dir)],
        env={"JL_FIXED_NOW": "2026-12-03T08:00:00Z"},
    )
    assert p_est_xml_replay.returncode == 0, p_est_xml_replay.stderr
    rep_est_xml_replay = json.loads(p_est_xml_replay.stdout)
    assert rep_est_xml_replay["new"] == 0
    assert rep_est_xml_replay["updated"] == 0

    p_est_lc = run_overlay_cli(
        ["--manifest", str(sp_est_lc_manifest), "--store-dir", str(isolated_store_dir)]
    )
    assert p_est_lc.returncode == 0, p_est_lc.stderr
    rep_est_lc = json.loads(p_est_lc.stdout)
    assert_three_bucket_invariants(rep_est_lc)
    assert rep_est_lc["full_text"] == 1
    assert rep_est_lc["core_set_coverage"] == pytest.approx(1.0)

    # 3. SP Municipal: Lei Orgânica sample.json + Lei 13.392/2002 consolidated
    sp_mun_sample = raw_fixture_path("sp_municipal/sample.json")
    lei13392_html = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    sp_mun_base = _load_manifest(repo_root, "sp_municipal")
    sp_mun_lom_manifest = write_manifest_yaml(
        tmp_path,
        {
            **sp_mun_base,
            "url": f"file://{sp_mun_sample}",
            "core_set": ["urn:jl:sp_municipal:lei_organica:1990-04-04;0"],
        },
        filename="sp_mun_lom.yaml",
    )
    sp_mun_lei_manifest = write_manifest_yaml(
        tmp_path,
        {
            **sp_mun_base,
            "url": f"file://{lei13392_html}",
            "core_set": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
        },
        filename="sp_mun_lei.yaml",
    )

    for m_path in (sp_mun_lom_manifest, sp_mun_lei_manifest):
        proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
        assert proc.returncode == 0, proc.stderr
        rep = json.loads(proc.stdout)
        assert_three_bucket_invariants(rep)
        assert rep["full_text"] == 1
        assert rep["core_set_coverage"] == pytest.approx(1.0)

    # 4. CVM: RCVM 160, RCVM 175, ICVM 400 (revoked)
    cvm_sample = raw_fixture_path("cvm/sample.json")
    cvm_base = _load_manifest(repo_root, "cvm")
    cvm_manifest = write_manifest_yaml(
        tmp_path,
        {
            **cvm_base,
            "url": f"file://{cvm_sample}",
            "core_set": [
                "urn:jl:cvm:resolucao:2022-07-13;160",
                "urn:jl:cvm:resolucao:2022-12-23;175",
                "urn:jl:cvm:instrucao:2003-12-29;400",
            ],
        },
        filename="cvm_local.yaml",
    )
    p_cvm = run_overlay_cli(["--manifest", str(cvm_manifest), "--store-dir", str(isolated_store_dir)])
    assert p_cvm.returncode == 0, p_cvm.stderr
    rep_cvm = json.loads(p_cvm.stdout)
    assert_three_bucket_invariants(rep_cvm)
    assert rep_cvm["full_text"] == 3
    assert rep_cvm["core_set_coverage"] == pytest.approx(1.0)

    # Verify all 4 stores & E2E-9 assertions
    fed_docs = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "federal")}
    est_docs = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "sp_estadual")}
    mun_docs = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "sp_municipal")}
    cvm_docs = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "cvm")}

    for doc in [*fed_docs.values(), *est_docs.values(), *mun_docs.values(), *cvm_docs.values()]:
        validate_normalized_doc(doc)

    assert not any("2616963" in did or d["doc_type"] == "pl" for did, d in fed_docs.items()), (
        "PL legislative bills must never enter federal store"
    )
    assert fed_docs["urn:lex:br:federal:decreto:1988-04-28;95985"]["availability"] == "metadata_only"
    assert fed_docs["urn:lex:br:federal:lei:2018-08-14;13709"]["availability"] == "full_text"
    assert fed_docs["urn:lex:br:federal:lei:1990-09-11;8078"]["availability"] == "full_text"
    assert est_docs["urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"]["availability"] == "full_text"
    assert mun_docs["urn:jl:sp_municipal:lei:2002-07-17;13392"]["availability"] == "full_text"
    assert cvm_docs["urn:jl:cvm:instrucao:2003-12-29;400"]["status"] == "revoked"

    for src in ("federal", "sp_estadual", "sp_municipal", "cvm"):
        assert_three_bucket_invariants(read_report_file(isolated_store_dir, src))

    pre_snapshot = {
        src: _strip_volatile_timestamps(read_jsonl_store(isolated_store_dir, src))
        for src in ("federal", "sp_estadual", "sp_municipal", "cvm")
    }

    # Replay all 4 sources under a shifted JL_FIXED_NOW -> zero new/updated & identical content
    replay_env = {"JL_FIXED_NOW": "2026-12-03T12:00:00Z"}
    replay_cmds = [
        ["--manifest", str(fed_tar_manifest), "--store-dir", str(isolated_store_dir)],
        ["--manifest", str(fed_lgpd_manifest), "--raw-input", str(lgpd_raw), "--store-dir", str(isolated_store_dir)],
        ["--manifest", str(fed_cdc_manifest), "--raw-input", str(cdc_raw), "--store-dir", str(isolated_store_dir)],
        ["--manifest", str(sp_est_lc_manifest), "--store-dir", str(isolated_store_dir)],
        ["--manifest", str(sp_mun_lom_manifest), "--store-dir", str(isolated_store_dir)],
        ["--manifest", str(sp_mun_lei_manifest), "--store-dir", str(isolated_store_dir)],
        ["--manifest", str(cvm_manifest), "--store-dir", str(isolated_store_dir)],
    ]
    for cmd in replay_cmds:
        proc = run_overlay_cli(cmd, env=replay_env)
        assert proc.returncode == 0, proc.stderr
        rep = json.loads(proc.stdout)
        assert rep["new"] == 0, f"Expected new==0 on replay for {cmd}: {rep}"
        assert rep["updated"] == 0, f"Expected updated==0 on replay for {cmd}: {rep}"

    post_snapshot = {
        src: _strip_volatile_timestamps(read_jsonl_store(isolated_store_dir, src))
        for src in ("federal", "sp_estadual", "sp_municipal", "cvm")
    }
    assert post_snapshot == pre_snapshot


def test_t4_02_end_to_end_legal_time_resolution_and_prompt_assembly_dl1_to_dl7(
    repo_root: Path,
    tmp_path: Path,
) -> None:
    """T4-02: Ingest DL-1..DL-7 captures, resolve exact as_of versions, assemble pt-BR prompts."""
    federal = import_target("overlay.ingest.parsers.federal")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    locales = import_target("overlay.locales")
    prompts = import_target("overlay.prompts")

    jl = locales.load_jl("pt-BR")
    for section in ("disclaimer", "referral", "temporal"):
        for key, text in jl[section].items():
            assert locales.flesch_pt(text) >= 50.0, f"jl.{section}.{key} below Flesch 50: {text!r}"

    disclaimer_text = " ".join(
        [jl["disclaimer"]["short"], jl["disclaimer"]["full"], jl["disclaimer"]["verification"]]
    )
    referrals_text = " ".join(
        [
            jl["referral"]["intro"],
            jl["referral"]["defensoria_publica"],
            jl["referral"]["oab"],
            jl["referral"]["procon_sp"],
        ]
    )

    dl_cases = {c["id"]: c for c in load_dated_lookups()["cases"]}
    assert set(dl_cases.keys()) == {"DL-1", "DL-2", "DL-3", "DL-4", "DL-5", "DL-6", "DL-7"}

    # Ingest each capture into isolated store dirs (paired captures share URNs)
    capture_stores: dict[str, tuple[dict[str, Any], Any]] = {}
    configs = [
        ("lgpd_updated", "federal", "overlay/fixtures/raw/federal/lgpd_camara_updated.html", federal.resolve_article_at),
        ("lgpd_partial", "federal", "overlay/fixtures/raw/federal/lgpd_republicacao_parcial.html", federal.resolve_article_at),
        ("lc863_orig", "sp_estadual", "overlay/fixtures/raw/sp_estadual/lc863_1999_original.html", sp_estadual.resolve_article_at),
        ("lc863_ver", "sp_estadual", "overlay/fixtures/raw/sp_estadual/lc863_1999_versioned.html", sp_estadual.resolve_article_at),
        ("lei13392", "sp_municipal", "overlay/fixtures/raw/sp_municipal/lei13392_2002_consolidated.html", sp_municipal.resolve_article_at),
    ]
    fed_tar = make_tar_gz(
        tmp_path,
        {"legalize-br-main/br/000787952.md": raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")},
        name="dl_fed.tar.gz",
    )

    for tag, src_id, rel_capture, resolver in configs:
        sub_store = tmp_path / f"store_{tag}"
        sub_store.mkdir()
        base_manifest = _load_manifest(repo_root, src_id)
        capture_path = repo_root / rel_capture
        if src_id == "federal":
            m_data = {
                **base_manifest,
                "url": f"file://{fed_tar}",
                "core_set": ["urn:lex:br:federal:lei:2018-08-14;13709"],
                "index_count_query": {**base_manifest["index_count_query"], "official_gap_fill": False},
            }
            m_path = write_manifest_yaml(tmp_path, m_data, filename=f"{tag}.yaml")
            proc = run_overlay_cli(
                ["--manifest", str(m_path), "--raw-input", str(capture_path), "--store-dir", str(sub_store)]
            )
        else:
            core_urn = (
                "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"
                if src_id == "sp_estadual"
                else "urn:jl:sp_municipal:lei:2002-07-17;13392"
            )
            m_data = {
                **base_manifest,
                "url": f"file://{capture_path}",
                "core_set": [core_urn],
                "index_count_query": {"expected_count": 1, "fetch_acts": False}
                if src_id == "sp_estadual"
                else base_manifest.get("index_count_query", {}),
            }
            m_path = write_manifest_yaml(tmp_path, m_data, filename=f"{tag}.yaml")
            proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(sub_store)])
        assert proc.returncode == 0, f"Ingest failed for {tag}: {proc.stderr}"
        docs = read_jsonl_store(sub_store, src_id)
        assert len(docs) == 1
        validate_normalized_doc(docs[0])
        capture_stores[rel_capture] = (docs[0], resolver)

    resolved_by_id: dict[str, dict[str, Any]] = {}
    for dl_id, dl in dl_cases.items():
        # DL-3's capture_file is original.html (unconsolidated); its version history comes from versioned.html
        target_capture = (
            dl_cases["DL-4"]["capture_file"] if dl_id == "DL-3" else dl["capture_file"]
        )
        doc, resolver = capture_stores[target_capture]
        assert doc["id"] == dl["doc_id"]
        res = resolver(doc, dl["article"], dl["as_of"])
        assert res["status"] == dl["expected_status"], f"{dl_id} status mismatch: {res}"
        assert res["history"] == dl["expected_history"], f"{dl_id} history mismatch: {res}"
        assert dl["expected_text_contains"] in res["text"], f"{dl_id} missing expected text"
        if "expected_text_excludes" in dl:
            assert dl["expected_text_excludes"] not in res["text"], f"{dl_id} leaked excluded text"
        if "expected_evidence" in dl:
            assert res.get("evidence") == dl["expected_evidence"]
        if dl_id == "DL-3":
            orig_doc, orig_resolver = capture_stores[dl["capture_file"]]
            assert orig_doc["consolidated"] is False
            orig_res = orig_resolver(orig_doc, dl["article"], dl["as_of"])
            assert orig_res["history"] == "unavailable"
            assert dl["expected_text_contains"] in orig_res["text"]
            assert dl["expected_text_excludes"] not in orig_res["text"]
        resolved_by_id[dl_id] = res

        art_obj = next(a for a in doc["articles"] if a["number"] == res["article"])
        future_in_force = [
            v["effective_from"]
            for v in art_obj.get("versions", [])
            if v.get("status") == "in_force" and v.get("effective_from")
        ]
        eff_date_hint = (
            future_in_force[0]
            if dl_id == "DL-1" and future_in_force
            else (res.get("effective_from") or "indisponível")
        )
        context_block = (
            f"URN: {doc['id']} | Art. {res['article']} | status={res['status']} | "
            f"history={res['history']} | effective_from={eff_date_hint} | "
            f"effective_to={res.get('effective_to')}\nTexto: {res['text']}"
        )
        sys_rendered = prompts.render_prompt(
            "system_qa",
            question=f"Qual o texto do art. {dl['article']} ({dl['provision']})?",
            as_of=dl["as_of"],
            jurisdiction=dl["expected_jurisdiction"],
            context=context_block,
            disclaimer=disclaimer_text,
            referrals=referrals_text,
            temporal_superseded=jl["temporal"]["superseded"],
            temporal_not_yet_in_force=jl["temporal"]["not_yet_in_force"],
            temporal_history_unavailable=jl["temporal"]["history_unavailable"],
        )
        temp_rendered = prompts.render_prompt(
            "temporal_grounding",
            as_of=dl["as_of"],
            temporal_superseded=jl["temporal"]["superseded"],
            temporal_not_yet_in_force=jl["temporal"]["not_yet_in_force"],
            temporal_history_unavailable=jl["temporal"]["history_unavailable"],
        )
        for rendered in (sys_rendered, temp_rendered):
            assert re.search(r"\{[^{}]*\}", rendered) is None, f"Unresolved placeholder in {dl_id}"
            assert dl["as_of"] in rendered
        assert doc["id"] in sys_rendered
        assert res["text"] in sys_rendered
        if dl_id == "DL-1":
            assert jl["temporal"]["not_yet_in_force"] in sys_rendered
            assert "2021-08-01" in sys_rendered
        if dl_id == "DL-7":
            assert jl["temporal"]["history_unavailable"] in sys_rendered

    # Distinct temporal states between DL-1 (verified future) and DL-7 (unavailable)
    assert resolved_by_id["DL-1"]["status"] == "not_yet_in_force"
    assert resolved_by_id["DL-1"]["history"] == "verified"
    assert resolved_by_id["DL-7"]["status"] == "unknown"
    assert resolved_by_id["DL-7"]["history"] == "unavailable"
    assert "Parágrafo único" not in resolved_by_id["DL-3"]["text"]
    assert "Parágrafo único" in resolved_by_id["DL-4"]["text"]
    assert "R$ 897,50" in resolved_by_id["DL-5"]["text"]
    assert "R$ 1.000,00" in resolved_by_id["DL-6"]["text"]


def test_t4_03_atomic_refresh_failure_recovery_and_checkpoint_resume(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
) -> None:
    """T4-03: Truncated ALESP XML preserves prior store byte-identically; --resume matches clean run."""
    core = import_target("overlay.ingest.core")

    # Part 1: Atomic refresh failure recovery on ALESP XML
    alesp_xml = raw_fixture_path("sp_estadual/alesp_normas_excerpt.xml")
    sp_est_base = _load_manifest(repo_root, "sp_estadual")
    est_manifest = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{alesp_xml}",
            "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
            "index_count_query": {"source": "alesp_normas_xml", "expected_count": 5, "fetch_acts": False},
        },
        filename="alesp_good.yaml",
    )
    proc_ok = run_overlay_cli(["--manifest", str(est_manifest), "--store-dir", str(isolated_store_dir)])
    assert proc_ok.returncode == 0, proc_ok.stderr

    store_file = isolated_store_dir / "sp_estadual.jsonl"
    assert store_file.is_file()
    pre_bytes = store_file.read_bytes()
    pre_sha = hashlib.sha256(pre_bytes).hexdigest()

    xml_text = alesp_xml.read_text(encoding="utf-8")
    trunc_xml = tmp_path / "alesp_truncated.xml"
    trunc_xml.write_text(xml_text[: len(xml_text) // 2], encoding="utf-8")
    trunc_manifest = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{trunc_xml}",
            "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
            "index_count_query": {"source": "alesp_normas_xml", "expected_count": 5, "fetch_acts": False},
        },
        filename="alesp_trunc.yaml",
    )
    proc_fail = run_overlay_cli(
        ["--manifest", str(trunc_manifest), "--store-dir", str(isolated_store_dir)]
    )
    assert proc_fail.returncode != 0
    assert hashlib.sha256(store_file.read_bytes()).hexdigest() == pre_sha
    assert store_file.read_bytes() == pre_bytes
    assert not list(isolated_store_dir.glob(".sp_estadual.jsonl.*"))

    # Part 2: Checkpoint resume equivalence on interrupted bulk ingest
    bulk_docs = [
        {
            "id": f"urn:jl:fixture_stub:lei:2024-01-0{idx};10{idx}",
            "source_id": "fixture_stub",
            "jurisdiction": "br.federal",
            "doc_type": "lei",
            "number": f"10{idx}",
            "date": f"2024-01-0{idx}",
            "title": f"Lei Bulk {idx}",
            "text": f"Art. 1º Disposição bulk {idx}.",
            "articles": [{"number": "1", "text": f"Art. 1º Disposição bulk {idx}."}],
            "consolidated": True,
            "availability": "full_text",
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": f"https://example.org/bulk/{idx}",
            "fetched_at": "2026-12-01T00:00:00Z",
            "schema_version": "1.1.0",
        }
        for idx in (1, 2, 3)
    ]
    bulk_raw = tmp_path / "bulk.json"
    bulk_raw.write_text(json.dumps({"records": bulk_docs}), encoding="utf-8")
    bulk_manifest = write_manifest_yaml(
        tmp_path,
        {
            "source_id": "fixture_stub",
            "url": f"file://{bulk_raw}",
            "format": "json",
            "parser": "fixture_stub",
            "jurisdiction": "br.federal",
            "update_cadence": "manual",
            "licence_note": "Public Domain",
            "licence_status": "verified",
            "invalid_ratio_threshold": 0.0,
            "core_set": [d["id"] for d in bulk_docs],
            "index_count_query": {"expected_count": 3},
            "schema_version": "1.1.0",
        },
        filename="bulk.yaml",
    )

    def _abort_after_batch_1(batch_num: int, _state: dict[str, Any]) -> None:
        if batch_num == 1:
            raise RuntimeError("simulated interruption after batch 1")

    with pytest.raises(RuntimeError, match="simulated interruption"):
        core.run_ingest(
            manifest_path=bulk_manifest,
            store_dir=isolated_store_dir,
            batch_size=1,
            on_batch_commit=_abort_after_batch_1,
        )

    cp_file = isolated_store_dir / ".checkpoints" / "fixture_stub.checkpoint.json"
    assert cp_file.is_file()
    assert not (isolated_store_dir / "fixture_stub.jsonl").exists()

    proc_resume = run_overlay_cli(
        [
            "--manifest",
            str(bulk_manifest),
            "--store-dir",
            str(isolated_store_dir),
            "--resume",
            "--batch-size",
            "1",
        ]
    )
    assert proc_resume.returncode == 0, proc_resume.stderr
    assert not cp_file.exists()

    clean_store = tmp_path / "clean_bulk_store"
    clean_store.mkdir()
    proc_clean = run_overlay_cli(
        ["--manifest", str(bulk_manifest), "--store-dir", str(clean_store)]
    )
    assert proc_clean.returncode == 0, proc_clean.stderr

    resumed_records = _strip_volatile_timestamps(read_jsonl_store(isolated_store_dir, "fixture_stub"))
    clean_records = _strip_volatile_timestamps(read_jsonl_store(clean_store, "fixture_stub"))
    assert resumed_records == clean_records
