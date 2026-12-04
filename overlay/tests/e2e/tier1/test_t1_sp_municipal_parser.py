"""Tier 1 (happy-path) E2E tests for F5: SP Municipal Parser (br.sp.municipal.sao_paulo + DL-5/DL-6)."""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
    load_captures,
    load_dated_lookups,
    load_schema,
    load_sentinels,
    raw_fixture_path,
    read_jsonl_store,
    run_overlay_cli,
    validate_corpus_doc,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_sp_municipal_manifest(repo_root: Path) -> dict[str, Any]:
    manifest_path = repo_root / "overlay" / "manifests" / "sp_municipal.yaml"
    assert manifest_path.is_file(), f"Missing manifest: {manifest_path}"
    return yaml.safe_load(manifest_path.read_text(encoding="utf-8"))


def _capture_entry(rel_path: str) -> dict[str, Any]:
    for entry in load_captures()["captures"]:
        if entry["path"] == rel_path:
            return entry
    raise KeyError(f"Missing capture entry: {rel_path}")


def _dated_lookup(case_id: str) -> dict[str, Any]:
    for case in load_dated_lookups()["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup: {case_id}")


def test_t1_f5_manifest_v1_1_readme_and_sentinels(repo_root: Path) -> None:
    manifest = _load_sp_municipal_manifest(repo_root)
    jsonschema.Draft202012Validator(load_schema("source-manifest.schema.json")).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["source_id"] == "sp_municipal"
    assert manifest["parser"] == "sp_municipal"
    assert manifest["jurisdiction"] == "br.sp.municipal.sao_paulo"
    assert manifest["licence_status"] in {"verified", "unverified"}
    assert "prefeitura.sp.gov.br" in manifest["text_source"]
    assert str(manifest.get("inventory_scope", "")).strip()

    sentinel_ids = {
        s["id"]
        for s in load_sentinels()["sentinels"]
        if s["jurisdiction"] == "br.sp.municipal.sao_paulo"
    }
    assert len(sentinel_ids) >= 4
    assert sentinel_ids.issubset(set(manifest["core_set"]))

    readme_path = repo_root / "overlay" / "ingest" / "parsers" / "sp_municipal" / "README.md"
    assert readme_path.is_file(), f"Missing README: {readme_path}"
    readme_text = readme_path.read_text(encoding="utf-8")
    source_choice_lines = [
        line for line in readme_text.splitlines() if re.match(r"^source_choice:\s+", line)
    ]
    assert len(source_choice_lines) == 1
    assert "prefeitura.sp.gov.br" in source_choice_lines[0] or "Catálogo" in source_choice_lines[0]
    assert re.search(r"licen[çc]|public domain|dom[íi]nio p[úu]blico", readme_text, re.IGNORECASE)


