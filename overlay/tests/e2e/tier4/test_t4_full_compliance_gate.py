"""Tier 4 real-world scenarios T4-09..T4-10: Full offline pipeline & CI/upstream-sync compliance gate."""

from __future__ import annotations

import inspect
import json
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

import yaml

from overlay.tests.e2e.harness import (
    FIXED_NOW,
    import_target,
    load_sentinels,
    make_tar_gz,
    raw_fixture_path,
    read_jsonl_store,
    run_overlay_cli,
    validate_corpus_doc,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_manifest(repo_root: Path, source_id: str) -> dict[str, Any]:
    return yaml.safe_load(
        (repo_root / "overlay" / "manifests" / f"{source_id}.yaml").read_text(encoding="utf-8")
    )


def _call_export_corpus(loader_mod: Any, store_dir: Path, state_dir: Path) -> Any:
    export_fn = getattr(loader_mod, "export_corpus", None)
    if not callable(export_fn):
        raise AssertionError("overlay.loader missing callable export_corpus")
    sig = inspect.signature(export_fn)
    kwargs: dict[str, Any] = {}
    if "store_dir" in sig.parameters:
        kwargs["store_dir"] = store_dir
    if "state_dir" in sig.parameters:
        kwargs["state_dir"] = state_dir
    return export_fn(**kwargs)


def _infer_urn_parts(doc_id: str) -> tuple[str, str, str, str, str]:
    parts = doc_id.split(":")
    tail = parts[-1].split(";")
    if doc_id.startswith("urn:lex:br:federal:"):
        return "federal", "br.federal", parts[3], tail[0], tail[1]
    if doc_id.startswith("urn:lex:br;sao.paulo:estadual:"):
        return "sp_estadual", "br.sp.estadual", parts[3], tail[0], tail[1]
    if doc_id.startswith("urn:jl:sp_municipal:"):
        return "sp_municipal", "br.sp.municipal.sao_paulo", parts[3], tail[0], tail[1]
    if doc_id.startswith("urn:jl:cvm:"):
        return "cvm", "br.federal.cvm", parts[3], tail[0], tail[1]
    return "federal", "br.federal", "lei", "2000-01-01", "1"


def _extract_questions(raw_data: Any) -> list[dict[str, Any]]:
    if isinstance(raw_data, dict):
        return list(raw_data.get("questions", []))
    if isinstance(raw_data, list):
        return list(raw_data)
    return []


def _extract_expected_ids(entry: dict[str, Any]) -> list[str]:
    for key in ("expected_citations", "expected_ids", "expected_citation_ids", "expected_doc_ids"):
        val = entry.get(key)
        if isinstance(val, str):
            return [val]
        if isinstance(val, list):
            return [str(x) for x in val]
    return []


def _find_core_diff_guard(ci_dir: Path) -> Path | None:
    if not ci_dir.is_dir():
        return None
    for pattern in ("*core*diff*.py", "*core*diff*.sh", "*core*guard*.py", "*core*guard*.sh", "*guard*.py", "*guard*.sh"):
        for candidate in sorted(ci_dir.glob(pattern)):
            if candidate.is_file() and candidate.name not in {"lint_i18n.py", "merge_dry_run.sh"}:
                return candidate
    return None


def _git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=str(cwd),
        capture_output=True,
        text=True,
        check=False,
    )


def _run_ci_script(script: Path, *, cwd: Path) -> subprocess.CompletedProcess[str]:
    if script.suffix == ".py":
        return run_overlay_cli([str(script)], cwd=cwd, module=None)
    return subprocess.run(
        ["bash", str(script)],
        cwd=str(cwd),
        capture_output=True,
        text=True,
        check=False,
    )


