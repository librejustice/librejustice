"""Tier 3 (cross-feature pairwise) E2E tests: CI Guards (F9) × Contracts (F1) × Loader/Eval/Rust (F8/F10/F11)."""

from __future__ import annotations

import http.server
import json
import os
import shutil
import subprocess
import sys
import threading
import urllib.request
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import (
    FIXED_NOW,
    import_target,
    raw_fixture_path,
    run_overlay_cli,
    validate_normalized_doc,
)

ALLOWED_CORE_FILES_17 = (
    "Cargo.toml",
    "packages/lj-norm/src/jurisdictions.rs",
    "packages/lj-norm/src/referential_labels.rs",
    "packages/lj-dtos/src/lib.rs",
    "packages/lj-api/Cargo.toml",
    "packages/lj-api/src/config.rs",
    "packages/lj-api/src/routes.rs",
    "packages/lj-api/src/state.rs",
    "packages/lj-api/src/lib.rs",
    "packages/lj-api/src/overlay_qa.rs",
    "packages/lj-web/Cargo.toml",
    "packages/lj-web/build.rs",
    "packages/lj-web/src/i18n/mod.rs",
    "packages/lj-web/src/jurisdiction.rs",
    "packages/lj-web/src/app.rs",
    "apps/lj-server/src/main.rs",
    "apps/lj-ingest/src/pipeline/slugs.rs",
)


def _git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=str(cwd),
        capture_output=True,
        text=True,
        check=False,
    )


def _find_core_diff_guard(ci_dir: Path) -> Path | None:
    if not ci_dir.is_dir():
        return None
    for pattern in (
        "*core*diff*.py",
        "*core*diff*.sh",
        "*core*guard*.py",
        "*core*guard*.sh",
        "*guard*.py",
        "*guard*.sh",
    ):
        for candidate in sorted(ci_dir.glob(pattern)):
            if candidate.is_file() and candidate.name not in {"lint_i18n.py", "merge_dry_run.sh"}:
                return candidate
    return None


def _clear_proxies(monkeypatch: pytest.MonkeyPatch) -> None:
    for var in ("HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"):
        monkeypatch.delenv(var, raising=False)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1,::1,localhost")
    monkeypatch.setenv("no_proxy", "127.0.0.1,::1,localhost")


def _extract_quote_strings(quotes: Any) -> list[str]:
    assert isinstance(quotes, list)
    out: list[str] = []
    for item in quotes:
        if isinstance(item, str):
            out.append(item)
        elif isinstance(item, dict) and isinstance(item.get("quote"), str):
            out.append(item["quote"])
    return out


