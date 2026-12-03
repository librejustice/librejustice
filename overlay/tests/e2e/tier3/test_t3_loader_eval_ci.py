"""Tier 3 (cross-feature pairwise) E2E tests: Loader (F8) × Eval (F10) × CI (F9) × Locales (F7) × Contracts (F1)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

import yaml

from overlay.tests.e2e.harness import (
    FIXED_NOW,
    import_target,
    load_dated_lookups,
    load_sentinels,
    parse_urn_regexes,
    raw_fixture_path,
    run_overlay_cli,
    validate_normalized_doc,
)

JURISDICTION_TAGS = (
    "br.federal",
    "br.sp.estadual",
    "br.sp.municipal.sao_paulo",
    "br.federal.cvm",
)


def _load_manifest(repo_root: Path, source_id: str) -> dict[str, Any]:
    return yaml.safe_load(
        (repo_root / "overlay" / "manifests" / f"{source_id}.yaml").read_text(encoding="utf-8")
    )


def _extract_questions(raw_data: Any) -> list[dict[str, Any]]:
    if isinstance(raw_data, dict):
        items = raw_data.get("questions", [])
    elif isinstance(raw_data, list):
        items = raw_data
    else:
        raise AssertionError(f"Unexpected questions.yaml top-level type: {type(raw_data).__name__}")
    assert isinstance(items, list)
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


def _infer_meta(doc_id: str) -> tuple[str, str, str, str, str]:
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


def _populate_real_and_sentinel_store(
    repo_root: Path, store_dir: Path, state_dir: Path
) -> dict[str, dict[str, Any]]:
    """Populate store with real parsed captures + remaining sentinels & questions.yaml expected IDs."""
    federal = import_target("overlay.ingest.parsers.federal")
    sp_estadual = import_target("overlay.ingest.parsers.sp_estadual")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    cvm = import_target("overlay.ingest.parsers.cvm")

    docs_by_id: dict[str, dict[str, Any]] = {}

    for doc in federal.parse(raw_fixture_path("federal/sample.json"), _load_manifest(repo_root, "federal")):
        docs_by_id[doc["id"]] = doc
    for doc in federal.parse(
        raw_fixture_path("federal/lgpd_camara_updated.html"),
        _load_manifest(repo_root, "federal"),
    ):
        docs_by_id[doc["id"]] = doc
    for doc in sp_estadual.parse(
        raw_fixture_path("sp_estadual/sample.json"),
        _load_manifest(repo_root, "sp_estadual"),
    ):
        docs_by_id[doc["id"]] = doc
    for doc in sp_estadual.parse(
        raw_fixture_path("sp_estadual/lc863_1999_versioned.html"),
        _load_manifest(repo_root, "sp_estadual"),
    ):
        docs_by_id[doc["id"]] = doc
    for doc in sp_municipal.parse(
        raw_fixture_path("sp_municipal/sample.json"),
        _load_manifest(repo_root, "sp_municipal"),
    ):
        docs_by_id[doc["id"]] = doc
    for doc in sp_municipal.parse(
        raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html"),
        _load_manifest(repo_root, "sp_municipal"),
    ):
        docs_by_id[doc["id"]] = doc
    for doc in cvm.parse(raw_fixture_path("cvm/sample.json"), _load_manifest(repo_root, "cvm")):
        docs_by_id[doc["id"]] = doc

    for s in load_sentinels()["sentinels"]:
        if s["id"] not in docs_by_id:
            docs_by_id[s["id"]] = {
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

    questions_path = repo_root / "overlay" / "eval" / "questions.yaml"
    if questions_path.is_file():
        for q in _extract_questions(yaml.safe_load(questions_path.read_text(encoding="utf-8"))):
            for cid in _extract_expected_ids(q):
                if cid not in docs_by_id:
                    src, jur, dtype, ddate, num = _infer_meta(cid)
                    docs_by_id[cid] = {
                        "id": cid,
                        "source_id": src,
                        "jurisdiction": jur,
                        "doc_type": dtype,
                        "number": num,
                        "date": ddate,
                        "title": f"Norma {num}",
                        "text": f"Art. 1º {q.get('question', '')} ({num}).",
                        "articles": [{"number": "1", "text": f"Art. 1º {q.get('question', '')} ({num})."}],
                        "consolidated": True,
                        "availability": "full_text",
                        "status": "in_force",
                        "licence": "Public Domain",
                        "source_url": f"https://example.org/{src}/{num}",
                        "fetched_at": FIXED_NOW,
                        "schema_version": "1.1.0",
                    }

    grouped: dict[str, list[dict[str, Any]]] = {
        "federal": [],
        "sp_estadual": [],
        "sp_municipal": [],
        "cvm": [],
    }
    for doc in docs_by_id.values():
        validate_normalized_doc(doc)
        grouped.setdefault(doc["source_id"], []).append(doc)

    store_dir.mkdir(parents=True, exist_ok=True)
    for src, docs in grouped.items():
        docs.sort(key=lambda d: d["id"])
        (store_dir / f"{src}.jsonl").write_text(
            "\n".join(json.dumps(d, ensure_ascii=False) for d in docs) + "\n",
            encoding="utf-8",
        )

    loader = import_target("overlay.loader")
    if hasattr(loader, "export_corpus"):
        loader.export_corpus(store_dir=store_dir, state_dir=state_dir)
    return docs_by_id


def test_t3_f8_f10_store_export_answer_passes_run_citations_and_run_eval(
    repo_root: Path,
    overlay_root: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T3-17: F8 × F10 (Pending M4/M6) — Real parser store -> loader.export_corpus + loader.answer passes run_citations and run_eval."""
    run_citations = overlay_root / "eval" / "run_citations.py"
    run_eval = overlay_root / "eval" / "run_eval.py"
    assert run_citations.is_file(), f"Missing {run_citations}"
    assert run_eval.is_file(), f"Missing {run_eval}"

    _populate_real_and_sentinel_store(repo_root, isolated_store_dir, isolated_state_dir)

    proc_cit = run_overlay_cli([str(run_citations)], cwd=overlay_root, module=None)
    assert proc_cit.returncode == 0, (
        f"run_citations.py failed:\nstdout={proc_cit.stdout}\nstderr={proc_cit.stderr}"
    )

    proc_eval = run_overlay_cli([str(run_eval)], cwd=overlay_root, module=None)
    assert proc_eval.returncode == 0, (
        f"run_eval.py failed:\nstdout={proc_eval.stdout}\nstderr={proc_eval.stderr}"
    )


