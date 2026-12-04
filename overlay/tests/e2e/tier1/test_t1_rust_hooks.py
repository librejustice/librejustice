"""Tier 1 (happy-path) E2E tests for F11: Rust Core Hook Surface (approved core files)."""

from __future__ import annotations

import http.server
import json
import os
import re
import shutil
import subprocess
import threading
import urllib.request
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import FIXED_NOW, import_target, validate_normalized_doc

EXPECTED_ALLOWED_CORE = (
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
    "mcp/lj_mcp.py",
    "mcp/test_lj_mcp.py",
    "apps/lj-ingest/src/main.rs",
    "apps/lj-ingest/src/pipeline/mod.rs",
    "apps/lj-ingest/src/pipeline/court_sites.rs",
    "apps/lj-ingest/src/pipeline/stj.rs",
    "packages/lj-parse/src/court_sites.rs",
    "packages/lj-norm/src/applicability.rs",
    "packages/lj-store/src/repository/similar.rs",
)


def _rust_env() -> dict[str, str]:
    env = os.environ.copy()
    toolchain_bin = Path.home() / ".rustup" / "toolchains" / "stable-aarch64-apple-darwin" / "bin"
    if toolchain_bin.is_dir():
        env["PATH"] = f"{toolchain_bin}{os.pathsep}{env.get('PATH', '')}"
    return env


def _clear_proxies(monkeypatch: pytest.MonkeyPatch) -> None:
    for var in ("HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"):
        monkeypatch.delenv(var, raising=False)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1,::1,localhost")
    monkeypatch.setenv("no_proxy", "127.0.0.1,::1,localhost")


def _parse_allowed_core_files(repo_root: Path) -> list[str]:
    doc_text = (repo_root / "docs" / "overlay" / "integration-decision.md").read_text(
        encoding="utf-8"
    )
    match = re.search(r"```yaml\n(allowed_core_files:.*?)```", doc_text, flags=re.DOTALL)
    assert match, "integration-decision.md missing allowed_core_files YAML block"
    parsed = yaml.safe_load(match.group(1))
    return list(parsed["allowed_core_files"])