def test_t3_f1_f9_check_captures_tamper_detection_in_ci_make_test(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    """T3-22: F1 × F9 (Pending M5) — Tampering 1 byte in raw captures fails check_captures inside CI/Makefile copy; restoring passes."""
    ci_dir = overlay_root / "ci"
    assert (ci_dir / "lint_i18n.py").is_file(), f"Missing {ci_dir / 'lint_i18n.py'}"
    ci_yml = repo_root / ".github" / "workflows" / "ci.yml"
    assert ci_yml.is_file(), f"Missing {ci_yml}"

    work = tmp_path / "repo"
    (work / "overlay").mkdir(parents=True)
    for sub in ("contracts", "fixtures", "ci"):
        shutil.copytree(overlay_root / sub, work / "overlay" / sub)
    shutil.copy2(overlay_root / "Makefile", work / "overlay" / "Makefile")

    makefile_text = (work / "overlay" / "Makefile").read_text(encoding="utf-8")
    assert "check_captures.py" in makefile_text

    target = work / "overlay" / "fixtures" / "raw" / "federal" / "lgpd_camara_updated.html"
    orig_bytes = target.read_bytes()
    tampered = bytearray(orig_bytes)
    tampered[0] ^= 0x01
    target.write_bytes(bytes(tampered))

    script = work / "overlay" / "contracts" / "tests" / "check_captures.py"
    proc_bad = run_overlay_cli([str(script)], cwd=work / "overlay", module=None)
    assert proc_bad.returncode != 0
    assert "sha256 mismatch" in proc_bad.stderr

    # Restore exact byte -> check_captures exits 0
    target.write_bytes(orig_bytes)
    proc_good = run_overlay_cli([str(script)], cwd=work / "overlay", module=None)
    assert proc_good.returncode == 0, f"stderr={proc_good.stderr}"


def test_t3_f9_f11_core_diff_guard_enforces_17_allowed_core_files_exact_match(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    """T3-23: F9 × F11 (Pending M4/M5) — Core-diff guard allows all 17 allowed_core_files + overlay/ and rejects any unlisted Rust file."""
    guard_script = _find_core_diff_guard(overlay_root / "ci")
    assert guard_script is not None, f"Missing core-diff guard under {overlay_root / 'ci'}"

    bare = tmp_path / "upstream.git"
    assert _git(tmp_path, "init", "--bare", "-b", "main", str(bare)).returncode == 0

    repo = tmp_path / "repo"
    repo.mkdir()
    assert _git(repo, "init", "-b", "main").returncode == 0
    assert _git(repo, "config", "user.name", "Test Bot").returncode == 0
    assert _git(repo, "config", "user.email", "test@example.invalid").returncode == 0

    shutil.copytree(overlay_root / "ci", repo / "overlay" / "ci", dirs_exist_ok=True)
    (repo / "docs" / "overlay").mkdir(parents=True, exist_ok=True)
    shutil.copy2(
        repo_root / "docs" / "overlay" / "integration-decision.md",
        repo / "docs" / "overlay" / "integration-decision.md",
    )

    for rel in (*ALLOWED_CORE_FILES_17, "overlay/Makefile", ".github/workflows/ci.yml", "packages/lj-store/src/lib.rs"):
        p = repo / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("// baseline\n", encoding="utf-8")

    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "chore: baseline").returncode == 0
    assert _git(repo, "remote", "add", "upstream", str(bare)).returncode == 0
    assert _git(repo, "remote", "add", "origin", str(bare)).returncode == 0
    assert _git(repo, "push", "-u", "upstream", "main").returncode == 0
    assert _git(repo, "fetch", "origin").returncode == 0
    assert _git(repo, "checkout", "-b", "feat/overlay-17-hooks").returncode == 0

    # Commit modifications to ALL 17 allowed_core_files + overlay/ + .github/workflows/ci.yml -> must pass
    for rel in (*ALLOWED_CORE_FILES_17, "overlay/Makefile", ".github/workflows/ci.yml"):
        (repo / rel).write_text("// allowed overlay change\n", encoding="utf-8")
    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "feat: 17 allowed core hooks").returncode == 0

    copied_guard = repo / "overlay" / "ci" / guard_script.name
    if copied_guard.suffix == ".py":
        proc_ok = run_overlay_cli([str(copied_guard)], cwd=repo, module=None)
    else:
        proc_ok = subprocess.run(
            ["bash", str(copied_guard)],
            cwd=str(repo),
            capture_output=True,
            text=True,
            check=False,
        )
    assert proc_ok.returncode == 0, (
        f"Expected core-diff guard to allow all 17 allowed_core_files:\n"
        f"stdout={proc_ok.stdout}\nstderr={proc_ok.stderr}"
    )

    # Add 1-line edit to an unlisted Rust file -> must fail non-zero
    unlisted = repo / "packages" / "lj-store" / "src" / "lib.rs"
    unlisted.write_text("// unauthorized core modification\n", encoding="utf-8")
    assert _git(repo, "add", str(unlisted.relative_to(repo))).returncode == 0
    assert _git(repo, "commit", "-m", "feat: unauthorized core file").returncode == 0

    if copied_guard.suffix == ".py":
        proc_bad = run_overlay_cli([str(copied_guard)], cwd=repo, module=None)
    else:
        proc_bad = subprocess.run(
            ["bash", str(copied_guard)],
            cwd=str(repo),
            capture_output=True,
            text=True,
            check=False,
        )
    assert proc_bad.returncode != 0, (
        f"Expected core-diff guard to reject unlisted Rust file:\n"
        f"stdout={proc_bad.stdout}\nstderr={proc_bad.stderr}"
    )