def test_t4_09_full_end_to_end_offline_pipeline_ingest_export_citations_eval_release_gate(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T4-09: Full offline pipeline: 4-source ingest -> export_corpus -> citations -> eval -> RELEASE_GATE."""
    loader = import_target("overlay.loader")
    questions_path = overlay_root / "eval" / "questions.yaml"
    citations_script = overlay_root / "eval" / "run_citations.py"
    eval_script = overlay_root / "eval" / "run_eval.py"
    gate_path = overlay_root / "eval" / "RELEASE_GATE.md"

    assert questions_path.is_file(), f"Missing {questions_path}"
    assert citations_script.is_file(), f"Missing {citations_script}"
    assert eval_script.is_file(), f"Missing {eval_script}"
    assert gate_path.is_file(), f"Missing {gate_path}"

    # 1. Ingest real captures across all 4 sources into isolated_store_dir
    fed_tar = make_tar_gz(
        tmp_path,
        {
            "legalize-br-main/br/000787952.md": raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8"),
            "legalize-br-main/br/CAMARA-2616963.md": raw_fixture_path("federal/pl_bill_sample.md").read_text(encoding="utf-8"),
        },
        name="t409_fed.tar.gz",
    )
    fed_base = _load_manifest(repo_root, "federal")
    fed_m = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": ["urn:lex:br:federal:decreto:1988-04-28;95985"],
            "index_count_query": {**fed_base["index_count_query"], "official_gap_fill": False},
        },
        filename="t409_fed.yaml",
    )
    assert run_overlay_cli(["--manifest", str(fed_m), "--store-dir", str(isolated_store_dir)]).returncode == 0
    assert run_overlay_cli(
        [
            "--manifest",
            str(fed_m),
            "--raw-input",
            str(raw_fixture_path("federal/lgpd_camara_updated.html")),
            "--store-dir",
            str(isolated_store_dir),
        ]
    ).returncode == 0
    assert run_overlay_cli(
        [
            "--manifest",
            str(fed_m),
            "--raw-input",
            str(raw_fixture_path("federal/sample.json")),
            "--store-dir",
            str(isolated_store_dir),
        ]
    ).returncode == 0

    sp_est_base = _load_manifest(repo_root, "sp_estadual")
    for idx, (rel_path, exp_cnt) in enumerate(
        (
            ("sp_estadual/alesp_normas_excerpt.xml", 5),
            ("sp_estadual/sample.json", 6),
            ("sp_estadual/lc863_1999_versioned.html", 1),
        )
    ):
        m_est = write_manifest_yaml(
            tmp_path,
            {
                **sp_est_base,
                "url": f"file://{raw_fixture_path(rel_path)}",
                "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
                "index_count_query": {"source": "alesp_normas_xml", "expected_count": exp_cnt, "fetch_acts": False},
            },
            filename=f"t409_est_{idx}.yaml",
        )
        assert run_overlay_cli(["--manifest", str(m_est), "--store-dir", str(isolated_store_dir)]).returncode == 0

    sp_mun_base = _load_manifest(repo_root, "sp_municipal")
    for idx, rel_path in enumerate(
        ("sp_municipal/sample.json", "sp_municipal/lei13392_2002_consolidated.html")
    ):
        m_mun = write_manifest_yaml(
            tmp_path,
            {
                **sp_mun_base,
                "url": f"file://{raw_fixture_path(rel_path)}",
                "core_set": ["urn:jl:sp_municipal:lei_organica:1990-04-04;0"],
            },
            filename=f"t409_mun_{idx}.yaml",
        )
        assert run_overlay_cli(["--manifest", str(m_mun), "--store-dir", str(isolated_store_dir)]).returncode == 0

    cvm_base = _load_manifest(repo_root, "cvm")
    m_cvm = write_manifest_yaml(
        tmp_path,
        {
            **cvm_base,
            "url": f"file://{raw_fixture_path('cvm/sample.json')}",
            "core_set": ["urn:jl:cvm:resolucao:2022-07-13;160"],
        },
        filename="t409_cvm.yaml",
    )
    assert run_overlay_cli(["--manifest", str(m_cvm), "--store-dir", str(isolated_store_dir)]).returncode == 0

    # Supplement any remaining sentinels / questions.yaml URNs absent from sample raw captures
    # without overwriting any real captured full_text or metadata_only records.
    existing_by_src: dict[str, dict[str, dict[str, Any]]] = {
        src: {d["id"]: d for d in read_jsonl_store(isolated_store_dir, src)}
        for src in ("federal", "sp_estadual", "sp_municipal", "cvm")
    }
    all_existing_ids = {did for src_map in existing_by_src.values() for did in src_map}

    for s in load_sentinels()["sentinels"]:
        if s["id"] not in all_existing_ids:
            doc = {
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
            validate_normalized_doc(doc)
            existing_by_src[s["source_id"]][s["id"]] = doc
            all_existing_ids.add(s["id"])

    q_items = _extract_questions(yaml.safe_load(questions_path.read_text(encoding="utf-8")))
    for q in q_items:
        for cid in _extract_expected_ids(q):
            if cid not in all_existing_ids:
                src, jur, dtype, ddate, num = _infer_urn_parts(cid)
                doc = {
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
                validate_normalized_doc(doc)
                existing_by_src[src][cid] = doc
                all_existing_ids.add(cid)

    for src, docs_map in existing_by_src.items():
        ordered = [docs_map[k] for k in sorted(docs_map)]
        (isolated_store_dir / f"{src}.jsonl").write_text(
            "\n".join(json.dumps(d, ensure_ascii=False) for d in ordered) + "\n",
            encoding="utf-8",
        )

    # 2. Export corpus & validate metadata_only exclusion + Rust CorpusDoc schema
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    corpus_dir = isolated_state_dir / "ingest" / "corpus"
    exported_files = sorted(corpus_dir.glob("*.json"))
    assert exported_files, f"Expected exported CorpusDoc files under {corpus_dir}"

    exported_uids: set[str] = set()
    for path in exported_files:
        cdoc = json.loads(path.read_text(encoding="utf-8"))
        validate_corpus_doc(cdoc)
        exported_uids.add(cdoc["text_uid"])
    assert "urn:lex:br:federal:decreto:1988-04-28;95985" not in exported_uids, (
        "metadata_only records must NEVER be exported to ingest/corpus/*.json"
    )

    # 3. Citations & Eval offline scripts
    proc_cit = run_overlay_cli([str(citations_script)], cwd=overlay_root, module=None)
    assert proc_cit.returncode == 0, f"run_citations.py failed:\n{proc_cit.stdout}\n{proc_cit.stderr}"

    proc_eval = run_overlay_cli([str(eval_script)], cwd=overlay_root, module=None)
    assert proc_eval.returncode == 0, f"run_eval.py failed:\n{proc_eval.stdout}\n{proc_eval.stderr}"

    # 4. RELEASE_GATE.md remains pending until human lawyer signoff
    gate_text = gate_path.read_text(encoding="utf-8")
    status_matches = re.findall(r"^status:\s*(pending|approved)\s*$", gate_text, flags=re.MULTILINE)
    assert status_matches == ["pending"], f"Expected status: pending in RELEASE_GATE.md, got {status_matches}"


def test_t4_10_full_compliance_and_upstream_sync_ci_gate(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
) -> None:
    """T4-10: Full CI compliance gate: 26 locales, lint_i18n, captures, merge_dry_run, core_diff_guard, ci.yml."""
    ci_dir = overlay_root / "ci"
    lint_i18n = ci_dir / "lint_i18n.py"
    merge_dry_run = ci_dir / "merge_dry_run.sh"
    core_guard = _find_core_diff_guard(ci_dir)
    ci_yml = repo_root / ".github" / "workflows" / "ci.yml"

    assert lint_i18n.is_file(), f"Missing {lint_i18n}"
    assert merge_dry_run.is_file(), f"Missing {merge_dry_run}"
    assert core_guard is not None and core_guard.is_file(), f"Missing core-diff guard under {ci_dir}"
    assert ci_yml.is_file(), f"Missing {ci_yml}"

    # 1. Full 26-module pt-BR locale parity + lint_i18n.py
    locales = import_target("overlay.locales")
    schema = locales.load_base_schema()
    assert len(schema["modules"]) == 26
    assert locales.validate_all_locales(overlay_root / "locales" / "pt-BR", schema) == []

    p_lint = run_overlay_cli([str(lint_i18n)], cwd=overlay_root, module=None)
    assert p_lint.returncode == 0, f"lint_i18n failed:\n{p_lint.stdout}\n{p_lint.stderr}"

    # 2. Offline contracts/capture/sentinel/test-first checks
    for script_rel in (
        "overlay/contracts/tests/check_sentinels.py",
        "overlay/contracts/tests/check_captures.py",
    ):
        p_chk = run_overlay_cli([str(repo_root / script_rel)], cwd=overlay_root, module=None)
        assert p_chk.returncode == 0, f"{script_rel} failed:\n{p_chk.stdout}\n{p_chk.stderr}"

    p_tf = subprocess.run(
        ["bash", str(overlay_root / "contracts" / "tests" / "check_test_first.sh")],
        cwd=str(overlay_root),
        capture_output=True,
        text=True,
        check=False,
    )
    assert p_tf.returncode == 0, f"check_test_first.sh failed:\n{p_tf.stdout}\n{p_tf.stderr}"

    # Isolated prompts/tests (never imported in-process alongside overlay.locales)
    p_prompts = run_overlay_cli(
        ["-v", str(overlay_root / "prompts" / "tests")],
        cwd=overlay_root,
        module="pytest",
    )
    assert p_prompts.returncode == 0, f"prompts/tests failed:\n{p_prompts.stdout}\n{p_prompts.stderr}"

    # 3. merge_dry_run.sh clean & conflict abort checks in isolated git sandbox
    bare = tmp_path / "upstream.git"
    assert _git(tmp_path, "init", "--bare", "-b", "main", str(bare)).returncode == 0
    sandbox = tmp_path / "sandbox"
    sandbox.mkdir()
    assert _git(sandbox, "init", "-b", "main").returncode == 0
    assert _git(sandbox, "config", "user.name", "CI Gate").returncode == 0
    assert _git(sandbox, "config", "user.email", "ci@example.invalid").returncode == 0
    shutil.copytree(ci_dir, sandbox / "overlay" / "ci", dirs_exist_ok=True)
    (sandbox / "docs" / "overlay").mkdir(parents=True, exist_ok=True)
    shutil.copy2(
        repo_root / "docs" / "overlay" / "integration-decision.md",
        sandbox / "docs" / "overlay" / "integration-decision.md",
    )
    (sandbox / "packages" / "lj-norm" / "src").mkdir(parents=True, exist_ok=True)
    (sandbox / "packages" / "lj-norm" / "src" / "jurisdictions.rs").write_text("// ok\n", encoding="utf-8")
    (sandbox / "packages" / "lj-store" / "src").mkdir(parents=True, exist_ok=True)
    (sandbox / "packages" / "lj-store" / "src" / "lib.rs").write_text("// store\n", encoding="utf-8")
    assert _git(sandbox, "add", "-A").returncode == 0
    assert _git(sandbox, "commit", "-m", "chore: seed").returncode == 0
    assert _git(sandbox, "remote", "add", "upstream", str(bare)).returncode == 0
    assert _git(sandbox, "push", "-u", "upstream", "main").returncode == 0
    assert _git(sandbox, "remote", "add", "origin", str(bare)).returncode == 0
    assert _git(sandbox, "fetch", "origin").returncode == 0

    up_work = tmp_path / "up_work"
    assert _git(tmp_path, "clone", str(bare), str(up_work)).returncode == 0
    assert _git(up_work, "config", "user.name", "Upstream").returncode == 0
    assert _git(up_work, "config", "user.email", "up@example.invalid").returncode == 0
    (up_work / "UPSTREAM.txt").write_text("upstream\n", encoding="utf-8")
    assert _git(up_work, "add", "UPSTREAM.txt").returncode == 0
    assert _git(up_work, "commit", "-m", "feat: upstream").returncode == 0
    assert _git(up_work, "push", "origin", "main").returncode == 0
    assert _git(sandbox, "fetch", "upstream").returncode == 0

    p_merge_ok = subprocess.run(
        ["bash", str(sandbox / "overlay" / "ci" / "merge_dry_run.sh")],
        cwd=str(sandbox),
        capture_output=True,
        text=True,
        check=False,
    )
    assert p_merge_ok.returncode == 0, f"{p_merge_ok.stdout}\n{p_merge_ok.stderr}"
    assert _git(sandbox, "status", "--porcelain").stdout.strip() == ""
    assert _git(sandbox, "rev-parse", "-q", "--verify", "MERGE_HEAD").returncode != 0

    # Conflict check on merge_dry_run.sh must abort cleanly leaving clean tree & no MERGE_HEAD
    assert _git(sandbox, "checkout", "-b", "feat/conflict-check").returncode == 0
    (sandbox / "UPSTREAM.txt").write_text("local conflict line\n", encoding="utf-8")
    assert _git(sandbox, "add", "UPSTREAM.txt").returncode == 0
    assert _git(sandbox, "commit", "-m", "feat: conflicting local change").returncode == 0
    p_merge_conflict = subprocess.run(
        ["bash", str(sandbox / "overlay" / "ci" / "merge_dry_run.sh")],
        cwd=str(sandbox),
        capture_output=True,
        text=True,
        check=False,
    )
    assert p_merge_conflict.returncode != 0, "Expected merge_dry_run.sh to detect conflict"
    assert _git(sandbox, "status", "--porcelain").stdout.strip() == ""
    assert _git(sandbox, "rev-parse", "-q", "--verify", "MERGE_HEAD").returncode != 0
    assert _git(sandbox, "checkout", "main").returncode == 0

    # 4. Core-diff guard allows allowed_core_files and rejects unlisted core file
    assert _git(sandbox, "checkout", "-b", "feat/core-check").returncode == 0
    (sandbox / "packages" / "lj-norm" / "src" / "jurisdictions.rs").write_text("// br\n", encoding="utf-8")
    assert _git(sandbox, "add", "-A").returncode == 0
    assert _git(sandbox, "commit", "-m", "feat: allowed core").returncode == 0
    p_guard_ok = _run_ci_script(sandbox / "overlay" / "ci" / core_guard.name, cwd=sandbox)
    assert p_guard_ok.returncode == 0, f"{p_guard_ok.stdout}\n{p_guard_ok.stderr}"

    (sandbox / "packages" / "lj-store" / "src" / "lib.rs").write_text("// unauthorized\n", encoding="utf-8")
    assert _git(sandbox, "add", "-A").returncode == 0
    assert _git(sandbox, "commit", "-m", "feat: disallowed core").returncode == 0
    p_guard_fail = _run_ci_script(sandbox / "overlay" / "ci" / core_guard.name, cwd=sandbox)
    assert p_guard_fail.returncode != 0, "Core-diff guard must reject edits outside 15 allowed_core_files"

    # 5. ci.yml passes actionlint and wires all 5 targets offline
    actionlint_bin = shutil.which("actionlint") or "/opt/homebrew/bin/actionlint"
    assert Path(actionlint_bin).is_file(), "actionlint binary not found"
    p_al = subprocess.run(
        [actionlint_bin, str(ci_yml)],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=False,
    )
    assert p_al.returncode == 0, f"actionlint failed:\n{p_al.stdout}\n{p_al.stderr}"

    ci_text = ci_yml.read_text(encoding="utf-8")
    for target in ("test", "lint-i18n", "merge-dry-run", "citations", "eval"):
        assert target in ci_text, f"ci.yml missing target {target!r}"
    assert "UV_OFFLINE" in ci_text or "--offline" in ci_text or "unshare" in ci_text
    assert "check_captures" in ci_text or "make -C overlay test" in ci_text or "make test" in ci_text
