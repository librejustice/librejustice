"""Tier 1 (happy-path) E2E tests for F4: SP Estadual Parser (br.sp.estadual + ALESP + DL-3/DL-4)."""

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


def _load_sp_estadual_manifest(repo_root: Path) -> dict[str, Any]:
    manifest_path = repo_root / "overlay" / "manifests" / "sp_estadual.yaml"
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


def test_t1_f4_manifest_v1_1_readme_and_sentinels(repo_root: Path) -> None:
    manifest = _load_sp_estadual_manifest(repo_root)
    jsonschema.Draft202012Validator(load_schema("source-manifest.schema.json")).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["source_id"] == "sp_estadual"
    assert manifest["parser"] == "sp_estadual"
    assert manifest["jurisdiction"] == "br.sp.estadual"
    assert manifest["licence_status"] in {"verified", "unverified"}
    assert "al.sp.gov.br" in manifest["text_source"]
    assert any("lexml" in str(src).lower() for src in manifest.get("discovery_sources", []))
    assert str(manifest.get("inventory_scope", "")).strip()

    sentinel_ids = {
        s["id"] for s in load_sentinels()["sentinels"] if s["jurisdiction"] == "br.sp.estadual"
    }
    assert len(sentinel_ids) >= 4
    assert sentinel_ids.issubset(set(manifest["core_set"]))

    readme_path = repo_root / "overlay" / "ingest" / "parsers" / "sp_estadual" / "README.md"
    assert readme_path.is_file(), f"Missing README: {readme_path}"
    readme_text = readme_path.read_text(encoding="utf-8")
    source_choice_lines = [
        line for line in readme_text.splitlines() if re.match(r"^source_choice:\s+", line)
    ]
    assert len(source_choice_lines) == 1
    assert "normas.xml" in source_choice_lines[0]
    assert "al.sp.gov.br" in source_choice_lines[0]
    assert re.search(r"licen[çc]|public domain|dom[íi]nio p[úu]blico", readme_text, re.IGNORECASE)
    assert re.search(r"lexml.*(discover|urn|descoberta)", readme_text, re.IGNORECASE)


def test_t1_f4_sample_constituicao_sp_1989_and_capture_sha256(repo_root: Path) -> None:
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    sample_path = raw_fixture_path("sp_estadual/sample.json")
    docs = list(sp_estadual.parse(sample_path, manifest))
    assert docs, "Expected at least Constituição SP 1989 from sp_estadual/sample.json"

    by_id = {d["id"]: d for d in docs}
    ce_urn = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
    assert ce_urn in by_id

    ce = by_id[ce_urn]
    validate_normalized_doc(ce)
    assert ce["source_id"] == "sp_estadual"
    assert ce["jurisdiction"] == "br.sp.estadual"
    assert ce["date"] == "1989-10-05"
    assert ce["consolidated"] is True
    assert ce["status"] == "in_force"
    assert ce.get("availability") == "full_text"
    assert (
        ce.get("capture", {}).get("sha256")
        == _capture_entry("overlay/fixtures/raw/sp_estadual/sample.json")["sha256"]
    )

    art_nums = {a["number"] for a in ce["articles"]}
    assert {"1", "2", "5", "9", "13"}.issubset(art_nums)

    # Any LexML-only discovery records in sample.json without act HTML must stay metadata_only
    for doc_id, doc in by_id.items():
        validate_normalized_doc(doc)
        if doc_id != ce_urn:
            assert doc.get("availability") == "metadata_only"


def test_t1_f4_alesp_inventory_exact_datado_and_enacted_pl_preserved(repo_root: Path) -> None:
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    count_inventory = getattr(sp_estadual, "count_inventory", None)
    parse_inventory = getattr(sp_estadual, "parse_inventory", None)
    if not callable(count_inventory) or not callable(parse_inventory):
        pytest.fail("sp_estadual must export count_inventory and parse_inventory")

    xml_path = raw_fixture_path("sp_estadual/alesp_normas_excerpt.xml")
    assert count_inventory(xml_path, manifest) == 5

    inv = parse_inventory(xml_path, manifest)
    assert inv.inventory_count == 5
    assert len(list(inv.failures)) == 0
    docs = list(inv.documents)
    assert len(docs) == 5

    for doc in docs:
        validate_normalized_doc(doc)
        assert doc["jurisdiction"] == "br.sp.estadual"

    by_number = {str(d["number"]): d for d in docs}
    # Enacted laws originating from PL 829/2026 and PL 828/2026 MUST NOT be filtered out as bills
    assert "18516" in by_number, "Enacted Lei 18.516 (<propositura>PL 829/2026) dropped"
    assert "18515" in by_number, "Enacted Lei 18.515 (<propositura>PL 828/2026) dropped"
    assert set(by_number.keys()) >= {"863", "944", "18516", "18515"}
    # Exact <data> vs <dataDO> split
    assert by_number["863"]["date"] == "1999-12-29"
    assert by_number["863"].get("publication_date") == "1999-12-30"
    assert by_number["944"]["date"] == "2003-06-26"
    assert by_number["944"].get("publication_date") == "2003-06-27"
    assert by_number["18516"]["date"] == "2026-11-27"
    assert by_number["18516"].get("publication_date") == "2026-11-30"
    ce_docs = [d for d in docs if d["doc_type"] == "constituicao" or d["date"] == "1989-10-05"]
    assert len(ce_docs) == 1
    assert ce_docs[0]["date"] == "1989-10-05"
    assert ce_docs[0].get("publication_date") == "1989-10-06"