def test_t1_f5_sample_lei_organica_synthetic_urn_and_capture_sha256(repo_root: Path) -> None:
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    manifest = _load_sp_municipal_manifest(repo_root)

    sample_path = raw_fixture_path("sp_municipal/sample.json")
    docs = list(sp_municipal.parse(sample_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)

    assert doc["id"] == "urn:jl:sp_municipal:lei_organica:1990-04-04;0"
    assert doc["source_id"] == "sp_municipal"
    assert doc["jurisdiction"] == "br.sp.municipal.sao_paulo"
    assert doc["doc_type"] == "lei_organica"
    assert str(doc["number"]) == "0"
    assert doc["date"] == "1990-04-04"
    assert doc["consolidated"] is True
    assert doc["status"] == "in_force"
    assert doc.get("availability") == "full_text"
    assert (
        doc.get("capture", {}).get("sha256")
        == _capture_entry("overlay/fixtures/raw/sp_municipal/sample.json")["sha256"]
    )

    art_nums = {a["number"] for a in doc["articles"]}
    assert {"1", "2", "5", "10", "13"}.issubset(art_nums)


def test_t1_f5_struck_text_and_editorial_notes_separated(repo_root: Path) -> None:
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    manifest = _load_sp_municipal_manifest(repo_root)

    docs = list(
        sp_municipal.parse(
            raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html"), manifest
        )
    )
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)

    struck_phrases = (
        "4.000 (quatro mil) bolsas-treinamento",
        "6.000 (seis mil) bolsas-treinamento",
        "R$ 897,50",
        "R$ 628,25",
        "R$ 1.346,25",
    )
    editorial_markers = (
        "Redação dada pela",
        "Incluído pela",
        "Entra em vigor em",
    )

    for art in doc["articles"]:
        op_text = art["text"]
        for phrase in struck_phrases:
            assert phrase not in op_text, f"Struck-through text {phrase!r} leaked into {art['number']}"
        for marker in editorial_markers:
            assert marker not in op_text, f"Editorial note {marker!r} leaked into {art['number']}"

    by_num = {a["number"]: a for a in doc["articles"]}
    assert "2, I" in by_num
    inciso = by_num["2, I"]
    assert any("17.854/2022" in note for note in inciso.get("editorial_notes", []))
    assert any("Entra em vigor em" in note for note in inciso.get("editorial_notes", []))
    assert any("R$ 897,50" in v["text"] for v in inciso.get("versions", []))

    # Also check LOM sample.json separates <del> and editorial annotations
    lom = list(sp_municipal.parse(raw_fixture_path("sp_municipal/sample.json"), manifest))[0]
    for art in lom["articles"]:
        normalized_art_text = " ".join(art["text"].split())
        assert "bandeira e o brasão" not in normalized_art_text
        assert "Redação dada pela" not in art["text"]
        assert "Incluído pela" not in art["text"]


