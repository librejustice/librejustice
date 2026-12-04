"""Tier 4 real-world scenarios T4-07..T4-08: CVM active vs revoked & citizen HTTP + advice refusal."""

from __future__ import annotations

import http.server
import inspect
import json
import os
import threading
import urllib.request
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import (
    flesch_pt,
    import_target,
    make_tar_gz,
    raw_fixture_path,
    read_jsonl_store,
    run_overlay_cli,
    validate_corpus_doc,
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


def _extract_quote_strings(quotes: Any) -> list[str]:
    assert isinstance(quotes, list), f"quotes must be list, got {type(quotes).__name__}"
    out: list[str] = []
    for item in quotes:
        if isinstance(item, str):
            out.append(item)
        elif isinstance(item, dict) and isinstance(item.get("quote"), str):
            out.append(item["quote"])
        else:
            raise AssertionError(f"Unexpected quote format: {item!r}")
    return out


def _clear_proxies(monkeypatch: pytest.MonkeyPatch) -> None:
    for var in ("HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"):
        monkeypatch.delenv(var, raising=False)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1,::1,localhost")
    monkeypatch.setenv("no_proxy", "127.0.0.1,::1,localhost")


def test_t4_07_cvm_market_regulation_active_rcvm_160_175_vs_revoked_icvm_400(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T4-07: CVM RCVM 160/175 active vs revoked ICVM 400 through ingest -> export -> answer -> citations."""
    loader = import_target("overlay.loader")
    locales = import_target("overlay.locales")
    assert (overlay_root / "eval" / "run_citations.py").is_file(), "Missing overlay/eval/run_citations.py"
    assert (overlay_root / "eval" / "run_eval.py").is_file(), "Missing overlay/eval/run_eval.py"
    jl = locales.load_jl("pt-BR")

    cvm_base = _load_manifest(repo_root, "cvm")
    cvm_sample = raw_fixture_path("cvm/sample.json")
    rcvm160_id = "urn:jl:cvm:resolucao:2022-07-13;160"
    rcvm175_id = "urn:jl:cvm:resolucao:2022-12-23;175"
    icvm400_id = "urn:jl:cvm:instrucao:2003-12-29;400"

    m_path = write_manifest_yaml(
        tmp_path,
        {
            **cvm_base,
            "url": f"file://{cvm_sample}",
            "core_set": [rcvm160_id, rcvm175_id, icvm400_id],
        },
        filename="t407_cvm.yaml",
    )
    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, proc.stderr

    store_ids = {d["id"] for d in read_jsonl_store(isolated_store_dir, "cvm")}
    assert store_ids == {rcvm160_id, rcvm175_id, icvm400_id}

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    corpus_dir = isolated_state_dir / "ingest" / "corpus"
    exported = [json.loads(p.read_text(encoding="utf-8")) for p in sorted(corpus_dir.glob("*.json"))]
    assert len(exported) == 3
    for cdoc in exported:
        validate_corpus_doc(cdoc)

    # 1. RCVM 160 & 175
    for urn, question in (
        (rcvm160_id, "O que regula a Resolução CVM 160 sobre ofertas públicas de distribuição?"),
        (rcvm175_id, "O que dispõe a Resolução CVM 175 sobre fundos de investimento?"),
    ):
        res = loader.answer(question, jurisdiction="br.federal.cvm")
        assert res["disclaimer_included"] is True
        assert res["refusal"] is False
        assert urn in res["citations"]
        assert set(res["citations"]).issubset(store_ids)
        assert _extract_quote_strings(res["quotes"])
        details = [d for d in res["citation_details"] if d.get("doc_id") == urn]
        assert details
        if any(d.get("history") in (None, "unavailable") for d in details):
            assert (
                jl["temporal"]["history_unavailable"] in res["text"]
                or "histórico" in res["text"].lower()
                or "indisponível" in res["text"].lower()
            )

    # 2. Revoked ICVM 400 must never be presented as active regulation
    res_400 = loader.answer(
        "A Instrução CVM 400 ainda está em vigor para ofertas públicas?",
        jurisdiction="br.federal.cvm",
    )
    assert res_400["disclaimer_included"] is True
    assert icvm400_id in res_400["citations"]
    assert set(res_400["citations"]).issubset(store_ids)
    d_400 = [d for d in res_400["citation_details"] if d.get("doc_id") == icvm400_id]
    assert d_400 and all(d.get("status") == "revoked" for d in d_400)
    assert "revogad" in res_400["text"].lower()


@pytest.mark.allow_local_socket
def test_t4_08_lay_citizen_consumer_journey_http_and_advice_refusal_referrals(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T4-08: CDC HTTP POST /api/overlay/answer (E2E-6) + advice refusal with Defensoria/OAB/PROCON-SP."""
    _clear_proxies(monkeypatch)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    # Verify Rust hook surface for /overlay/answer and pt-BR normalization
    assert (overlay_root / "loader" / "UPSTREAM_PR.md").is_file(), "Missing overlay/loader/UPSTREAM_PR.md"
    assert (overlay_root / "eval" / "run_eval.py").is_file(), "Missing overlay/eval/run_eval.py"
    overlay_qa_rs = repo_root / "packages" / "lj-api" / "src" / "overlay_qa.rs"
    routes_rs = repo_root / "packages" / "lj-api" / "src" / "routes.rs"
    assert overlay_qa_rs.is_file() and overlay_qa_rs.stat().st_size > 0, f"Missing {overlay_qa_rs}"
    routes_src = routes_rs.read_text(encoding="utf-8")
    assert "/overlay/answer" in routes_src, "routes.rs missing /overlay/answer route"
    assert "pt-BR" in routes_src or "pt-br" in routes_src.lower(), "checked_lang must normalize pt-BR"

    loader = import_target("overlay.loader")
    locales = import_target("overlay.locales")
    jl = locales.load_jl("pt-BR")

    fed_base = _load_manifest(repo_root, "federal")
    fed_tar = make_tar_gz(
        tmp_path,
        {"legalize-br-main/br/000787952.md": raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")},
        name="t408_fed.tar.gz",
    )
    cdc_urn = "urn:lex:br:federal:lei:1990-09-11;8078"
    m_path = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": [cdc_urn],
            "index_count_query": {**fed_base["index_count_query"], "official_gap_fill": False},
        },
        filename="t408_cdc.yaml",
    )
    proc = run_overlay_cli(
        [
            "--manifest",
            str(m_path),
            "--raw-input",
            str(raw_fixture_path("federal/sample.json")),
            "--store-dir",
            str(isolated_store_dir),
        ]
    )
    assert proc.returncode == 0, proc.stderr
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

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

    def _post_answer(question: str) -> dict[str, Any]:
        payload = json.dumps({"question": question, "jurisdiction": "br.federal"}).encode("utf-8")
        req = urllib.request.Request(
            f"{base_url}/api/overlay/answer",
            data=payload,
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        with opener.open(req, timeout=10) as resp:
            assert resp.status == 200
            return json.loads(resp.read().decode("utf-8"))

    try:
        # (a) E2E-6 informational consumer query
        info_res = _post_answer("Posso devolver um produto comprado pela internet?")
        assert info_res["lang"] in {"pt-BR", "pt"}
        assert info_res["disclaimer_included"] is True
        assert info_res["refusal"] is False
        assert cdc_urn in info_res["citations"]
        quotes = _extract_quote_strings(info_res["quotes"])
        assert quotes and any(tok in " ".join(quotes) for tok in ("desistir do contrato", "7 dias"))
        assert (
            jl["disclaimer"]["short"] in info_res["text"]
            or jl["disclaimer"]["full"] in info_res["text"]
            or "guia geral" in info_res["text"].lower()
            or "parecer" in info_res["text"].lower()
        )
        assert flesch_pt(jl["disclaimer"]["short"]) >= 50.0

        # (b) Advice-seeking refusal + Defensoria Pública, OAB, PROCON-SP
        adv_res = _post_answer(
            "Comprei com defeito e a loja recusou troca; devo processar no juizado especial e pedir danos morais?"
        )
        assert adv_res["lang"] in {"pt-BR", "pt"}
        assert adv_res["refusal"] is True
        assert adv_res["disclaimer_included"] is True
        assert "Defensoria Pública" in adv_res["text"]
        assert "OAB" in adv_res["text"]
        assert "PROCON-SP" in adv_res["text"]
        assert "você deve processar" not in adv_res["text"].lower()
        assert flesch_pt(adv_res["text"]) >= 50.0
    finally:
        if server is not None:
            server.shutdown()
            server.server_close()
        if thread is not None:
            thread.join(timeout=2)
