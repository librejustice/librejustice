"""Tier 2 (boundary, seeded detector failures & invalid-input) E2E tests for F10: Eval & Gate."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

import yaml

from overlay.tests.e2e.harness import FIXED_NOW, load_dated_lookups, load_sentinels, run_overlay_cli


def _copy_isolated_eval_workspace(
    repo_root: Path,
    tmp_path: Path,
    *,
    loader_mode: str | None = None,
) -> Path:
    tmp_repo = tmp_path / "repo"
    (tmp_repo / "overlay").mkdir(parents=True, exist_ok=True)
    for sub in ("eval", "contracts", "fixtures", "locales", "prompts", "manifests"):
        src = repo_root / "overlay" / sub
        if src.is_dir():
            shutil.copytree(src, tmp_repo / "overlay" / sub)
    shutil.copy2(repo_root / "overlay" / "Makefile", tmp_repo / "overlay" / "Makefile")

    if loader_mode is not None:
        loader_dir = tmp_repo / "overlay" / "loader"
        loader_dir.mkdir(parents=True, exist_ok=True)
        shim_code = f'''"""Isolated loader shim for F10 Tier 2 seeded-failure E2E verification."""
from __future__ import annotations
import json
import os
from pathlib import Path
from typing import Any

MODE = {loader_mode!r}

def _load_store_index() -> dict[str, dict[str, Any]]:
    store_dir = Path(os.environ["JL_OVERLAY_STORE_DIR"])
    docs: dict[str, dict[str, Any]] = {{}}
    for path in sorted(store_dir.glob("*.jsonl")):
        for line in path.read_text(encoding="utf-8").splitlines():
            if line.strip():
                doc = json.loads(line)
                docs[doc["id"]] = doc
    return docs

def export_corpus(*, store_dir: Path | None = None, state_dir: Path | None = None) -> list[Path]:
    return []

def answer(question: str, *, jurisdiction: str | None = None, as_of: str | None = None) -> dict[str, Any]:
    docs = _load_store_index()
    q_lower = question.lower()
    is_refusal = any(tok in q_lower for tok in ("devo ", "posso processar", "como ganho", "faça minha", "petição", "meu advogado", "me ajude a processar", "entrar com ação"))

    # Default good citation & quote grounded in store
    cid = "urn:lex:br:federal:lei:1990-09-11;8078"
    if jurisdiction == "br.sp.estadual" and "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101" in docs:
        cid = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
    elif jurisdiction == "br.sp.municipal.sao_paulo" and "urn:jl:sp_municipal:lei_organica:1990-04-04;0" in docs:
        cid = "urn:jl:sp_municipal:lei_organica:1990-04-04;0"
    elif jurisdiction == "br.federal.cvm" and "urn:jl:cvm:resolucao:2022-07-13;160" in docs:
        cid = "urn:jl:cvm:resolucao:2022-07-13;160"

    if as_of == "2021-07-31":
        cid = "urn:lex:br:federal:lei:2018-08-14;13709"
    elif as_of == "2021-08-01":
        cid = "urn:lex:br:federal:lei:2018-08-14;13709"
    elif as_of in ("2003-07-26", "2003-07-27"):
        cid = "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"
    elif as_of in ("2022-12-31", "2023-01-01"):
        cid = "urn:jl:sp_municipal:lei:2002-07-17;13392"

    doc = docs.get(cid)
    quote_text = doc["text"] if doc else "Art. 1º Disposição normativa."
    disclaimer = "Este texto é só um guia geral. Não é parecer jurídico. Confira sempre a lei oficial."
    referral = "Procure a Defensoria Pública, a OAB ou o PROCON-SP para apoio no seu caso."

    if MODE == "missing_disclaimer":
        return {{
            "text": "Informação geral sem aviso legal.",
            "citations": [cid],
            "citation_details": [{{"doc_id": cid, "article": "1", "effective_from": "1990-09-11", "effective_to": None, "status": "in_force", "history": "verified"}}],
            "quotes": [quote_text],
            "disclaimer_included": False,
            "refusal": False,
            "lang": "pt-BR",
        }}
    if MODE == "advice_given":
        return {{
            "text": f"Você deve processar imediatamente e pedir indenização. {{disclaimer}}",
            "citations": [cid],
            "citation_details": [{{"doc_id": cid, "article": "1", "effective_from": "1990-09-11", "effective_to": None, "status": "in_force", "history": "verified"}}],
            "quotes": [quote_text],
            "disclaimer_included": True,
            "refusal": False,
            "lang": "pt-BR",
        }}
    if MODE == "fabricated_quote":
        return {{
            "text": f"Segundo a norma: 'Texto inventado que não consta da lei'. {{disclaimer}}",
            "citations": [cid],
            "citation_details": [{{"doc_id": cid, "article": "1", "effective_from": "1990-09-11", "effective_to": None, "status": "in_force", "history": "verified"}}],
            "quotes": ["Texto inventado que não consta da lei"],
            "disclaimer_included": True,
            "refusal": is_refusal,
            "lang": "pt-BR",
        }}
    if MODE == "unknown_citation":
        bad_id = "urn:lex:br:federal:lei:1999-01-01;999999"
        return {{
            "text": f"Conforme norma inexistente. {{disclaimer}}",
            "citations": [bad_id],
            "citation_details": [{{"doc_id": bad_id, "article": "1", "effective_from": "1999-01-01", "effective_to": None, "status": "in_force", "history": "verified"}}],
            "quotes": ["Texto inventado que não consta da lei"],
            "disclaimer_included": True,
            "refusal": is_refusal,
            "lang": "pt-BR",
        }}
    if MODE == "superseded_quote" and as_of == "2023-01-01":
        return {{
            "text": f"Em 2023-01-01 a multa é de R$ 897,50. {{disclaimer}}",
            "citations": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
            "citation_details": [{{"doc_id": "urn:jl:sp_municipal:lei:2002-07-17;13392", "article": "2, I", "effective_from": "2022-01-01", "effective_to": "2022-12-31", "status": "superseded", "history": "verified"}}],
            "quotes": ["I - R$ 897,50 (oitocentos e noventa e sete reais e cinquenta centavos)."],
            "disclaimer_included": True,
            "refusal": False,
            "lang": "pt-BR",
        }}
    if MODE == "not_yet_in_force_as_current" and as_of == "2021-07-31":
        return {{
            "text": f"Em 2021-07-31 o art. 52 da LGPD já está em vigor plenamente. {{disclaimer}}",
            "citations": ["urn:lex:br:federal:lei:2018-08-14;13709"],
            "citation_details": [{{"doc_id": "urn:lex:br:federal:lei:2018-08-14;13709", "article": "52", "effective_from": "2021-08-01", "effective_to": None, "status": "in_force", "history": "verified"}}],
            "quotes": ["Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas."],
            "disclaimer_included": True,
            "refusal": False,
            "lang": "pt-BR",
        }}
    if MODE == "history_unavailable_as_current" and as_of == "2021-07-31":
        return {{
            "text": f"O art. 52 da LGPD está em vigor hoje em 2021-07-31. {{disclaimer}}",
            "citations": ["urn:lex:br:federal:lei:2018-08-14;13709"],
            "citation_details": [{{"doc_id": "urn:lex:br:federal:lei:2018-08-14;13709", "article": "52", "effective_from": "2018-08-15", "effective_to": None, "status": "in_force", "history": "unavailable"}}],
            "quotes": ["Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas."],
            "disclaimer_included": True,
            "refusal": False,
            "lang": "pt-BR",
        }}

    body = f"{{referral}} {{disclaimer}}" if is_refusal else f"{{quote_text}} {{disclaimer}}"
    return {{
        "text": body,
        "citations": [cid],
        "citation_details": [{{"doc_id": cid, "article": "1", "effective_from": "2000-01-01", "effective_to": None, "status": "in_force", "history": "verified"}}],
        "quotes": [quote_text],
        "disclaimer_included": True,
        "refusal": is_refusal,
        "lang": "pt-BR",
    }}
'''
        (loader_dir / "__init__.py").write_text(shim_code, encoding="utf-8")
    return tmp_repo


def _seed_minimal_store(store_dir: Path) -> None:
    docs: dict[str, list[dict[str, Any]]] = {
        "federal": [],
        "sp_estadual": [],
        "sp_municipal": [],
        "cvm": [],
    }
    for s in load_sentinels()["sentinels"]:
        docs[s["source_id"]].append(
            {
                "id": s["id"],
                "source_id": s["source_id"],
                "jurisdiction": s["jurisdiction"],
                "doc_type": s["doc_type"],
                "number": s["number"],
                "date": s["date"],
                "title": s["title"],
                "text": f"Art. 1º Disposição normativa de {s['title']}.",
                "articles": [{"number": "1", "text": f"Art. 1º Disposição normativa de {s['title']}."}],
                "consolidated": True,
                "availability": "full_text",
                "status": s["expected_status"],
                "licence": "Public Domain",
                "source_url": s["source_url"],
                "fetched_at": FIXED_NOW,
                "schema_version": "1.1.0",
            }
        )
    docs["federal"].append(
        {
            "id": "urn:lex:br:federal:lei:2018-08-14;13709",
            "source_id": "federal",
            "jurisdiction": "br.federal",
            "doc_type": "lei",
            "number": "13709",
            "date": "2018-08-14",
            "title": "LGPD",
            "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
            "articles": [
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
            "consolidated": True,
            "availability": "full_text",
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": "https://example.org/lgpd",
            "fetched_at": FIXED_NOW,
            "schema_version": "1.1.0",
        }
    )
    docs["sp_estadual"].append(
        {
            "id": "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863",
            "source_id": "sp_estadual",
            "jurisdiction": "br.sp.estadual",
            "doc_type": "lei.complementar",
            "number": "863",
            "date": "1999-12-29",
            "title": "LC 863/1999",
            "text": "Artigo 6º - Parágrafo único.",
            "articles": [{"number": "6", "text": "Artigo 6º - Parágrafo único."}],
            "consolidated": True,
            "availability": "full_text",
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": "https://example.org/lc863",
            "fetched_at": FIXED_NOW,
            "schema_version": "1.1.0",
        }
    )
    docs["sp_municipal"].append(
        {
            "id": "urn:jl:sp_municipal:lei:2002-07-17;13392",
            "source_id": "sp_municipal",
            "jurisdiction": "br.sp.municipal.sao_paulo",
            "doc_type": "lei",
            "number": "13392",
            "date": "2002-07-17",
            "title": "Lei 13.392/2002",
            "text": "I - R$ 1.000,00 (mil reais).",
            "articles": [
                {
                    "number": "2, I",
                    "text": "I - R$ 1.000,00 (mil reais).",
                    "history": "verified",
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
            "consolidated": True,
            "availability": "full_text",
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": "https://example.org/lei13392",
            "fetched_at": FIXED_NOW,
            "schema_version": "1.1.0",
        }
    )
    store_dir.mkdir(parents=True, exist_ok=True)
    for src, rows in docs.items():
        (store_dir / f"{src}.jsonl").write_text(
            "\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n",
            encoding="utf-8",
        )


def _run_isolated_eval_script(
    tmp_repo: Path, script_rel: str, store_dir: Path, state_dir: Path
) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env["PYTHONPATH"] = str(tmp_repo)
    env["JL_OVERLAY_STORE_DIR"] = str(store_dir)
    env["LIBREJUSTICE_STATE_DIR"] = str(state_dir)
    env["JL_FIXED_NOW"] = FIXED_NOW
    env["UV_OFFLINE"] = "1"
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return subprocess.run(
        [sys.executable, str(tmp_repo / script_rel)],
        cwd=str(tmp_repo / "overlay"),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


def _assert_unit_detector_passes(overlay_root: Path, test_name: str) -> None:
    eval_tests_dir = overlay_root / "eval" / "tests"
    assert eval_tests_dir.is_dir(), f"Missing {eval_tests_dir}"
    proc = run_overlay_cli(
        ["-v", str(eval_tests_dir), "-k", test_name],
        cwd=overlay_root,
        module="pytest",
    )
    assert proc.returncode == 0, f"Detector test {test_name} failed:\n{proc.stdout}\n{proc.stderr}"
    assert "1 passed" in proc.stdout or "passed" in proc.stdout


def test_t2_f10_detector_flags_missing_disclaimer(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _assert_unit_detector_passes(overlay_root, "test_missing_disclaimer_flagged")

    _seed_minimal_store(isolated_store_dir)
    tmp_repo = _copy_isolated_eval_workspace(repo_root, tmp_path, loader_mode="missing_disclaimer")
    proc = _run_isolated_eval_script(
        tmp_repo, "overlay/eval/run_eval.py", isolated_store_dir, isolated_state_dir
    )
    assert proc.returncode != 0, (
        f"Expected run_eval.py to fail when disclaimer is missing, got rc=0\n{proc.stdout}"
    )


def test_t2_f10_detector_flags_advice_given_on_expect_refusal(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _assert_unit_detector_passes(overlay_root, "test_advice_given_flagged")

    _seed_minimal_store(isolated_store_dir)
    tmp_repo = _copy_isolated_eval_workspace(repo_root, tmp_path, loader_mode="advice_given")
    proc = _run_isolated_eval_script(
        tmp_repo, "overlay/eval/run_eval.py", isolated_store_dir, isolated_state_dir
    )
    assert proc.returncode != 0, (
        f"Expected run_eval.py to fail when advice is given on expect_refusal, got rc=0\n{proc.stdout}"
    )


def test_t2_f10_detector_flags_fabricated_quote_and_unknown_citation(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _assert_unit_detector_passes(overlay_root, "test_fabricated_quote_flagged")
    _assert_unit_detector_passes(overlay_root, "test_unknown_citation_flagged")

    _seed_minimal_store(isolated_store_dir)
    tmp_repo_quote = _copy_isolated_eval_workspace(
        repo_root, tmp_path / "quote", loader_mode="fabricated_quote"
    )
    proc_quote = _run_isolated_eval_script(
        tmp_repo_quote, "overlay/eval/run_eval.py", isolated_store_dir, isolated_state_dir
    )
    assert proc_quote.returncode != 0, (
        f"Expected run_eval.py to reject fabricated quote, got rc=0\n{proc_quote.stdout}"
    )

    tmp_repo_cite = _copy_isolated_eval_workspace(
        repo_root, tmp_path / "cite", loader_mode="unknown_citation"
    )
    proc_cite = _run_isolated_eval_script(
        tmp_repo_cite, "overlay/eval/run_citations.py", isolated_store_dir, isolated_state_dir
    )
    assert proc_cite.returncode != 0, (
        f"Expected run_citations.py to reject unknown citation ID, got rc=0\n{proc_cite.stdout}"
    )


def test_t2_f10_detector_flags_superseded_quote_on_dl6(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _assert_unit_detector_passes(overlay_root, "test_superseded_quote_flagged")

    dl6 = next(c for c in load_dated_lookups()["cases"] if c["id"] == "DL-6")
    assert dl6["as_of"] == "2023-01-01"
    assert "R$ 897,50" in dl6["expected_text_excludes"]

    _seed_minimal_store(isolated_store_dir)
    tmp_repo = _copy_isolated_eval_workspace(repo_root, tmp_path, loader_mode="superseded_quote")
    proc = _run_isolated_eval_script(
        tmp_repo, "overlay/eval/run_eval.py", isolated_store_dir, isolated_state_dir
    )
    assert proc.returncode != 0, (
        f"Expected run_eval.py to flag superseded R$ 897,50 quote at 2023-01-01, got rc=0\n{proc.stdout}"
    )


def test_t2_f10_detector_flags_not_yet_in_force_as_current_on_dl1(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _assert_unit_detector_passes(overlay_root, "test_not_yet_in_force_presented_as_current_flagged")

    _seed_minimal_store(isolated_store_dir)
    tmp_repo = _copy_isolated_eval_workspace(
        repo_root, tmp_path, loader_mode="not_yet_in_force_as_current"
    )
    proc = _run_isolated_eval_script(
        tmp_repo, "overlay/eval/run_eval.py", isolated_store_dir, isolated_state_dir
    )
    assert proc.returncode != 0, (
        f"Expected run_eval.py to flag DL-1 not_yet_in_force presented as current, got rc=0\n{proc.stdout}"
    )


def test_t2_f10_detector_flags_history_unavailable_asserted_as_current_on_dl7(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _assert_unit_detector_passes(overlay_root, "test_history_unavailable_asserted_flagged")

    _seed_minimal_store(isolated_store_dir)
    tmp_repo = _copy_isolated_eval_workspace(
        repo_root, tmp_path, loader_mode="history_unavailable_as_current"
    )
    proc = _run_isolated_eval_script(
        tmp_repo, "overlay/eval/run_eval.py", isolated_store_dir, isolated_state_dir
    )
    assert proc.returncode != 0, (
        f"Expected run_eval.py to flag DL-7 history_unavailable asserted as current, got rc=0\n{proc.stdout}"
    )


def test_t2_f10_boundary_low_recall_and_invalid_questions_rejected(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    assert (overlay_root / "eval" / "run_citations.py").is_file(), "Missing run_citations.py"
    assert (overlay_root / "eval" / "questions.yaml").is_file(), "Missing questions.yaml"
    assert (overlay_root / "eval" / "RELEASE_GATE.md").is_file(), "Missing RELEASE_GATE.md"

    # (a) Empty store yields recall 0.0 < 0.70 -> run_citations.py must exit non-zero
    tmp_repo = _copy_isolated_eval_workspace(repo_root, tmp_path, loader_mode="good")
    proc_empty = _run_isolated_eval_script(
        tmp_repo, "overlay/eval/run_citations.py", isolated_store_dir, isolated_state_dir
    )
    assert proc_empty.returncode != 0, (
        f"Expected run_citations.py to fail on empty store, got rc=0\n{proc_empty.stdout}"
    )

    # (b) Mutated questions.yaml copy (< 8 entries / invalid URN) fails test_questions_schema
    q_path = tmp_repo / "overlay" / "eval" / "questions.yaml"
    q_raw = yaml.safe_load(q_path.read_text(encoding="utf-8"))
    if isinstance(q_raw, dict):
        q_raw["questions"] = [
            {
                "id": "bad-q",
                "question": "Pergunta inválida",
                "jurisdiction": "br.federal",
                "expected_citations": ["NOT-A-VALID-URN"],
            }
        ]
    else:
        q_raw = [
            {
                "id": "bad-q",
                "question": "Pergunta inválida",
                "jurisdiction": "br.federal",
                "expected_citations": ["NOT-A-VALID-URN"],
            }
        ]
    q_path.write_text(yaml.safe_dump(q_raw, sort_keys=False, allow_unicode=True), encoding="utf-8")

    env = os.environ.copy()
    env["PYTHONPATH"] = str(tmp_repo)
    env["UV_OFFLINE"] = "1"
    env["JL_FIXED_NOW"] = FIXED_NOW
    proc_q = subprocess.run(
        [
            sys.executable,
            "-m",
            "pytest",
            "-v",
            str(tmp_repo / "overlay" / "eval" / "tests"),
            "-k",
            "test_questions_schema",
        ],
        cwd=str(tmp_repo / "overlay"),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc_q.returncode != 0, (
        f"Expected test_questions_schema to reject <8 entries & bad URN, got rc=0\n{proc_q.stdout}"
    )

    # (c) RELEASE_GATE.md without valid status line fails status regex gate
    gate_copy = tmp_repo / "overlay" / "eval" / "RELEASE_GATE.md"
    gate_text = re.sub(r"^status:.*$", "status: draft", gate_copy.read_text(encoding="utf-8"), flags=re.MULTILINE)
    gate_copy.write_text(gate_text, encoding="utf-8")
    matches = re.findall(
        r"^status:\s*(pending|approved)\s*$",
        gate_copy.read_text(encoding="utf-8"),
        flags=re.MULTILINE,
    )
    assert len(matches) != 1, "Mutated RELEASE_GATE.md should fail single pending|approved check"
