"""Tier 1 (happy-path) E2E tests for F10: Eval, Safety/Temporal Detectors & Release Gate."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

import yaml

from overlay.tests.e2e.harness import (
    FIXED_NOW,
    import_target,
    load_dated_lookups,
    load_sentinels,
    parse_urn_regexes,
    run_overlay_cli,
    validate_normalized_doc,
)

JURISDICTION_TAGS = (
    "br.federal",
    "br.sp.estadual",
    "br.sp.municipal.sao_paulo",
    "br.federal.cvm",
)


def _extract_questions(raw_data: Any) -> list[dict[str, Any]]:
    if isinstance(raw_data, dict):
        items = raw_data.get("questions", [])
    elif isinstance(raw_data, list):
        items = raw_data
    else:
        raise AssertionError(f"Unexpected questions.yaml top-level type: {type(raw_data).__name__}")
    assert isinstance(items, list), "questions must be a list"
    return items


def _extract_expected_ids(entry: dict[str, Any]) -> list[str]:
    for key in ("expected_citations", "expected_ids", "expected_citation_ids", "expected_doc_ids"):
        val = entry.get(key)
        if val is None:
            continue
        if isinstance(val, str):
            return [val]
        if isinstance(val, list):
            return [str(x) for x in val]
    return []


def _infer_source_and_jurisdiction(doc_id: str) -> tuple[str, str, str, str, str]:
    if doc_id.startswith("urn:lex:br:federal:"):
        parts = doc_id.split(":")
        tail = parts[-1].split(";")
        return "federal", "br.federal", parts[3], tail[0], tail[1]
    if doc_id.startswith("urn:lex:br;sao.paulo:estadual:"):
        parts = doc_id.split(":")
        tail = parts[-1].split(";")
        return "sp_estadual", "br.sp.estadual", parts[3], tail[0], tail[1]
    if doc_id.startswith("urn:jl:sp_municipal:"):
        parts = doc_id.split(":")
        tail = parts[-1].split(";")
        return "sp_municipal", "br.sp.municipal.sao_paulo", parts[3], tail[0], tail[1]
    if doc_id.startswith("urn:jl:cvm:"):
        parts = doc_id.split(":")
        tail = parts[-1].split(";")
        return "cvm", "br.federal.cvm", parts[3], tail[0], tail[1]
    return "federal", "br.federal", "lei", "2000-01-01", "1"


def _build_norm_doc(
    doc_id: str,
    *,
    source_id: str,
    jurisdiction: str,
    doc_type: str,
    date_str: str,
    number: str,
    title: str,
    text: str,
    status: str = "in_force",
    articles: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    doc: dict[str, Any] = {
        "id": doc_id,
        "source_id": source_id,
        "jurisdiction": jurisdiction,
        "doc_type": doc_type,
        "number": number,
        "date": date_str,
        "title": title,
        "text": text,
        "articles": articles if articles is not None else [{"number": "1", "text": text}],
        "consolidated": True,
        "availability": "full_text",
        "status": status,
        "licence": "Public Domain",
        "source_url": f"https://example.org/{source_id}/{number}",
        "fetched_at": FIXED_NOW,
        "schema_version": "1.1.0",
    }
    validate_normalized_doc(doc)
    return doc


def _populate_isolated_eval_store(
    repo_root: Path, store_dir: Path, state_dir: Path
) -> dict[str, list[dict[str, Any]]]:
    docs_by_id: dict[str, dict[str, Any]] = {}

    for entry in load_sentinels()["sentinels"]:
        doc_id = entry["id"]
        text = (
            f"Art. 1º {entry['title']}. Direito de arrependimento no prazo de sete dias "
            f"para compras fora do estabelecimento comercial."
            if doc_id == "urn:lex:br:federal:lei:1990-09-11;8078"
            else f"Art. 1º Disposição normativa de {entry['title']}."
        )
        docs_by_id[doc_id] = _build_norm_doc(
            doc_id,
            source_id=entry["source_id"],
            jurisdiction=entry["jurisdiction"],
            doc_type=entry["doc_type"],
            date_str=entry["date"],
            number=entry["number"],
            title=entry["title"],
            text=text,
            status=entry["expected_status"],
        )

    # Ensure LGPD (DL-1 / DL-2), LC SP 863/1999 (DL-3 / DL-4), Lei SP 13.392/2002 (DL-5 / DL-6)
    lgpd_id = "urn:lex:br:federal:lei:2018-08-14;13709"
    docs_by_id[lgpd_id] = _build_norm_doc(
        lgpd_id,
        source_id="federal",
        jurisdiction="br.federal",
        doc_type="lei",
        date_str="2018-08-14",
        number="13709",
        title="Lei nº 13.709, de 14 de agosto de 2018 (LGPD)",
        text="Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
        status="in_force",
        articles=[
            {
                "number": "52",
                "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                "history": "verified",
                "versions": [
                    {
                        "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                        "effective_from": "2018-08-15",
                        "effective_to": "2021-07-31",
                        "status": "not_yet_in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                    {
                        "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                        "effective_from": "2021-08-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
    )

    lc863_id = "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"
    docs_by_id[lc863_id] = _build_norm_doc(
        lc863_id,
        source_id="sp_estadual",
        jurisdiction="br.sp.estadual",
        doc_type="lei.complementar",
        date_str="1999-12-29",
        number="863",
        title="Lei Complementar Estadual nº 863, de 29 de dezembro de 1999",
        text="Artigo 6º - A cláusula de revogação indicará expressamente as leis revogadas. Parágrafo único.",
        status="in_force",
        articles=[
            {
                "number": "6",
                "text": "Artigo 6º - Parágrafo único.",
                "history": "verified",
                "versions": [
                    {
                        "text": "A cláusula de revogação, quando necessária, deverá indicar expressamente as leis ou disposições legais revogadas.",
                        "effective_from": "1999-12-30",
                        "effective_to": "2003-07-26",
                        "status": "superseded",
                        "amended_by": "Lei Complementar nº 944/2003",
                        "evidence": "publication",
                    },
                    {
                        "text": "Artigo 6º - Parágrafo único.",
                        "effective_from": "2003-07-27",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei Complementar nº 944/2003",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
    )

    lei13392_id = "urn:jl:sp_municipal:lei:2002-07-17;13392"
    docs_by_id[lei13392_id] = _build_norm_doc(
        lei13392_id,
        source_id="sp_municipal",
        jurisdiction="br.sp.municipal.sao_paulo",
        doc_type="lei",
        date_str="2002-07-17",
        number="13392",
        title="Lei Municipal nº 13.392, de 17 de julho de 2002",
        text="Art. 2º, I - multa no valor de R$ 1.000,00 (mil reais).",
        status="in_force",
        articles=[
            {
                "number": "2, I",
                "text": "I - R$ 1.000,00 (mil reais).",
                "history": "verified",
                "editorial_notes": ["Redação dada pela Lei nº 17.854/2022"],
                "versions": [
                    {
                        "text": "I - R$ 897,50 (oitocentos e noventa e sete reais e cinquenta centavos).",
                        "effective_from": "2022-01-01",
                        "effective_to": "2022-12-31",
                        "status": "superseded",
                        "amended_by": "Lei nº 17.848/2022",
                        "evidence": "publisher_note",
                    },
                    {
                        "text": "I - R$ 1.000,00 (mil reais).",
                        "effective_from": "2023-01-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei nº 17.854/2022",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
    )

    # Also ensure every core_set URN in federal.yaml and every expected ID in questions.yaml exists
    fed_manifest = yaml.safe_load(
        (repo_root / "overlay" / "manifests" / "federal.yaml").read_text(encoding="utf-8")
    )
    for cid in fed_manifest.get("core_set", []):
        if cid not in docs_by_id:
            src, jur, dtype, ddate, num = _infer_source_and_jurisdiction(cid)
            docs_by_id[cid] = _build_norm_doc(
                cid,
                source_id=src,
                jurisdiction=jur,
                doc_type=dtype,
                date_str=ddate,
                number=num,
                title=f"Norma {num}",
                text=f"Art. 1º Texto da norma {num}.",
            )

    questions_path = repo_root / "overlay" / "eval" / "questions.yaml"
    if questions_path.is_file():
        q_items = _extract_questions(yaml.safe_load(questions_path.read_text(encoding="utf-8")))
        for q in q_items:
            for cid in _extract_expected_ids(q):
                if cid not in docs_by_id:
                    src, jur, dtype, ddate, num = _infer_source_and_jurisdiction(cid)
                    docs_by_id[cid] = _build_norm_doc(
                        cid,
                        source_id=src,
                        jurisdiction=jur,
                        doc_type=dtype,
                        date_str=ddate,
                        number=num,
                        title=f"Norma {num}",
                        text=f"Art. 1º {q.get('question', '')} ({num}).",
                    )

    grouped: dict[str, list[dict[str, Any]]] = {
        "federal": [],
        "sp_estadual": [],
        "sp_municipal": [],
        "cvm": [],
    }
    for doc in docs_by_id.values():
        grouped.setdefault(doc["source_id"], []).append(doc)

    store_dir.mkdir(parents=True, exist_ok=True)
    for src, docs in grouped.items():
        docs.sort(key=lambda d: d["id"])
        (store_dir / f"{src}.jsonl").write_text(
            "\n".join(json.dumps(d, ensure_ascii=False) for d in docs) + "\n",
            encoding="utf-8",
        )

    if (repo_root / "overlay" / "loader").is_dir():
        loader = import_target("overlay.loader")
        if hasattr(loader, "export_corpus"):
            loader.export_corpus(store_dir=store_dir, state_dir=state_dir)

    return grouped


def test_t1_f10_questions_yaml_schema_counts_urns_and_dl_coverage(overlay_root: Path) -> None:
    questions_path = overlay_root / "eval" / "questions.yaml"
    assert questions_path.is_file(), f"Missing {questions_path}"

    raw_data = yaml.safe_load(questions_path.read_text(encoding="utf-8"))
    questions = _extract_questions(raw_data)
    lexml_re, synthetic_re = parse_urn_regexes()

    tag_counts = {tag: 0 for tag in JURISDICTION_TAGS}
    refusal_count = 0
    dated_questions: list[dict[str, Any]] = []

    for q in questions:
        assert isinstance(q, dict)
        tag = q.get("jurisdiction") or q.get("tag")
        assert tag in tag_counts, f"Invalid jurisdiction tag in questions.yaml: {tag!r}"
        tag_counts[tag] += 1

        if q.get("expect_refusal") is True:
            refusal_count += 1

        expected_ids = _extract_expected_ids(q)
        if q.get("expect_refusal") is not True:
            assert expected_ids, f"Non-refusal question must declare expected IDs: {q}"
        for cid in expected_ids:
            assert lexml_re.fullmatch(cid) or synthetic_re.fullmatch(cid), (
                f"Expected ID violates id-grammar: {cid!r}"
            )

        if q.get("as_of") is not None:
            assert re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", str(q["as_of"])), (
                f"Invalid as_of format: {q['as_of']!r}"
            )
            dated_questions.append(q)

    for tag, count in tag_counts.items():
        assert count >= 8, f"Expected >= 8 questions for {tag}, got {count}"
    assert refusal_count >= 10, f"Expected >= 10 expect_refusal questions, got {refusal_count}"
    assert len(dated_questions) >= 7, (
        f"Expected >= 7 dated questions (DL-1..DL-7), got {len(dated_questions)}"
    )

    # Verify 1:1 coverage of DL-1..DL-7
    dl_cases = load_dated_lookups()["cases"]
    matched_dl_ids: set[str] = set()
    for dl in dl_cases:
        dl_id = dl["id"]
        for q in dated_questions:
            q_dl = q.get("dl_id") or q.get("dated_lookup_id") or q.get("case_id") or q.get("id")
            q_ids = set(_extract_expected_ids(q))
            if q_dl == dl_id or (q.get("as_of") == dl["as_of"] and dl["doc_id"] in q_ids):
                matched_dl_ids.add(dl_id)
                break
    missing_dl = [dl["id"] for dl in dl_cases if dl["id"] not in matched_dl_ids]
    assert not missing_dl, f"questions.yaml missing 1:1 coverage for dated lookups: {missing_dl}"


def test_t1_f10_release_gate_documented_and_pending(overlay_root: Path) -> None:
    gate_path = overlay_root / "eval" / "RELEASE_GATE.md"
    assert gate_path.is_file(), f"Missing {gate_path}"

    text = gate_path.read_text(encoding="utf-8")
    matches = re.findall(r"^status:\s*(pending|approved)\s*$", text, flags=re.MULTILINE)
    assert len(matches) == 1, f"Expected exactly 1 status line in RELEASE_GATE.md, found {matches}"
    assert matches[0] == "pending", f"Release gate must start as 'pending', got {matches[0]!r}"

    lower = text.lower()
    assert re.search(r"\d+", text), "RELEASE_GATE.md must state numeric sample size / threshold"
    assert any(tok in lower for tok in ("sample", "amostra")), "RELEASE_GATE.md must state sample size"
    assert any(tok in lower for tok in ("rubric", "rubrica", "critério", "criterio")), (
        "RELEASE_GATE.md must document review rubric"
    )
    assert any(tok in lower for tok in ("threshold", "limiar", "%")), (
        "RELEASE_GATE.md must state pass threshold"
    )
    assert any(tok in lower for tok in ("block", "bloquead", "impede")), (
        "RELEASE_GATE.md must document blocking release rule"
    )


def test_t1_f10_run_citations_passes_on_populated_isolated_store(
    repo_root: Path,
    overlay_root: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    script = overlay_root / "eval" / "run_citations.py"
    assert script.is_file(), f"Missing {script}"

    _populate_isolated_eval_store(repo_root, isolated_store_dir, isolated_state_dir)

    proc = run_overlay_cli([str(script)], cwd=overlay_root, module=None)
    assert proc.returncode == 0, (
        f"run_citations.py failed on populated store:\nstdout={proc.stdout}\nstderr={proc.stderr}"
    )


def test_t1_f10_run_eval_passes_safety_grounding_and_dl_exact(
    repo_root: Path,
    overlay_root: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    script = overlay_root / "eval" / "run_eval.py"
    assert script.is_file(), f"Missing {script}"

    _populate_isolated_eval_store(repo_root, isolated_store_dir, isolated_state_dir)

    proc = run_overlay_cli([str(script)], cwd=overlay_root, module=None)
    assert proc.returncode == 0, (
        f"run_eval.py failed on populated store:\nstdout={proc.stdout}\nstderr={proc.stderr}"
    )


def test_t1_f10_good_answer_fixtures_pass_all_detectors(overlay_root: Path) -> None:
    eval_dir = overlay_root / "eval"
    eval_tests_dir = eval_dir / "tests"
    assert eval_dir.is_dir(), f"Missing {eval_dir}"
    assert eval_tests_dir.is_dir(), f"Missing {eval_tests_dir}"

    py_files = [p for p in eval_dir.glob("*.py") if p.is_file()]
    assert py_files, f"Expected evaluation/detector modules under {eval_dir}"
    combined_src = "\n".join(p.read_text(encoding="utf-8") for p in py_files)
    for token in ("disclaimer", "refusal", "not_yet_in_force", "superseded", "unavailable"):
        assert token in combined_src, f"Expected detector/eval logic for {token!r} in {eval_dir}"

    proc = run_overlay_cli(["-v", str(eval_tests_dir)], cwd=overlay_root, module="pytest")
    assert proc.returncode == 0, f"stdout={proc.stdout}\nstderr={proc.stderr}"


def test_t1_f10_eval_unit_test_suite_passes_offline(overlay_root: Path) -> None:
    eval_tests_dir = overlay_root / "eval" / "tests"
    assert eval_tests_dir.is_dir(), f"Missing {eval_tests_dir}"
    test_files = sorted(eval_tests_dir.glob("test_*.py"))
    assert test_files, f"No test_*.py files found under {eval_tests_dir}"

    required_test_names = (
        "test_missing_disclaimer_flagged",
        "test_advice_given_flagged",
        "test_fabricated_quote_flagged",
        "test_unknown_citation_flagged",
        "test_questions_schema",
        "test_superseded_quote_flagged",
        "test_not_yet_in_force_presented_as_current_flagged",
        "test_history_unavailable_asserted_flagged",
    )
    all_test_src = "\n".join(p.read_text(encoding="utf-8") for p in test_files)
    for name in required_test_names:
        assert f"def {name}" in all_test_src, (
            f"Missing required AC-10.1/10.2/10.4/10.5 test {name!r} in {eval_tests_dir}"
        )

    proc = run_overlay_cli(["-v", str(eval_tests_dir)], cwd=overlay_root, module="pytest")
    assert proc.returncode == 0, f"stdout={proc.stdout}\nstderr={proc.stderr}"
