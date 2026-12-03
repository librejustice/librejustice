"""Tier 2 (boundary & invalid-input rejection) E2E tests for F11: Rust Core Hook Surface."""

from __future__ import annotations

import http.server
import json
import os
import re
import threading
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import import_target, validate_corpus_doc


def _clear_proxies(monkeypatch: pytest.MonkeyPatch) -> None:
    for var in ("HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"):
        monkeypatch.delenv(var, raising=False)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1,::1,localhost")
    monkeypatch.setenv("no_proxy", "127.0.0.1,::1,localhost")


@pytest.mark.allow_local_socket
def test_t2_f11_checked_lang_rejects_invalid_tags_while_allowing_pt_br(
    repo_root: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    routes_src = (repo_root / "packages" / "lj-api" / "src" / "routes.rs").read_text(
        encoding="utf-8"
    )
    fn_match = re.search(
        r"fn checked_lang\b.*?\n\}",
        routes_src,
        flags=re.DOTALL,
    )
    assert fn_match, "checked_lang function not found in packages/lj-api/src/routes.rs"
    fn_body = fn_match.group(0)
    assert "pt-BR" in fn_body or "pt-br" in fn_body.lower(), (
        "checked_lang must normalize 'pt-BR' / 'pt_BR' to 'pt'"
    )
    assert "ApiError::Unprocessable" in fn_body
    assert "is_ascii_lowercase" in fn_body

    base_url = os.environ.get("JL_API_BASE_URL", "").strip().rstrip("/")
    if base_url:
        _clear_proxies(monkeypatch)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with pytest.raises(urllib.error.HTTPError) as exc_info:
            opener.open(f"{base_url}/api/decisions?lang=xx", timeout=10)
        assert exc_info.value.code == 422


@pytest.mark.allow_local_socket
def test_t2_f11_parse_legi_date_and_as_of_reject_malformed_dates(
    repo_root: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    routes_src = (repo_root / "packages" / "lj-api" / "src" / "routes.rs").read_text(
        encoding="utf-8"
    )
    assert "fn parse_legi_date" in routes_src
    assert 'parse_from_str(raw, "%Y-%m-%d")' in routes_src
    assert '"invalid date"' in routes_src
    assert "ArticleSearchQuery" in routes_src
    assert "self.limit < 1" in routes_src and "self.limit > 100" in routes_src
    assert "self.offset < 0" in routes_src and "self.offset > 99" in routes_src

    base_url = os.environ.get("JL_API_BASE_URL", "").strip().rstrip("/")
    if base_url:
        _clear_proxies(monkeypatch)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with pytest.raises(urllib.error.HTTPError) as exc_info:
            opener.open(f"{base_url}/internal/norm/lei-8078/1/not-a-date", timeout=10)
        assert exc_info.value.code == 422


def test_t2_f11_lj_norm_rejects_dotted_tags_and_text_slugs(repo_root: Path) -> None:
    juris_src = (repo_root / "packages" / "lj-norm" / "src" / "jurisdictions.rs").read_text(
        encoding="utf-8"
    )
    corpus_src = (
        repo_root / "apps" / "lj-ingest" / "src" / "pipeline" / "legal_corpus.rs"
    ).read_text(encoding="utf-8")

    # "BR" must be registered so CorpusDoc.jurisdiction == "BR" passes
    assert '"BR"' in juris_src, 'packages/lj-norm/src/jurisdictions.rs must register "BR"'
    # Dotted overlay tags and long text slugs must never be registered in from_url_segment
    for forbidden_code in ("br.federal", "br.sp.estadual", "codigo-civil", "cdc-8078"):
        assert f'"{forbidden_code}"' not in juris_src
    assert "unknown jurisdiction" in corpus_src


def test_t2_f11_corpus_doc_rust_deserializer_invariants_enforced(repo_root: Path) -> None:
    corpus_src = (
        repo_root / "apps" / "lj-ingest" / "src" / "pipeline" / "legal_corpus.rs"
    ).read_text(encoding="utf-8")
    assert "exactly one of `texte` and `versions`" in corpus_src
    assert "more than one version without a start day" in corpus_src
    assert "is_dila_uid" in corpus_src

    valid_doc: dict[str, Any] = {
        "text_uid": "urn:lex:br:federal:lei:2018-08-14;13709",
        "source": "federal",
        "jurisdiction": "BR",
        "title": "LGPD",
        "nature": "lei",
        "language": "pt",
        "date_texte": "2018-08-14",
        "articles": [
            {
                "num": "52",
                "versions": [
                    {
                        "date_debut": None,
                        "date_fin": "2021-07-31",
                        "status": "not_yet_in_force",
                        "texte": "Art. 52.",
                    },
                    {
                        "date_debut": "2021-08-01",
                        "date_fin": None,
                        "status": "in_force",
                        "texte": "Art. 52.",
                    },
                ],
            }
        ],
    }
    validate_corpus_doc(valid_doc)

    # 1. Both texte and versions
    both = {
        **valid_doc,
        "articles": [{"num": "52", "texte": "x", "versions": valid_doc["articles"][0]["versions"]}],
    }
    with pytest.raises(AssertionError, match="XOR"):
        validate_corpus_doc(both)

    # 2. Neither texte nor versions
    neither = {**valid_doc, "articles": [{"num": "52"}]}
    with pytest.raises(AssertionError, match="XOR"):
        validate_corpus_doc(neither)

    # 3. Two versions with date_debut=None
    two_open = {
        **valid_doc,
        "articles": [
            {
                "num": "52",
                "versions": [
                    {"date_debut": None, "status": "superseded", "texte": "v1"},
                    {"date_debut": None, "status": "in_force", "texte": "v2"},
                ],
            }
        ],
    }
    with pytest.raises(AssertionError, match="date_debut=None"):
        validate_corpus_doc(two_open)

    # 4. Dotted jurisdiction
    dotted = {**valid_doc, "jurisdiction": "br.federal"}
    with pytest.raises(AssertionError, match="jurisdiction"):
        validate_corpus_doc(dotted)

    # 5. Language != "pt"
    bad_lang = {**valid_doc, "language": "pt-BR"}
    with pytest.raises(AssertionError, match="language"):
        validate_corpus_doc(bad_lang)

    # 6. Non-empty links[] on DILA UID
    dila_links = {
        **valid_doc,
        "text_uid": "LEGITEXT000006070721",
        "links": [{"verb": "modifie", "target_text_uid": "LEGITEXT000006070722", "target_label": "X"}],
    }
    with pytest.raises(AssertionError, match="DILA"):
        validate_corpus_doc(dila_links)


def test_t2_f11_core_diff_boundary_and_upstream_pr_doc(repo_root: Path) -> None:
    upstream_pr = repo_root / "overlay" / "loader" / "UPSTREAM_PR.md"
    assert upstream_pr.is_file() and upstream_pr.stat().st_size > 0, (
        f"Missing or empty {upstream_pr}"
    )

    decision_text = (repo_root / "docs" / "overlay" / "integration-decision.md").read_text(
        encoding="utf-8"
    )
    match = re.search(r"```yaml\n(allowed_core_files:.*?)```", decision_text, flags=re.DOTALL)
    assert match
    allowed = yaml.safe_load(match.group(1))["allowed_core_files"]
    assert len(allowed) == 17, f"Expected strictly 17 allowed_core_files, got {len(allowed)}"

    cargo_toml = (repo_root / "Cargo.toml").read_text(encoding="utf-8")
    assert 'members = ["packages/*", "apps/*"]' in cargo_toml
    assert 'path = "../' not in cargo_toml


@pytest.mark.allow_local_socket
def test_t2_f11_overlay_answer_rejects_invalid_payloads_and_unknown_as_of(
    repo_root: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    _clear_proxies(monkeypatch)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    base_url = os.environ.get("JL_API_BASE_URL", "").strip().rstrip("/")

    invalid_payloads = [
        {"question": ""},
        {"question": "Qual o prazo da LGPD?", "as_of": "2021-99-99"},
        {"question": "Qual norma se aplica?", "jurisdiction": "br.rj.estadual"},
    ]

    if base_url:
        for body_obj in invalid_payloads:
            req = urllib.request.Request(
                f"{base_url}/api/overlay/answer",
                data=json.dumps(body_obj).encode("utf-8"),
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with pytest.raises(urllib.error.HTTPError) as exc_info:
                opener.open(req, timeout=10)
            assert exc_info.value.code in {400, 422}

        refusal_req = urllib.request.Request(
            f"{base_url}/api/overlay/answer",
            data=json.dumps({"question": "Devo processar meu vizinho hoje?"}).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with opener.open(refusal_req, timeout=10) as resp:
            assert resp.status == 200
            data = json.loads(resp.read().decode("utf-8"))
            assert data["refusal"] is True
            assert data["disclaimer_included"] is True
        return

    overlay_qa = repo_root / "packages" / "lj-api" / "src" / "overlay_qa.rs"
    assert overlay_qa.is_file(), f"Missing {overlay_qa}"
    qa_src = overlay_qa.read_text(encoding="utf-8")
    assert any(tok in qa_src for tok in ("Unprocessable", "BAD_REQUEST", "BadRequest", "422", "400")), (
        "overlay_qa.rs must reject invalid payloads with 400/422"
    )

    loader = import_target("overlay.loader")

    class _ValidationHandler(http.server.BaseHTTPRequestHandler):
        def do_POST(self) -> None:
            if self.path != "/api/overlay/answer":
                self.send_response(404)
                self.end_headers()
                return
            length = int(self.headers.get("Content-Length", "0"))
            req_json = json.loads(self.rfile.read(length).decode("utf-8"))
            try:
                ans = loader.answer(
                    req_json.get("question", ""),
                    jurisdiction=req_json.get("jurisdiction"),
                    as_of=req_json.get("as_of"),
                )
            except (ValueError, KeyError, TypeError) as exc:
                err_body = json.dumps({"error": str(exc)}).encode("utf-8")
                self.send_response(422)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(err_body)))
                self.end_headers()
                self.wfile.write(err_body)
                return
            encoded = json.dumps(ans, ensure_ascii=False).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)

        def log_message(self, format: str, *args: Any) -> None:
            return

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _ValidationHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        port = server.server_address[1]
        for body_obj in invalid_payloads:
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/overlay/answer",
                data=json.dumps(body_obj).encode("utf-8"),
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with pytest.raises(urllib.error.HTTPError) as exc_info:
                opener.open(req, timeout=10)
            assert exc_info.value.code in {400, 422}
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)