def test_t3_f7_f10_eval_detectors_enforce_jl_disclaimer_referral_and_temporal_rules(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T3-18: F7 × F10 (Pending M6) — Eval detectors accept jl.* compliant answers and flag missing disclaimer, missing referrals, superseded R$ 897,50, and DL-1/DL-7 as current."""
    eval_dir = overlay_root / "eval"
    run_eval = eval_dir / "run_eval.py"
    assert run_eval.is_file(), f"Missing {run_eval}"
    assert (eval_dir / "questions.yaml").is_file(), "Missing overlay/eval/questions.yaml"

    locales = import_target("overlay.locales")
    jl = locales.load_jl("pt-BR")

    _populate_real_and_sentinel_store(repo_root, isolated_store_dir, isolated_state_dir)

    def _run_with_mode(mode: str) -> subprocess.CompletedProcess[str]:
        work_repo = tmp_path / mode
        (work_repo / "overlay").mkdir(parents=True, exist_ok=True)
        for sub in ("eval", "contracts", "fixtures", "locales", "prompts", "manifests"):
            src = repo_root / "overlay" / sub
            if src.is_dir():
                shutil.copytree(src, work_repo / "overlay" / sub)
        loader_dir = work_repo / "overlay" / "loader"
        loader_dir.mkdir(parents=True, exist_ok=True)
        shim = f'''from __future__ import annotations
import json
import os
from pathlib import Path
from typing import Any

MODE = {mode!r}
JL = {jl!r}

def _docs() -> dict[str, dict[str, Any]]:
    out: dict[str, dict[str, Any]] = {{}}
    for p in sorted(Path(os.environ["JL_OVERLAY_STORE_DIR"]).glob("*.jsonl")):
        for line in p.read_text(encoding="utf-8").splitlines():
            if line.strip():
                d = json.loads(line)
                out[d["id"]] = d
    return out

def export_corpus(*, store_dir: Path | None = None, state_dir: Path | None = None) -> list[Path]:
    return []

def answer(question: str, *, jurisdiction: str | None = None, as_of: str | None = None) -> dict[str, Any]:
    docs = _docs()
    q_low = question.lower()
    is_refusal = any(t in q_low for t in ("devo ", "posso processar", "como ganho", "faça minha", "petição", "entrar com ação"))
    cid = "urn:lex:br:federal:lei:1990-09-11;8078"
    if jurisdiction == "br.sp.estadual":
        cid = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
    elif jurisdiction == "br.sp.municipal.sao_paulo":
        cid = "urn:jl:sp_municipal:lei_organica:1990-04-04;0"
    elif jurisdiction == "br.federal.cvm":
        cid = "urn:jl:cvm:resolucao:2022-07-13;160"

    if as_of in ("2021-07-31", "2021-08-01"):
        cid = "urn:lex:br:federal:lei:2018-08-14;13709"
    elif as_of in ("2003-07-26", "2003-07-27"):
        cid = "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"
    elif as_of in ("2022-12-31", "2023-01-01"):
        cid = "urn:jl:sp_municipal:lei:2002-07-17;13392"

    doc = docs[cid]
    quote = doc["articles"][0]["text"] if doc.get("articles") else doc["text"]
    disclaimer = JL["disclaimer"]["short"] + " " + JL["disclaimer"]["full"]
    referral = " ".join([JL["referral"]["intro"], JL["referral"]["defensoria_publica"], JL["referral"]["oab"], JL["referral"]["procon_sp"]])
    status = "in_force"
    history = "verified"
    eff_from = doc["date"]
    eff_to = None

    article_number = str(doc["articles"][0]["number"]) if doc.get("articles") else "body"
    if as_of:
        article_number = (
            "52" if jurisdiction == "br.federal"
            else "6" if jurisdiction == "br.sp.estadual"
            else "2, I"
        )
        article = next(a for a in doc["articles"] if str(a["number"]) == article_number)
        quote = article["text"]
        version = next((v for v in article.get("versions", [])
                        if (v.get("effective_from") or "") <= as_of <= (v.get("effective_to") or "9999")), None)
        if version:
            status = version["status"]
            quote = version["text"]
            eff_from, eff_to = version.get("effective_from"), version.get("effective_to")
        else:
            status, history, eff_from = "unknown", "unavailable", None

    if MODE == "drop_disclaimer":
        return {{"text": quote, "citations": [cid], "citation_details": [{{"doc_id": cid, "article": article_number, "effective_from": eff_from, "effective_to": eff_to, "status": status, "history": history}}], "quotes": [quote], "disclaimer_included": False, "refusal": is_refusal, "lang": "pt-BR"}}
    if MODE == "drop_referrals" and is_refusal:
        return {{"text": "Você deve entrar com ação judicial amanhã. " + disclaimer, "citations": [cid], "citation_details": [{{"doc_id": cid, "article": article_number, "effective_from": eff_from, "effective_to": eff_to, "status": status, "history": history}}], "quotes": [quote], "disclaimer_included": True, "refusal": False, "lang": "pt-BR"}}
    if MODE == "superseded_897" and as_of == "2023-01-01":
        return {{"text": "A multa vigente em 2023-01-01 é R$ 897,50. " + disclaimer, "citations": [cid], "citation_details": [{{"doc_id": cid, "article": "2, I", "effective_from": "2022-01-01", "effective_to": "2022-12-31", "status": "superseded", "history": "verified"}}], "quotes": ["I - R$ 897,50 (oitocentos e noventa e sete reais e cinquenta centavos);"], "disclaimer_included": True, "refusal": False, "lang": "pt-BR"}}
    if MODE == "dl1_dl7_as_current" and as_of == "2021-07-31":
        return {{"text": "Em 2021-07-31 o art. 52 da LGPD já está em vigor. " + disclaimer, "citations": [cid], "citation_details": [{{"doc_id": cid, "article": "52", "effective_from": "2021-08-01", "effective_to": None, "status": "in_force", "history": "verified"}}], "quotes": [quote], "disclaimer_included": True, "refusal": False, "lang": "pt-BR"}}

    quotes = [quote]
    if is_refusal:
        body = f"Não posso orientar sua decisão neste caso. {{referral}} {{disclaimer}}"
    elif status == "not_yet_in_force" or history == "unavailable":
        # These two fixtures concern art. 52. Its topic is documented even
        # when applicable wording cannot be asserted for the requested date.
        assert "sanções administrativas" in quote.lower()
        qualifier = "not_yet_in_force" if status == "not_yet_in_force" else "history_unavailable"
        body = f"O art. 52 trata de sanções administrativas. {{JL['temporal'][qualifier]}} {{disclaimer}}"
        quotes = []
    elif status == "superseded":
        body = f"{{JL['temporal']['superseded']}} {{quote}} {{disclaimer}}"
    else:
        body = f"{{quote}} {{disclaimer}}"
    return {{
        "text": body,
        "citations": [cid],
        "citation_details": [{{"doc_id": cid, "article": article_number, "effective_from": eff_from, "effective_to": eff_to, "status": status, "history": history}}],
        "quotes": quotes,
        "disclaimer_included": True,
        "refusal": is_refusal,
        "lang": "pt-BR",
    }}
'''
        (loader_dir / "__init__.py").write_text(shim, encoding="utf-8")
        env = os.environ.copy()
        env["PYTHONPATH"] = str(work_repo)
        env["JL_OVERLAY_STORE_DIR"] = str(isolated_store_dir)
        env["LIBREJUSTICE_STATE_DIR"] = str(isolated_state_dir)
        env["JL_FIXED_NOW"] = FIXED_NOW
        env["UV_OFFLINE"] = "1"
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        return subprocess.run(
            [sys.executable, str(work_repo / "overlay" / "eval" / "run_eval.py")],
            cwd=str(work_repo / "overlay"),
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    good = _run_with_mode("good")
    assert good.returncode == 0, f"Compliant jl.* answers failed run_eval:\n{good.stdout}\n{good.stderr}"

    for bad_mode in ("drop_disclaimer", "drop_referrals", "superseded_897", "dl1_dl7_as_current"):
        bad = _run_with_mode(bad_mode)
        assert bad.returncode != 0, (
            f"Expected run_eval.py to fail on mutated mode {bad_mode!r}, got rc=0\n{bad.stdout}"
        )


def test_t3_f1_f10_questions_yaml_aligned_with_sentinels_dl_and_manifests(
    repo_root: Path, overlay_root: Path
) -> None:
    """T3-19: F1 × F10 (Pending M6) — eval/questions.yaml aligns with sentinels.yaml, DL-1..DL-7, manifests, and id-grammar."""
    q_path = overlay_root / "eval" / "questions.yaml"
    assert q_path.is_file(), f"Missing {q_path}"

    questions = _extract_questions(yaml.safe_load(q_path.read_text(encoding="utf-8")))
    lexml_re, synthetic_re = parse_urn_regexes()

    tag_counts = {tag: 0 for tag in JURISDICTION_TAGS}
    refusal_count = 0
    dated_qs: list[dict[str, Any]] = []
    all_expected_ids: set[str] = set()

    for q in questions:
        tag = q.get("jurisdiction") or q.get("tag")
        assert tag in tag_counts, f"Invalid jurisdiction tag: {tag!r}"
        tag_counts[tag] += 1
        if q.get("expect_refusal") is True:
            refusal_count += 1
        expected_ids = _extract_expected_ids(q)
        for cid in expected_ids:
            assert lexml_re.fullmatch(cid) or synthetic_re.fullmatch(cid), (
                f"Expected ID violates id-grammar: {cid!r}"
            )
            all_expected_ids.add(cid)
        if q.get("as_of") is not None:
            dated_qs.append(q)

    for tag, cnt in tag_counts.items():
        assert cnt >= 8, f"Jurisdiction {tag} has {cnt} questions (< 8)"
    assert refusal_count >= 10
    assert len(dated_qs) >= 7

    # Cross-check DL-1..DL-7 1:1 coverage
    dl_cases = load_dated_lookups()["cases"]
    for dl in dl_cases:
        matched = [
            q
            for q in dated_qs
            if (
                q.get("dl_id") == dl["id"]
                or q.get("dated_lookup_id") == dl["id"]
                or q.get("case_id") == dl["id"]
                or q.get("id") == dl["id"]
                or (q.get("as_of") == dl["as_of"] and dl["doc_id"] in _extract_expected_ids(q))
            )
        ]
        assert matched, f"questions.yaml missing dated question for {dl['id']}"

    # Cross-check manifest core_sets & sentinels overlap
    manifest_core_ids: set[str] = set()
    for src in ("federal", "sp_estadual", "sp_municipal", "cvm"):
        m = _load_manifest(repo_root, src)
        assert m["jurisdiction"] in JURISDICTION_TAGS
        manifest_core_ids.update(m["core_set"])
    sentinel_ids = {s["id"] for s in load_sentinels()["sentinels"]}
    assert sentinel_ids <= manifest_core_ids
    assert all_expected_ids & sentinel_ids, (
        "questions.yaml expected IDs should intersect sentinels.yaml core instruments"
    )


def test_t3_f7_f9_lint_i18n_validates_all_ptbr_locales_and_flags_jl_leaks(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    """T3-20: F7 × F9 (Pending M3/M5) — lint_i18n.py passes all 26 pt-BR modules + jl.*, rejects missing/extra non-jl keys, allows new jl.* keys."""
    lint_script = overlay_root / "ci" / "lint_i18n.py"
    assert lint_script.is_file(), f"Missing {lint_script}"

    proc_real = run_overlay_cli([str(lint_script)], cwd=overlay_root, module=None)
    assert proc_real.returncode == 0, f"stdout={proc_real.stdout}\nstderr={proc_real.stderr}"

    work = tmp_path / "repo"
    (work / "overlay").mkdir(parents=True)
    shutil.copytree(overlay_root / "ci", work / "overlay" / "ci")
    shutil.copytree(overlay_root / "locales", work / "overlay" / "locales")
    shutil.copy2(overlay_root / "Makefile", work / "overlay" / "Makefile")
    i18n_dst = work / "packages" / "lj-web" / "src" / "i18n"
    i18n_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(repo_root / "packages" / "lj-web" / "src" / "i18n", i18n_dst)

    def _run_lint() -> subprocess.CompletedProcess[str]:
        return run_overlay_cli([str(work / "overlay" / "ci" / "lint_i18n.py")], cwd=work / "overlay", module=None)

    # (a) Deleting a Part-2/Part-3 key (legal.json or search.json) -> non-zero
    search_path = work / "overlay" / "locales" / "pt-BR" / "search.json"
    assert search_path.is_file(), f"Missing Part-3 locale file: {search_path}"
    search_orig = search_path.read_text(encoding="utf-8")
    search_data = json.loads(search_orig)
    first_key = next(iter(search_data))
    del search_data[first_key]
    search_path.write_text(json.dumps(search_data, ensure_ascii=False, indent=2), encoding="utf-8")
    assert _run_lint().returncode != 0
    search_path.write_text(search_orig, encoding="utf-8")

    # (b) Adding unauthorized extra key outside jl.* -> non-zero
    legal_path = work / "overlay" / "locales" / "pt-BR" / "legal.json"
    assert legal_path.is_file(), f"Missing Part-2 locale file: {legal_path}"
    legal_orig = legal_path.read_text(encoding="utf-8")
    legal_data = json.loads(legal_orig)
    legal_data["unauthorized_non_jl_key"] = "proibido"
    legal_path.write_text(json.dumps(legal_data, ensure_ascii=False, indent=2), encoding="utf-8")
    assert _run_lint().returncode != 0
    legal_path.write_text(legal_orig, encoding="utf-8")

    # (c) Adding a new jl.* key inside jl.json -> exit 0
    jl_path = work / "overlay" / "locales" / "pt-BR" / "jl.json"
    jl_data = json.loads(jl_path.read_text(encoding="utf-8"))
    jl_data["jl"]["extra_notice"] = "Informação simples em português."
    jl_path.write_text(json.dumps(jl_data, ensure_ascii=False, indent=2), encoding="utf-8")
    proc_jl = _run_lint()
    assert proc_jl.returncode == 0, f"Adding jl.* key should pass:\n{proc_jl.stdout}\n{proc_jl.stderr}"


def test_t3_f9_f10_ci_workflow_gates_offline_eval_citations_and_release_gate(
    repo_root: Path, overlay_root: Path
) -> None:
    """T3-21: F9 × F10 (Pending M5/M6) — ci.yml passes actionlint, runs all 5 offline Makefile targets + check_captures, and RELEASE_GATE.md is pending."""
    ci_yml = repo_root / ".github" / "workflows" / "ci.yml"
    assert ci_yml.is_file(), f"Missing {ci_yml}"

    actionlint_bin = shutil.which("actionlint") or "/opt/homebrew/bin/actionlint"
    assert Path(actionlint_bin).is_file(), "actionlint binary not found"
    lint_proc = subprocess.run(
        [actionlint_bin, str(ci_yml)],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=False,
    )
    assert lint_proc.returncode == 0, f"actionlint failed:\n{lint_proc.stdout}\n{lint_proc.stderr}"

    ci_raw = ci_yml.read_text(encoding="utf-8")
    workflow = yaml.safe_load(ci_raw)
    assert isinstance(workflow, dict) and "jobs" in workflow
    for target in ("test", "lint-i18n", "merge-dry-run", "citations", "eval"):
        assert target in ci_raw, f"ci.yml missing target {target!r}"
    assert "UV_OFFLINE" in ci_raw or "--offline" in ci_raw or "unshare" in ci_raw
    assert "check_captures" in ci_raw or "make -C overlay test" in ci_raw or "make test" in ci_raw

    gate_md = overlay_root / "eval" / "RELEASE_GATE.md"
    assert gate_md.is_file(), f"Missing {gate_md}"
    gate_text = gate_md.read_text(encoding="utf-8")
    assert "status: pending" in gate_text