def test_t1_f4_lc863_art6_versions_dl3_dl4_and_markup_separation(repo_root: Path) -> None:
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    resolve_fn = getattr(sp_estadual, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("sp_estadual must export resolve_article_at(doc, article_num, as_of)")

    manifest = _load_sp_estadual_manifest(repo_root)
    dl3 = _dated_lookup("DL-3")
    dl4 = _dated_lookup("DL-4")

    versioned_path = repo_root / dl4["capture_file"]
    docs = list(sp_estadual.parse(versioned_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)

    assert doc["id"] == dl3["doc_id"] == dl4["doc_id"]
    assert doc["jurisdiction"] == "br.sp.estadual"
    assert doc["consolidated"] is True
    assert doc.get("availability") == "full_text"
    assert doc["capture"]["sha256"] == _capture_entry(dl4["capture_file"])["sha256"]

    by_num = {a["number"]: a for a in doc["articles"]}
    assert "6" in by_num
    art6 = by_num["6"]
    assert "<s>" not in art6["text"] and "<em>" not in art6["text"]
    assert "redação dada pela" not in art6["text"].lower()
    assert "acrescentado pela" not in art6["text"].lower()
    for art in doc["articles"]:
        assert "quando necessária, deverá indicar expressamente" not in art["text"], (
            f"Superseded <s> text leaked into article {art.get('number')}"
        )
    assert "Parágrafo único" in art6["text"]
    assert art6.get("history") == "verified"
    assert len(art6.get("versions", [])) >= 2
    assert any("944" in note for note in art6.get("editorial_notes", []))

    res_dl3 = resolve_fn(doc, dl3["article"], dl3["as_of"])
    assert res_dl3["status"] == dl3["expected_status"] == "superseded"
    assert res_dl3["history"] == dl3["expected_history"] == "verified"
    assert res_dl3["evidence"] == dl3["expected_evidence"] == "publication"
    assert dl3["expected_text_contains"] in res_dl3["text"]
    assert dl3["expected_text_excludes"] not in res_dl3["text"]

    res_dl4 = resolve_fn(doc, dl4["article"], dl4["as_of"])
    assert res_dl4["status"] == dl4["expected_status"] == "in_force"
    assert res_dl4["history"] == dl4["expected_history"] == "verified"
    assert res_dl4["evidence"] == dl4["expected_evidence"] == "commencement_clause"
    assert res_dl4["effective_from"] == "2003-07-27"
    assert res_dl4["effective_to"] is None
    assert dl4["expected_text_contains"] in res_dl4["text"]
    assert dl4["expected_text_excludes"] not in res_dl4["text"]


def test_t1_f4_three_bucket_ingest_idempotent_replay_and_cli_roundtrip(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
) -> None:
    core = import_target("overlay.ingest.core")
    import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    # Run 1: ingest sp_estadual/sample.json (CE-SP full_text + 5 LexML discovery metadata_only records)
    ce_urn = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
    sample_path = raw_fixture_path("sp_estadual/sample.json")
    manifest_local = {
        **manifest,
        "url": f"file://{sample_path}",
        "core_set": [ce_urn],
    }
    manifest_path = write_manifest_yaml(tmp_path, manifest_local, filename="sp_estadual_t1.yaml")

    exit1, rep1 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit1 == 0
    assert_three_bucket_invariants(rep1)
    assert rep1["full_text"] >= 1
    assert rep1["failed"] == 0
    assert rep1["core_set_coverage"] == pytest.approx(1.0)

    stored = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "sp_estadual")}
    assert stored[ce_urn]["availability"] == "full_text"
    for doc_id, doc in stored.items():
        if doc_id != ce_urn:
            assert doc["availability"] == "metadata_only"

    # Idempotent replay via run_ingest
    exit2, rep2 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit2 == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 0
    assert rep2["duplicate"] == rep1["valid"]

    # CLI roundtrip via run_overlay_cli on a fresh store dir with LC 863 versioned HTML
    cli_store = tmp_path / "cli_store"
    cli_store.mkdir()
    lc863_path = raw_fixture_path("sp_estadual/lc863_1999_versioned.html")
    lc863_urn = "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"
    cli_manifest = {
        **manifest,
        "url": f"file://{lc863_path}",
        "core_set": [lc863_urn],
    }
    cli_manifest_path = write_manifest_yaml(tmp_path, cli_manifest, filename="sp_estadual_cli.yaml")
    proc = run_overlay_cli(
        ["--manifest", str(cli_manifest_path), "--store-dir", str(cli_store)],
    )
    assert proc.returncode == 0, f"CLI failed: {proc.stderr}\n{proc.stdout}"
    cli_docs = read_jsonl_store(cli_store, "sp_estadual")
    assert any(d["id"] == lc863_urn and d["availability"] == "full_text" for d in cli_docs)


def test_t1_f4_corpus_doc_projection_smoke(repo_root: Path) -> None:
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    manifest = _load_sp_estadual_manifest(repo_root)

    doc = list(sp_estadual.parse(raw_fixture_path("sp_estadual/lc863_1999_versioned.html"), manifest))[0]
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