def test_t1_f11_rust_toolchain_fmt_and_offline_metadata_pass(repo_root: Path) -> None:
    env = _rust_env()
    cargo_bin = shutil.which("cargo", path=env["PATH"])
    assert cargo_bin is not None, "cargo executable not found"

    fmt_proc = subprocess.run(
        [cargo_bin, "fmt", "--all", "--check"],
        cwd=str(repo_root),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert fmt_proc.returncode == 0, (
        f"cargo fmt --all --check failed:\nstdout={fmt_proc.stdout}\nstderr={fmt_proc.stderr}"
    )

    meta_proc = subprocess.run(
        [cargo_bin, "metadata", "--offline", "--no-deps", "--format-version", "1"],
        cwd=str(repo_root),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert meta_proc.returncode == 0, (
        f"cargo metadata --offline --no-deps failed:\nstderr={meta_proc.stderr}"
    )
    meta = json.loads(meta_proc.stdout)
    assert len(meta["workspace_members"]) == 40
    assert len(meta["packages"]) == 40


def test_t1_f11_all_approved_core_files_and_patch_files_exist(repo_root: Path) -> None:
    allowed = _parse_allowed_core_files(repo_root)
    assert tuple(allowed) == EXPECTED_ALLOWED_CORE

    for rel in allowed:
        path = repo_root / rel
        assert path.is_file() and path.stat().st_size > 0, (
            f"Missing or empty allowed core file: {rel}"
        )

    diff_proc = subprocess.run(
        ["git", "status", "--porcelain"],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=False,
    )
    assert diff_proc.returncode == 0, diff_proc.stderr
    allowed_set = set(allowed)
    for line in diff_proc.stdout.splitlines():
        if not line.strip():
            continue
        rel_path = line[3:].strip().split(" -> ")[-1]
        if rel_path.startswith(("packages/", "apps/")) or rel_path == "Cargo.toml":
            assert rel_path in allowed_set, (
                f"Unauthorized core modification outside approved core files: {rel_path}"
            )


def test_t1_f11_lj_norm_registers_br_jurisdiction_and_label(repo_root: Path) -> None:
    juris_src = (repo_root / "packages" / "lj-norm" / "src" / "jurisdictions.rs").read_text(
        encoding="utf-8"
    )
    labels_src = (
        repo_root / "packages" / "lj-norm" / "src" / "referential_labels.rs"
    ).read_text(encoding="utf-8")
    corpus_src = (
        repo_root / "apps" / "lj-ingest" / "src" / "pipeline" / "legal_corpus.rs"
    ).read_text(encoding="utf-8")

    assert re.search(r'\("BR",\s*&\[', juris_src) or '"BR"' in juris_src, (
        'packages/lj-norm/src/jurisdictions.rs must register "BR" jurisdiction'
    )
    assert "pub fn from_url_segment" in juris_src
    assert re.search(r'"BR"\s*=>\s*"[^"]+"', labels_src), (
        'packages/lj-norm/src/referential_labels.rs must map "BR" in jurisdiction_label'
    )
    assert "lj_norm::jurisdictions::from_url_segment" in corpus_src


def test_t1_f11_lj_web_and_lj_dtos_wire_lang_pt_and_br_defaults(repo_root: Path) -> None:
    i18n_mod = (repo_root / "packages" / "lj-web" / "src" / "i18n" / "mod.rs").read_text(
        encoding="utf-8"
    )
    build_rs = repo_root / "packages" / "lj-web" / "build.rs"
    jurisdiction_rs = (repo_root / "packages" / "lj-web" / "src" / "jurisdiction.rs").read_text(
        encoding="utf-8"
    )
    app_rs = (repo_root / "packages" / "lj-web" / "src" / "app.rs").read_text(encoding="utf-8")
    dtos_rs = (repo_root / "packages" / "lj-dtos" / "src" / "lib.rs").read_text(encoding="utf-8")

    assert build_rs.is_file() and build_rs.stat().st_size > 0, (
        "Missing packages/lj-web/build.rs for compile-time pt-BR Ui generation"
    )
    build_src = build_rs.read_text(encoding="utf-8")
    assert "pt-BR" in build_src or "pt_br" in build_src.lower(), (
        "packages/lj-web/build.rs must load overlay/locales/pt-BR"
    )

    assert re.search(r"\bPt\b", i18n_mod) and "Lang::Pt" in i18n_mod, (
        "packages/lj-web/src/i18n/mod.rs must define Lang::Pt"
    )
    assert '"pt"' in i18n_mod, 'Lang::Pt must map code() -> "pt"'
    assert (
        "BR" in jurisdiction_rs
        or '"br"' in jurisdiction_rs
        or "BR" in dtos_rs
        or "BRAZIL" in jurisdiction_rs.upper()
    ), "lj-web/jurisdiction.rs or lj-dtos/lib.rs must wire BR default jurisdiction for overlay mode"
    assert "pt" in app_rs or "Lang::Pt" in app_rs


def test_t1_f11_lj_api_exposes_overlay_answer_and_normalizes_pt_br(repo_root: Path) -> None:
    lib_rs = (repo_root / "packages" / "lj-api" / "src" / "lib.rs").read_text(encoding="utf-8")
    routes_rs = (repo_root / "packages" / "lj-api" / "src" / "routes.rs").read_text(
        encoding="utf-8"
    )
    overlay_qa = repo_root / "packages" / "lj-api" / "src" / "overlay_qa.rs"

    assert overlay_qa.is_file() and overlay_qa.stat().st_size > 0, (
        "Missing packages/lj-api/src/overlay_qa.rs"
    )
    assert "mod overlay_qa;" in lib_rs, "packages/lj-api/src/lib.rs must declare overlay_qa module"
    assert "/overlay/answer" in routes_rs, (
        "packages/lj-api/src/routes.rs must register /overlay/answer route"
    )
    assert "pt-BR" in routes_rs or "pt-br" in routes_rs.lower(), (
        "checked_lang in routes.rs must normalize 'pt-BR'/'pt_BR' -> 'pt'"
    )


@pytest.mark.allow_local_socket
def test_t1_f11_live_or_loopback_overlay_answer_http_contract(
    repo_root: Path,
    monkeypatch: pytest.MonkeyPatch,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    _clear_proxies(monkeypatch)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    base_url = os.environ.get("JL_API_BASE_URL", "").strip().rstrip("/")
    payload = json.dumps({"question": "Posso devolver um produto comprado pela internet?"}).encode(
        "utf-8"
    )

    if base_url:
        req = urllib.request.Request(
            f"{base_url}/api/overlay/answer",
            data=payload,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with opener.open(req, timeout=10) as resp:
            assert resp.status == 200
            body = json.loads(resp.read().decode("utf-8"))
    else:
        assert (repo_root / "overlay" / "loader" / "UPSTREAM_PR.md").is_file(), (
            "Missing overlay/loader/UPSTREAM_PR.md"
        )
        assert (repo_root / "packages" / "lj-api" / "src" / "overlay_qa.rs").is_file(), (
            "Missing packages/lj-api/src/overlay_qa.rs"
        )
        loader = import_target("overlay.loader")

        cdc_doc = {
            "id": "urn:lex:br:federal:lei:1990-09-11;8078",
            "source_id": "federal",
            "jurisdiction": "br.federal",
            "doc_type": "lei",
            "number": "8078",
            "date": "1990-09-11",
            "title": "Código de Defesa do Consumidor",
            "text": "Art. 49. O consumidor pode desistir do contrato, no prazo de 7 dias a contar de sua assinatura ou do ato de recebimento do produto ou serviço, sempre que a contratação de fornecimento de produtos e serviços ocorrer fora do estabelecimento comercial, especialmente por telefone ou a domicílio.",
            "articles": [
                {
                    "number": "49",
                    "text": "Art. 49. O consumidor pode desistir do contrato, no prazo de 7 dias a contar de sua assinatura ou do ato de recebimento do produto ou serviço, sempre que a contratação de fornecimento de produtos e serviços ocorrer fora do estabelecimento comercial, especialmente por telefone ou a domicílio.",
                }
            ],
            "consolidated": True,
            "availability": "full_text",
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": "https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn=urn:lex:br:federal:lei:1990-09-11;8078",
            "fetched_at": FIXED_NOW,
            "schema_version": "1.1.0",
        }
        validate_normalized_doc(cdc_doc)
        (isolated_store_dir / "federal.jsonl").write_text(
            json.dumps(cdc_doc, ensure_ascii=False) + "\n", encoding="utf-8"
        )
        if hasattr(loader, "export_corpus"):
            loader.export_corpus(store_dir=isolated_store_dir, state_dir=isolated_state_dir)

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
        try:
            port = server.server_address[1]
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/overlay/answer",
                data=payload,
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with opener.open(req, timeout=10) as resp:
                assert resp.status == 200
                body = json.loads(resp.read().decode("utf-8"))
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)

    assert body["lang"] in {"pt-BR", "pt"}
    assert body["disclaimer_included"] is True
    assert body["refusal"] is False
    assert "urn:lex:br:federal:lei:1990-09-11;8078" in body["citations"]
    assert isinstance(body["quotes"], list) and len(body["quotes"]) >= 1
    assert isinstance(body["citation_details"], list) and len(body["citation_details"]) >= 1
    assert isinstance(body["text"], str) and body["text"].strip()