def test_t1_f5_lei13392_art2_inciso_i_dl5_dl6_and_caput_isolation(repo_root: Path) -> None:
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    resolve_fn = getattr(sp_municipal, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("sp_municipal must export resolve_article_at(doc, article_num, as_of)")

    manifest = _load_sp_municipal_manifest(repo_root)
    dl5 = _dated_lookup("DL-5")
    dl6 = _dated_lookup("DL-6")

    consolidated_path = repo_root / dl5["capture_file"]
    docs = list(sp_municipal.parse(consolidated_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)

    assert doc["id"] == dl5["doc_id"] == dl6["doc_id"] == "urn:jl:sp_municipal:lei:2002-07-17;13392"
    assert doc["jurisdiction"] == "br.sp.municipal.sao_paulo"
    assert doc["date"] == "2002-07-17"
    assert doc["consolidated"] is True
    assert doc.get("availability") == "full_text"
    assert doc["capture"]["sha256"] == _capture_entry(dl5["capture_file"])["sha256"]

    res_dl5 = resolve_fn(doc, dl5["article"], dl5["as_of"])
    assert res_dl5["status"] == dl5["expected_status"] == "superseded"
    assert res_dl5["history"] == dl5["expected_history"] == "verified"
    assert res_dl5["evidence"] == dl5["expected_evidence"] == "publisher_note"
    assert dl5["expected_text_contains"] in res_dl5["text"]
    assert dl5["expected_text_excludes"] not in res_dl5["text"]

    res_dl6 = resolve_fn(doc, dl6["article"], dl6["as_of"])
    assert res_dl6["status"] == dl6["expected_status"] == "in_force"
    assert res_dl6["history"] == dl6["expected_history"] == "verified"
    assert res_dl6["evidence"] == dl6["expected_evidence"] == "commencement_clause"
    assert res_dl6["effective_from"] == "2023-01-01"
    assert res_dl6["effective_to"] is None
    assert dl6["expected_text_contains"] in res_dl6["text"]
    assert dl6["expected_text_excludes"] not in res_dl6["text"]

    # Caput "2" must remain isolated from inciso "2, I"
    caput_res = resolve_fn(doc, "2", dl6["as_of"])
    assert "bolsa-auxílio" in caput_res["text"]
    assert "R$ 1.000,00" not in caput_res["text"]
    assert "R$ 897,50" not in caput_res["text"]

    # Detail page paired with consolidated HTML must capture publication_date 2002-07-18 vs date 2002-07-17
    detail_path = raw_fixture_path("sp_municipal/lei13392_2002_detail.html")
    detail_docs = list(sp_municipal.parse(detail_path, manifest))
    assert len(detail_docs) == 1
    assert detail_docs[0]["date"] == "2002-07-17"
    assert detail_docs[0].get("publication_date") == "2002-07-18"


def test_t1_f5_three_bucket_ingest_idempotent_replay_and_cli_roundtrip(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
) -> None:
    core = import_target("overlay.ingest.core")
    import_target("overlay.ingest.parsers.sp_municipal")
    manifest = _load_sp_municipal_manifest(repo_root)

    lei_path = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    lei_urn = "urn:jl:sp_municipal:lei:2002-07-17;13392"
    manifest_local = {
        **manifest,
        "url": f"file://{lei_path}",
        "core_set": [lei_urn],
    }
    manifest_path = write_manifest_yaml(tmp_path, manifest_local, filename="sp_municipal_t1.yaml")

    exit1, rep1 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit1 == 0
    assert_three_bucket_invariants(rep1)
    assert rep1["full_text"] == 1
    assert rep1["failed"] == 0
    assert rep1["core_set_coverage"] == pytest.approx(1.0)

    stored = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "sp_municipal")}
    assert stored[lei_urn]["availability"] == "full_text"

    # Idempotent replay
    exit2, rep2 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit2 == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 0
    assert rep2["duplicate"] == 1

    # CLI roundtrip via run_overlay_cli on sp_municipal/sample.json
    cli_store = tmp_path / "cli_store"
    cli_store.mkdir()
    lom_path = raw_fixture_path("sp_municipal/sample.json")
    lom_urn = "urn:jl:sp_municipal:lei_organica:1990-04-04;0"
    cli_manifest = {
        **manifest,
        "url": f"file://{lom_path}",
        "core_set": [lom_urn],
    }
    cli_manifest_path = write_manifest_yaml(tmp_path, cli_manifest, filename="sp_municipal_cli.yaml")
    proc = run_overlay_cli(
        ["--manifest", str(cli_manifest_path), "--store-dir", str(cli_store)],
    )
    assert proc.returncode == 0, f"CLI failed: {proc.stderr}\n{proc.stdout}"
    cli_docs = read_jsonl_store(cli_store, "sp_municipal")
    assert any(d["id"] == lom_urn and d["availability"] == "full_text" for d in cli_docs)


def test_t1_f5_corpus_doc_projection_smoke(repo_root: Path) -> None:
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    manifest = _load_sp_municipal_manifest(repo_root)

    doc = list(
        sp_municipal.parse(
            raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html"), manifest
        )
    )[0]
    projected_articles = []
    for art in doc["articles"]:
        if art.get("versions"):
            projected_articles.append(
                {
                    "num": art["number"],
                    "versions": [
                        {
                            "date_debut": v["effective_from"],
                            "date_fin": v["effective_to"],
                            "status": v["status"],
                            "texte": v["text"],
                        }
                        for v in art["versions"]
                    ],
                }
            )
        else:
            projected_articles.append({"num": art["number"], "texte": art["text"]})

    corpus_doc = {
        "text_uid": doc["id"],
        "source": doc["source_id"],
        "jurisdiction": "BR",
        "language": "pt",
        "title": doc["title"],
        "nature": doc["doc_type"],
        "date_texte": doc["date"],
        "source_url": doc["source_url"],
        "source_asof": doc["fetched_at"][:10],
        "articles": projected_articles,
    }
    validate_corpus_doc(corpus_doc)