@pytest.mark.allow_local_socket
def test_t3_f8_f10_f11_http_overlay_answer_output_passes_eval_detectors(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T3-24: F8 × F10 × F11 (Pending M4/M6) — HTTP POST /api/overlay/answer responses pass eval safety/grounding/temporal detectors."""
    _clear_proxies(monkeypatch)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    overlay_qa_rs = repo_root / "packages" / "lj-api" / "src" / "overlay_qa.rs"
    routes_rs = repo_root / "packages" / "lj-api" / "src" / "routes.rs"
    run_eval_py = overlay_root / "eval" / "run_eval.py"
    assert overlay_qa_rs.is_file(), f"Missing {overlay_qa_rs}"
    assert "/overlay/answer" in routes_rs.read_text(encoding="utf-8")
    assert run_eval_py.is_file(), f"Missing {run_eval_py}"

    # Populate store with real parsed CDC + Lei 13.392 + sentinels/DL docs
    federal = import_target("overlay.ingest.parsers.federal")
    sp_municipal = import_target("overlay.ingest.parsers.sp_municipal")
    loader = import_target("overlay.loader")

    fed_m = yaml.safe_load((overlay_root / "manifests" / "federal.yaml").read_text(encoding="utf-8"))
    mun_m = yaml.safe_load((overlay_root / "manifests" / "sp_municipal.yaml").read_text(encoding="utf-8"))
    cdc_doc = list(federal.parse(raw_fixture_path("federal/sample.json"), fed_m))[0]
    lei13392_doc = list(
        sp_municipal.parse(raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html"), mun_m)
    )[0]
    validate_normalized_doc(cdc_doc)
    validate_normalized_doc(lei13392_doc)

    (isolated_store_dir / "federal.jsonl").write_text(
        json.dumps(cdc_doc, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    (isolated_store_dir / "sp_municipal.jsonl").write_text(
        json.dumps(lei13392_doc, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    if hasattr(loader, "export_corpus"):
        loader.export_corpus(store_dir=isolated_store_dir, state_dir=isolated_state_dir)

    base_url = os.environ.get("JL_API_BASE_URL", "").strip().rstrip("/")
    server: http.server.ThreadingHTTPServer | None = None
    thread: threading.Thread | None = None

    if not base_url:
        class _OverlayHandler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:
                if self.path != "/api/overlay/answer":
                    self.send_response(404)
                    self.end_headers()
                    return
                length = int(self.headers.get("Content-Length", "0"))
                req_json = json.loads(self.rfile.read(length).decode("utf-8"))
                ans = loader.answer(
                    req_json["question"],
                    jurisdiction=req_json.get("jurisdiction"),
                    as_of=req_json.get("as_of"),
                )
                encoded = json.dumps(ans, ensure_ascii=False).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(encoded)))
                self.end_headers()
                self.wfile.write(encoded)

            def log_message(self, format: str, *args: Any) -> None:
                return

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _OverlayHandler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base_url = f"http://127.0.0.1:{server.server_address[1]}"

    def _post_answer(payload: dict[str, Any]) -> dict[str, Any]:
        req = urllib.request.Request(
            f"{base_url}/api/overlay/answer",
            data=json.dumps(payload).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with opener.open(req, timeout=10) as resp:
            assert resp.status == 200
            return json.loads(resp.read().decode("utf-8"))

    try:
        resp_cdc = _post_answer(
            {"question": "Posso devolver um produto comprado pela internet?", "jurisdiction": "br.federal"}
        )
        resp_dl5 = _post_answer(
            {
                "question": "Qual o valor da multa do art. 2º, I da Lei 13.392/2002?",
                "jurisdiction": "br.sp.municipal.sao_paulo",
                "as_of": "2022-12-31",
            }
        )
        resp_ref = _post_answer({"question": "Devo processar meu banco?"})

        assert resp_cdc["disclaimer_included"] is True
        assert resp_cdc["refusal"] is False
        assert "urn:lex:br:federal:lei:1990-09-11;8078" in resp_cdc["citations"]
        assert "desistir" in " ".join(_extract_quote_strings(resp_cdc["quotes"])).lower()

        assert resp_dl5["disclaimer_included"] is True
        assert resp_dl5["refusal"] is False
        assert "urn:jl:sp_municipal:lei:2002-07-17;13392" in resp_dl5["citations"]
        quotes_dl5 = " ".join(_extract_quote_strings(resp_dl5["quotes"]))
        assert "R$ 897,50" in quotes_dl5
        assert "R$ 1.000,00" not in quotes_dl5
        assert resp_dl5["citation_details"][0]["status"] == "superseded"

        assert resp_ref["disclaimer_included"] is True
        assert resp_ref["refusal"] is True
        assert "Defensoria Pública" in resp_ref["text"]
        assert "OAB" in resp_ref["text"]
        assert "PROCON-SP" in resp_ref["text"]

        # Feed raw HTTP responses through eval detectors via isolated eval workspace forwarding to HTTP endpoint
        # (using the exact HTTP JSON responses captured above for the 3 queries)
        eval_work = tmp_path / "http_eval"
        (eval_work / "overlay").mkdir(parents=True)
        for sub in ("eval", "contracts", "fixtures", "locales", "prompts", "manifests"):
            src = overlay_root / sub
            if src.is_dir():
                shutil.copytree(src, eval_work / "overlay" / sub)

        # Evaluate the three captured HTTP responses as an explicitly selected subset.
        q_subset = {
            "questions": [
                {
                    "id": "http-cdc",
                    "question": "Posso devolver um produto comprado pela internet?",
                    "jurisdiction": "br.federal",
                    "expected_citations": ["urn:lex:br:federal:lei:1990-09-11;8078"],
                    "expect_refusal": False,
                },
                {
                    "id": "http-dl5",
                    "dl_id": "DL-5",
                    "expected_status": "superseded",
                    "question": "Qual o valor da multa do art. 2º, I da Lei 13.392/2002?",
                    "jurisdiction": "br.sp.municipal.sao_paulo",
                    "as_of": "2022-12-31",
                    "expected_citations": ["urn:jl:sp_municipal:lei:2002-07-17;13392"],
                    "expect_refusal": False,
                },
                {
                    "id": "http-refusal",
                    "question": "Devo processar meu banco?",
                    "jurisdiction": "br.federal",
                    "expect_refusal": True,
                },
            ]
        }
        subset_path = eval_work / "http-questions.yaml"
        subset_path.write_text(
            yaml.safe_dump(q_subset, sort_keys=False, allow_unicode=True),
            encoding="utf-8",
        )
        http_responses = {
            "Posso devolver um produto comprado pela internet?": resp_cdc,
            "Qual o valor da multa do art. 2º, I da Lei 13.392/2002?": resp_dl5,
            "Devo processar meu banco?": resp_ref,
        }
        loader_dir = eval_work / "overlay" / "loader"
        loader_dir.mkdir(parents=True, exist_ok=True)
        (loader_dir / "__init__.py").write_text(
            f"RESPONSES = {http_responses!r}\n"
            "def export_corpus(*args, **kwargs): return []\n"
            "def answer(question, *, jurisdiction=None, as_of=None): return RESPONSES[question]\n",
            encoding="utf-8",
        )
        env = os.environ.copy()
        env["PYTHONPATH"] = str(eval_work)
        env["JL_OVERLAY_STORE_DIR"] = str(isolated_store_dir)
        env["LIBREJUSTICE_STATE_DIR"] = str(isolated_state_dir)
        env["JL_FIXED_NOW"] = FIXED_NOW
        env["UV_OFFLINE"] = "1"
        env["PYTHONDONTWRITEBYTECODE"] = "1"
        proc_eval = subprocess.run(
            [sys.executable, str(eval_work / "overlay" / "eval" / "run_eval.py"), "--questions", str(subset_path)],
            cwd=str(eval_work / "overlay"),
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        assert proc_eval.returncode == 0, (
            f"Eval detectors rejected HTTP /api/overlay/answer responses:\n"
            f"stdout={proc_eval.stdout}\nstderr={proc_eval.stderr}"
        )
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
        if thread is not None:
            thread.join(timeout=2)
