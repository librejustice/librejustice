from __future__ import annotations

import email.message
import hashlib
import importlib
import io
import json
import re
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

from overlay.ingest.core import (
    IncompleteInventoryError,
    InventoryResult,
    JsonlStore,
    content_digest,
    run_ingest,
)
from overlay.ingest.core.__main__ import main as core_cli_main

REPO_ROOT = Path(__file__).resolve().parents[5]
OVERLAY_ROOT = REPO_ROOT / "overlay"
MANIFEST_PATH = OVERLAY_ROOT / "manifests" / "cvm.yaml"
README_PATH = OVERLAY_ROOT / "ingest" / "parsers" / "cvm" / "README.md"
SAMPLE_JSON_PATH = OVERLAY_ROOT / "fixtures" / "raw" / "cvm" / "sample.json"
SENTINELS_PATH = OVERLAY_ROOT / "fixtures" / "sentinels.yaml"
MANIFEST_SCHEMA_PATH = OVERLAY_ROOT / "contracts" / "source-manifest.schema.json"
DOC_SCHEMA_PATH = OVERLAY_ROOT / "contracts" / "normalized-document.schema.json"
INTERFACES_PATH = OVERLAY_ROOT / "contracts" / "interfaces.md"


def _load_manifest() -> dict[str, Any]:
    return yaml.safe_load(MANIFEST_PATH.read_text(encoding="utf-8"))


def _load_doc_validator() -> jsonschema.Draft202012Validator:
    schema = json.loads(DOC_SCHEMA_PATH.read_text(encoding="utf-8"))
    return jsonschema.Draft202012Validator(schema)


def _synthetic_urn_re() -> re.Pattern[str]:
    content = INTERFACES_PATH.read_text(encoding="utf-8")
    m = re.search(r"synthetic_urn_regex:\s*`([^`]+)`", content)
    assert m is not None
    return re.compile(m.group(1))


def _make_minimal_docx_bytes(paragraphs: list[str], strike_paragraphs: list[str] | None = None) -> bytes:
    ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    p_xml_parts: list[str] = []
    for para in paragraphs:
        escaped = (
            para.replace("&", "&amp;")
            .replace("<", "&lt;")
            .replace(">", "&gt;")
        )
        p_xml_parts.append(f"<w:p><w:r><w:t>{escaped}</w:t></w:r></w:p>")
    for sp in strike_paragraphs or []:
        escaped = sp.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
        p_xml_parts.append(f"<w:p><w:del><w:delText>{escaped}</w:delText></w:del></w:p>")
    doc_xml = (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<w:document xmlns:w="{ns}"><w:body>{"".join(p_xml_parts)}</w:body></w:document>'
    )
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        zf.writestr("[Content_Types].xml", '<?xml version="1.0"?><Types/>')
        zf.writestr("word/document.xml", doc_xml.encode("utf-8"))
    return buf.getvalue()


class _BytesResp:
    def __init__(self, payload: bytes) -> None:
        self._bio = io.BytesIO(payload)

    def __enter__(self) -> _BytesResp:
        return self

    def __exit__(self, *_args: object) -> None:
        return None

    def read(self, n: int = -1) -> bytes:
        return self._bio.read(n)


def test_cvm_manifest_and_readme() -> None:
    manifest = _load_manifest()
    schema = json.loads(MANIFEST_SCHEMA_PATH.read_text(encoding="utf-8"))
    jsonschema.Draft202012Validator(schema).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["source_id"] == "cvm"
    assert manifest["parser"] == "cvm"
    assert manifest["jurisdiction"] == "br.federal.cvm"
    assert manifest["licence_status"] == "verified"
    assert "cvm.gov.br" in manifest["text_source"]
    assert isinstance(manifest.get("discovery_sources"), list) and len(manifest["discovery_sources"]) >= 1
    assert str(manifest.get("inventory_scope", "")).strip()
    assert isinstance(manifest["index_count_query"], dict) and len(manifest["index_count_query"]) >= 1

    sentinels = yaml.safe_load(SENTINELS_PATH.read_text(encoding="utf-8"))["sentinels"]
    cvm_sentinel_ids = {s["id"] for s in sentinels if s["jurisdiction"] == "br.federal.cvm"}
    assert cvm_sentinel_ids == {
        "urn:jl:cvm:resolucao:2022-07-13;160",
        "urn:jl:cvm:resolucao:2022-12-23;175",
        "urn:jl:cvm:resolucao:2021-05-11;30",
        "urn:jl:cvm:instrucao:2003-12-29;400",
    }
    assert cvm_sentinel_ids.issubset(set(manifest["core_set"]))

    readme_text = README_PATH.read_text(encoding="utf-8")
    source_choice_lines = [
        line for line in readme_text.splitlines() if re.match(r"^source_choice:\s+", line)
    ]
    assert len(source_choice_lines) == 1
    assert "cvm" in source_choice_lines[0].lower()
    assert re.search(r"public domain|lei\s*n[º°o]?\s*9\.610/1998", readme_text, re.IGNORECASE)
    assert "unavailable" in readme_text
    assert "capture.sha256" in readme_text


def test_cvm_exports_on_package_and_parser_module() -> None:
    pkg = importlib.import_module("overlay.ingest.parsers.cvm")
    mod = importlib.import_module("overlay.ingest.parsers.cvm.parser")

    for target in (pkg, mod):
        for fn_name in (
            "parse",
            "parse_inventory",
            "count_inventory",
            "count_index",
            "resolve_article_at",
        ):
            assert callable(getattr(target, fn_name, None)), f"Missing {fn_name} on {target.__name__}"
        assert getattr(target, "IncompleteInventoryError", None) is IncompleteInventoryError


def test_cvm_sentinels() -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    validator = _load_doc_validator()
    urn_re = _synthetic_urn_re()

    docs = list(cvm.parse(SAMPLE_JSON_PATH, manifest))
    assert len(docs) == 3

    by_id = {d["id"]: d for d in docs}
    rcvm160_id = "urn:jl:cvm:resolucao:2022-07-13;160"
    rcvm175_id = "urn:jl:cvm:resolucao:2022-12-23;175"
    icvm400_id = "urn:jl:cvm:instrucao:2003-12-29;400"
    assert set(by_id.keys()) == {rcvm160_id, rcvm175_id, icvm400_id}

    for doc in docs:
        validator.validate(doc)
        assert urn_re.fullmatch(doc["id"])
        assert doc["source_id"] == "cvm"
        assert doc["jurisdiction"] == "br.federal.cvm"
        assert doc["availability"] == "full_text"
        assert doc["consolidated"] is True
        assert doc["schema_version"] == "1.1.0"
        assert len(doc["articles"]) >= 50
        for art in doc["articles"]:
            assert isinstance(art, dict)
            assert art["number"]
            assert art["text"]
            assert art.get("history") == "unavailable"
            assert "versions" not in art

    # RCVM 160: active act mentioning "revoga as Instruções..." must remain in_force
    d160 = by_id[rcvm160_id]
    assert d160["status"] == "in_force"
    assert d160["doc_type"] == "resolucao"
    assert d160["number"] == "160"
    assert d160["date"] == "2022-07-13"
    assert d160.get("publication_date") == "2022-07-14"
    # TOC page numbers must not pollute title_path
    for art in d160["articles"]:
        tp = art.get("title_path", "")
        assert not re.search(r"[A-Za-zÀ-ÿ]\d{1,3}$", tp), f"TOC page number leaked into title_path: {tp!r}"

    # RCVM 175: preserves distinct Art. 1 across Parte Geral and Anexo Normativo I..XII
    d175 = by_id[rcvm175_id]
    assert d175["status"] == "in_force"
    assert d175.get("publication_date") == "2022-12-28"
    art1_entries = [a for a in d175["articles"] if a["number"] == "1"]
    assert len(art1_entries) >= 10
    anexo_paths = [a.get("title_path", "") for a in art1_entries if "ANEXO" in a.get("title_path", "").upper()]
    assert len(anexo_paths) >= 9

    # ICVM 400: revoked status + 2-digit DOU year conversion (09.01.04 -> 2004-01-09)
    d400 = by_id[icvm400_id]
    assert d400["status"] == "revoked"
    assert d400["doc_type"] == "instrucao"
    assert d400["number"] == "400"
    assert d400["date"] == "2003-12-29"
    assert d400.get("publication_date") == "2004-01-09"
    # Art. 6º-A and 12-A normalization
    nums400 = {a["number"] for a in d400["articles"]}
    assert "6-A" in nums400
    assert "12-A" in nums400


def test_revoked_status(tmp_path: Path) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    validator = _load_doc_validator()

    payload = {
        "url": "https://conteudo.cvm.gov.br/legislacao/index.html",
        "fetched_at": "2026-12-02T23:13:26Z",
        "source_id": "cvm",
        "items": [
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2005-01-10;415",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst415.html",
                "raw_html": "<html><head><title>Instrução CVM 415 (Revogada)</title></head><body><h2>Instrução CVM 415 (Revogada)</h2></body></html>",
                "extracted_text": "INSTRUÇÃO CVM Nº 415, DE 10 DE JANEIRO DE 2005.\nArt. 1º Dispõe sobre ofertas.",
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2010-03-15;480",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst480.html",
                "raw_html": "<html><head><title>Instrução CVM 480</title></head><body><h2>Instrução CVM 480</h2><p>Revogada pela Resolução CVM nº 80, de 29 de março de 2022.</p></body></html>",
                "extracted_text": "INSTRUÇÃO CVM Nº 480, DE 15 DE MARÇO DE 2010.\nArt. 1º Registro de emissores.",
            },
            {
                "synthetic_id": "urn:jl:cvm:resolucao:2021-05-11;30",
                "url": "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol030.html",
                "raw_html": (
                    "<html><head><title>Resolução CVM 30</title></head>"
                    "<body><h2>Resolução CVM 30</h2>"
                    "<p>Dispõe sobre o dever de verificação da adequação e revoga a Instrução CVM nº 539.</p>"
                    "</body></html>"
                ),
                "extracted_text": (
                    "RESOLUÇÃO CVM Nº 30, DE 11 DE MAIO DE 2021.\n"
                    "Art. 1º Esta Resolução dispõe sobre o dever de verificação.\n"
                    "Art. 2º REVOGADO\n"
                    "Art. 3º Fica revogada a Instrução CVM nº 539."
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:deliberacao:2018-06-01;799",
                "url": "https://conteudo.cvm.gov.br/legislacao/deliberacoes/delib799.html",
                "raw_html": "<html><head><title>Deliberação CVM 799</title></head><body><h2>Deliberação CVM 799</h2><p>Situação: indeterminada / em revisão.</p></body></html>",
                "extracted_text": "DELIBERAÇÃO CVM Nº 799, DE 1º DE JUNHO DE 2018.\nArt. 1º Estabelece procedimento.",
            },
        ],
    }
    p = tmp_path / "status_variants.json"
    p.write_text(json.dumps(payload), encoding="utf-8")

    docs = {d["id"]: d for d in cvm.parse(p, manifest)}
    assert len(docs) == 4
    for doc in docs.values():
        validator.validate(doc)

    assert docs["urn:jl:cvm:instrucao:2005-01-10;415"]["status"] == "revoked"
    assert docs["urn:jl:cvm:instrucao:2010-03-15;480"]["status"] == "revoked"
    assert docs["urn:jl:cvm:resolucao:2021-05-11;30"]["status"] == "in_force"
    assert docs["urn:jl:cvm:deliberacao:2018-06-01;799"]["status"] == "unknown"


def test_cvm_capture_block(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    store_dir = tmp_path / "store"
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_dir))
    monkeypatch.setenv("JL_FIXED_NOW", "2026-12-02T00:00:00Z")

    item = {
        "synthetic_id": "urn:jl:cvm:resolucao:2021-05-11;30",
        "url": "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol030.html",
        "raw_html": "<html><head><title>Resolução CVM 30</title></head><body><h2>Resolução CVM 30</h2></body></html>",
        "extracted_text": "RESOLUÇÃO CVM Nº 30, DE 11 DE MAIO DE 2021.\nArt. 1º Teste de captura.",
    }
    fixture_file = tmp_path / "cvm_cap.json"
    fixture_file.write_text(json.dumps({"source_id": "cvm", "items": [item]}), encoding="utf-8")

    docs = list(cvm.parse(fixture_file, manifest))
    assert len(docs) == 1
    cap = docs[0]["capture"]
    assert re.fullmatch(r"[0-9a-f]{64}", cap["sha256"])
    assert cap["media_type"] == "application/json"
    assert cap["role"] == "act_record"
    assert cap["retrieved_at"] == "2026-12-02T00:00:00Z"

    # Timestamp-only change preserves content_digest (duplicate)
    doc_later = {
        **docs[0],
        "fetched_at": "2026-12-03T01:02:03Z",
        "capture": {**cap, "retrieved_at": "2026-12-03T01:02:03Z"},
    }
    assert content_digest(doc_later) == content_digest(docs[0])

    # Capture byte change alters content_digest (updated)
    item_v2 = {**item, "extracted_text": item["extracted_text"] + "\nArt. 2º Nova redação."}
    fixture_file_v2 = tmp_path / "cvm_cap_v2.json"
    fixture_file_v2.write_text(json.dumps({"source_id": "cvm", "items": [item_v2]}), encoding="utf-8")
    docs_v2 = list(cvm.parse(fixture_file_v2, manifest))
    assert content_digest(docs_v2[0]) != content_digest(docs[0])

    # run_ingest 3-bucket report check
    m_local = {
        **manifest,
        "url": f"file://{SAMPLE_JSON_PATH}",
        "core_set": [
            "urn:jl:cvm:resolucao:2022-07-13;160",
            "urn:jl:cvm:resolucao:2022-12-23;175",
            "urn:jl:cvm:instrucao:2003-12-29;400",
        ],
    }
    m_path = tmp_path / "cvm_local.yaml"
    m_path.write_text(yaml.safe_dump(m_local, sort_keys=False), encoding="utf-8")
    exit_code, report = run_ingest(manifest_path=m_path, store_dir=store_dir)
    assert exit_code == 0
    assert report["inventory_count"] == (
        report["full_text"] + report["metadata_only"] + report["failed"]
    )
    store = JsonlStore("cvm", store_dir=store_dir)
    for rec in store.records():
        assert re.fullmatch(r"[0-9a-f]{64}", rec["capture"]["sha256"])


def test_cvm_wrapper_only_and_docx_pdf_offline(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    validator = _load_doc_validator()
    monkeypatch.setenv("JL_CACHE_DIR", str(tmp_path / "cache"))
    monkeypatch.setenv("JL_FIXED_NOW", "2026-12-02T00:00:00Z")

    # 1) Offline .docx parsing with deleted/strikeout run skipped
    docx_bytes = _make_minimal_docx_bytes(
        [
            "RESOLUÇÃO CVM Nº 30, DE 11 DE MAIO DE 2021.",
            "CAPÍTULO I – OBJETO",
            "Art. 1º Esta Resolução regula o dever de adequação.",
        ],
        strike_paragraphs=["Texto revogado riscado"],
    )
    docx_path = tmp_path / "resol30consolid.docx"
    docx_path.write_bytes(docx_bytes)
    docx_docs = list(cvm.parse(docx_path, manifest))
    assert len(docx_docs) == 1
    d_docx = docx_docs[0]
    validator.validate(d_docx)
    assert d_docx["id"] == "urn:jl:cvm:resolucao:2021-05-11;30"
    assert d_docx["availability"] == "full_text"
    assert d_docx["consolidated"] is True
    assert d_docx["capture"]["sha256"] == hashlib.sha256(docx_bytes).hexdigest()
    assert "wordprocessingml" in d_docx["capture"]["media_type"]
    assert "Texto revogado riscado" not in d_docx["text"]
    assert d_docx["articles"][0]["number"] == "1"
    assert d_docx["articles"][0]["history"] == "unavailable"

    # 2) Unextractable binary PDF -> metadata_only (no fabricated text)
    pdf_path = tmp_path / "resol30.pdf"
    pdf_bytes = b"%PDF-1.4\n1 0 obj\n<< /Length 4 >>\nstream\n\x00\xff\x01\x02\nendstream\nendobj\n%%EOF"
    pdf_path.write_bytes(pdf_bytes)
    pdf_docs = list(cvm.parse(pdf_path, manifest))
    assert len(pdf_docs) == 1
    d_pdf = pdf_docs[0]
    validator.validate(d_pdf)
    assert d_pdf["availability"] == "metadata_only"
    assert d_pdf["consolidated"] is False
    assert d_pdf["articles"] == []
    assert d_pdf["capture"]["sha256"] == hashlib.sha256(pdf_bytes).hexdigest()

    # 3) Wrapper-only HTML without extracted_text -> metadata_only
    wrapper_html = tmp_path / "resol099.html"
    wrapper_html.write_text(
        "<!DOCTYPE html><html><head><title>Resolução CVM 99</title></head>"
        "<body><h2>Resolução CVM 99</h2><p>Mon Dec 05 10:00:00 BRT 2022</p>"
        "<p>Dispõe sobre normas cadastrais.</p></body></html>",
        encoding="utf-8",
    )
    wrapper_docs = list(cvm.parse(wrapper_html, manifest))
    assert len(wrapper_docs) == 1
    d_wrap = wrapper_docs[0]
    validator.validate(d_wrap)
    assert d_wrap["id"] == "urn:jl:cvm:resolucao:2022-12-05;99"
    assert d_wrap["availability"] == "metadata_only"
    assert d_wrap["consolidated"] is False
    assert d_wrap["articles"] == []


def test_cvm_incomplete_inventory_and_store_preservation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    store_dir = tmp_path / "store"
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_dir))
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    # Seed valid store first
    seed_manifest = {
        **manifest,
        "url": f"file://{SAMPLE_JSON_PATH}",
        "core_set": ["urn:jl:cvm:resolucao:2022-07-13;160"],
    }
    seed_mpath = tmp_path / "seed.yaml"
    seed_mpath.write_text(yaml.safe_dump(seed_manifest, sort_keys=False), encoding="utf-8")
    assert run_ingest(manifest_path=seed_mpath, store_dir=store_dir)[0] == 0
    store_file = store_dir / "cvm.jsonl"
    prior_bytes = store_file.read_bytes()

    for name, content in (
        ("empty.json", ""),
        ("empty_items.json", '{"source_id": "cvm", "items": []}'),
        ("truncated.json", '{"source_id": "cvm", "items": [{"synthetic_id": "urn:jl:cvm:'),
        ("incomplete.html", "<html><body><ul><li>partial"),
    ):
        bad_file = tmp_path / name
        bad_file.write_text(content, encoding="utf-8")
        with pytest.raises(IncompleteInventoryError):
            list(cvm.parse(bad_file, manifest))
        with pytest.raises(IncompleteInventoryError):
            cvm.parse_inventory(bad_file, manifest)
        with pytest.raises(IncompleteInventoryError):
            cvm.count_inventory(bad_file, manifest)

        bad_mpath = tmp_path / f"m_{name}.yaml"
        bad_mpath.write_text(
            yaml.safe_dump({**seed_manifest, "url": f"file://{bad_file}"}, sort_keys=False),
            encoding="utf-8",
        )
        exit_err, rep_err = run_ingest(manifest_path=bad_mpath, store_dir=store_dir)
        assert exit_err != 0
        assert rep_err["status"] == "error"
        assert store_file.read_bytes() == prior_bytes

    # Failed category index / pagination HTTP fetch -> IncompleteInventoryError & count_index raises ValueError
    def _fail_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        raise urllib.error.HTTPError(
            url_str, 503, "Service Unavailable", hdrs=email.message.Message(), fp=io.BytesIO(b"")
        )

    monkeypatch.setattr(urllib.request, "urlopen", _fail_urlopen)
    http_manifest = {**manifest, "url": "https://conteudo.cvm.gov.br/legislacao/resolucoes.html"}
    with pytest.raises(IncompleteInventoryError):
        cvm.parse_inventory(http_manifest["url"], http_manifest)
    with pytest.raises(ValueError):
        cvm.count_index(http_manifest)


def test_cvm_per_act_failure_bucket_and_threshold(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    store_dir = tmp_path / "store"
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    index_html = (
        "<!DOCTYPE html><html><body><ul>"
        "<li><a href='https://conteudo.cvm.gov.br/legislacao/resolucoes/resol160.html'>Resolução CVM 160</a></li>"
        "<li><a href='https://conteudo.cvm.gov.br/legislacao/resolucoes/resol999.html'>Resolução CVM 999</a></li>"
        "</ul></body></html>"
    ).encode("utf-8")
    act160_html = (
        "<!DOCTYPE html><html><head><title>Resolução CVM 160</title></head><body>"
        "<h2>Resolução CVM 160</h2>"
        "<p>Art. 1º Dispõe sobre ofertas públicas.</p>"
        "</body></html>"
    ).encode("utf-8")

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "resol160.html" in url_str:
            return _BytesResp(act160_html)
        if "resol999.html" in url_str:
            raise urllib.error.HTTPError(
                url_str, 500, "Internal Server Error", hdrs=email.message.Message(), fp=io.BytesIO(b"")
            )
        return _BytesResp(index_html)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)

    index_url = "https://conteudo.cvm.gov.br/legislacao/resolucoes.html"
    tol_manifest = {
        **manifest,
        "url": index_url,
        "invalid_ratio_threshold": 0.6,
        "core_set": ["urn:jl:cvm:resolucao:2022-07-13;160"],
    }
    inv = cvm.parse_inventory(index_url, tol_manifest)
    assert isinstance(inv, InventoryResult)
    assert inv.inventory_count == 2
    docs = list(inv.documents)
    failures = list(inv.failures)
    assert len(docs) == 1
    assert docs[0]["id"] == "urn:jl:cvm:resolucao:2022-07-13;160"
    assert len(failures) == 1

    tol_mpath = tmp_path / "tol.yaml"
    tol_mpath.write_text(yaml.safe_dump(tol_manifest, sort_keys=False), encoding="utf-8")
    exit_ok, rep_ok = run_ingest(manifest_path=tol_mpath, store_dir=store_dir)
    assert exit_ok == 0
    assert rep_ok["inventory_count"] == 2
    assert rep_ok["full_text"] == 1
    assert rep_ok["failed"] == 1

    prior_bytes = (store_dir / "cvm.jsonl").read_bytes()
    strict_mpath = tmp_path / "strict.yaml"
    strict_mpath.write_text(
        yaml.safe_dump({**tol_manifest, "invalid_ratio_threshold": 0.1}, sort_keys=False),
        encoding="utf-8",
    )
    exit_err, rep_err = run_ingest(manifest_path=strict_mpath, store_dir=store_dir)
    assert exit_err == 1
    assert rep_err["status"] == "error"
    assert (store_dir / "cvm.jsonl").read_bytes() == prior_bytes


def test_cvm_resolve_article_at() -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    docs = list(cvm.parse(SAMPLE_JSON_PATH, manifest))
    d160 = next(d for d in docs if d["id"] == "urn:jl:cvm:resolucao:2022-07-13;160")

    res = cvm.resolve_article_at(d160, "Art. 1º", "2024-01-15")
    assert res["doc_id"] == "urn:jl:cvm:resolucao:2022-07-13;160"
    assert res["article"] == "1"
    assert res["as_of"] == "2024-01-15"
    assert res["history"] == "unavailable"
    assert res["status"] == "unknown"
    assert res["evidence"] is None
    assert "Art. 1" in res["text"]

    missing = cvm.resolve_article_at(d160, "9999", "2024-01-15")
    assert missing["history"] == "unavailable"
    assert missing["status"] == "unknown"
    assert missing["text"] == ""

    with pytest.raises(ValueError):
        cvm.resolve_article_at(d160, "1", "2022-02-30")
    with pytest.raises(ValueError):
        cvm.resolve_article_at(d160, "1", "not-a-date")


def test_cvm_core_cli_roundtrip(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("JL_FIXED_NOW", "2026-12-02T00:00:00Z")
    manifest = _load_manifest()
    store_dir = tmp_path / "cli_store"
    store_dir.mkdir()
    m_local = {
        **manifest,
        "url": f"file://{SAMPLE_JSON_PATH}",
        "core_set": [
            "urn:jl:cvm:resolucao:2022-07-13;160",
            "urn:jl:cvm:resolucao:2022-12-23;175",
            "urn:jl:cvm:instrucao:2003-12-29;400",
        ],
    }
    m_path = tmp_path / "cvm_cli.yaml"
    m_path.write_text(yaml.safe_dump(m_local, sort_keys=False), encoding="utf-8")

    rc1 = core_cli_main(["--manifest", str(m_path), "--store-dir", str(store_dir)])
    assert rc1 == 0
    rep1 = json.loads((store_dir / "reports" / "cvm.json").read_text(encoding="utf-8"))
    assert rep1["status"] == "ok"
    assert rep1["inventory_count"] == 3
    assert rep1["full_text"] == 3
    assert rep1["new"] == 3

    rc2 = core_cli_main(["--manifest", str(m_path), "--store-dir", str(store_dir)])
    assert rc2 == 0
    rep2 = json.loads((store_dir / "reports" / "cvm.json").read_text(encoding="utf-8"))
    assert rep2["duplicate"] == 3
    assert rep2["new"] == 0


def test_cvm_relative_path_inputs(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    monkeypatch.chdir(tmp_path)

    rel_html = Path("resol099.html")
    rel_html.write_text(
        "<!DOCTYPE html><html><head><title>Resolução CVM 99</title></head>"
        "<body><h2>Resolução CVM 99</h2><p>Mon Dec 05 10:00:00 BRT 2022</p>"
        "<p>Art. 1º Texto de teste relativo.</p></body></html>",
        encoding="utf-8",
    )
    docs = list(cvm.parse(rel_html, manifest))
    assert len(docs) == 1
    assert docs[0]["id"] == "urn:jl:cvm:resolucao:2022-12-05;99"
    assert docs[0]["source_url"].startswith("file:///")
    assert cvm.count_inventory(rel_html, manifest) == 1


def test_cvm_resolve_article_at_pre_commencement_returns_earliest_version_text() -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    doc = {
        "id": "urn:jl:cvm:resolucao:2021-01-01;10",
        "articles": [
            {
                "number": "1",
                "text": "Art. 1º Nova redação consolidada.",
                "history": "verified",
                "versions": [
                    {
                        "text": "Art. 1º Redação original.",
                        "effective_from": "2021-01-01",
                        "effective_to": "2022-12-31",
                        "status": "superseded",
                        "amended_by": None,
                        "evidence": "publication",
                    },
                    {
                        "text": "Art. 1º Nova redação consolidada.",
                        "effective_from": "2023-01-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Resolução CVM nº 20",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
    }

    res = cvm.resolve_article_at(doc, "1", "2020-06-01")
    assert res["status"] == "not_yet_in_force"
    assert res["history"] == "verified"
    assert res["text"] == "Art. 1º Redação original."


def test_cvm_passive_revocation_variants_and_active_exclusions(tmp_path: Path) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()
    validator = _load_doc_validator()

    payload = {
        "url": "https://conteudo.cvm.gov.br/legislacao/index.html",
        "fetched_at": "2026-12-02T23:13:26Z",
        "source_id": "cvm",
        "items": [
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2003-12-29;401",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst401.html",
                "raw_html": (
                    "<html><head><title>Instrução CVM 401</title></head>"
                    "<body><h2>Instrução CVM 401 (Revogada pela Resolução CVM 160)</h2>"
                    "<p>Art. 1º Texto.</p></body></html>"
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2003-12-29;402",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst402.html",
                "raw_html": (
                    "<html><head><title>Instrução CVM 402 - Revogada</title></head>"
                    "<body><h2>Instrução CVM 402 - Revogada</h2>"
                    "<p>Art. 1º Texto.</p></body></html>"
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2003-12-29;403",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst403.html",
                "raw_html": (
                    "<html><head><title>Instrução CVM 403</title></head>"
                    "<body><h2>Instrução CVM 403</h2>"
                    "<table><tr><td>Situação:</td><td>Revogada</td></tr></table>"
                    "<p>Art. 1º Texto.</p></body></html>"
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2003-12-29;404",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst404.html",
                "raw_html": (
                    "<html><head><title>Instrução CVM 404</title></head>"
                    "<body><h2>Instrução CVM 404</h2>"
                    "<div>Revogada pela Resolução CVM nº 160.</div>"
                    "<p>Art. 1º Texto.</p></body></html>"
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2003-12-29;405",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst405.html",
                "raw_html": (
                    "<html><head><title>Instrução CVM 405</title></head>"
                    "<body><h2>Instrução CVM 405</h2>"
                    "<p>Alterada pela Resolução CVM nº 100; Revogada pela Resolução CVM nº 160.</p>"
                    "<p>Art. 1º Texto.</p></body></html>"
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:instrucao:2003-12-29;406",
                "url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst406.docx",
                "extracted_text": (
                    "INSTRUÇÃO CVM Nº 406, DE 29 DE DEZEMBRO DE 2003.\n"
                    "Revogada pela Resolução CVM nº 160.\n"
                    "Art. 1º Texto."
                ),
            },
            {
                "synthetic_id": "urn:jl:cvm:resolucao:2022-07-13;161",
                "url": "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol161.html",
                "raw_html": (
                    "<html><head><title>Resolução CVM 161</title></head>"
                    "<body><h2>Resolução CVM 161</h2>"
                    "<p>Fica revogada a Instrução CVM nº 400.</p>"
                    "<p>Revoga a Instrução CVM nº 555.</p>"
                    "<p>Dispõe sobre ofertas e revoga a Instrução CVM nº 476.</p>"
                    "<p>Art. 1º Texto.</p></body></html>"
                ),
            },
        ],
    }
    p = tmp_path / "revocation_variants.json"
    p.write_text(json.dumps(payload), encoding="utf-8")

    docs = {d["id"]: d for d in cvm.parse(p, manifest)}
    for doc in docs.values():
        validator.validate(doc)

    for num in ("401", "402", "403", "404", "405", "406"):
        assert docs[f"urn:jl:cvm:instrucao:2003-12-29;{num}"]["status"] == "revoked", f"Expected revoked for {num}"
    assert docs["urn:jl:cvm:resolucao:2022-07-13;161"]["status"] == "in_force"


def test_cvm_truncated_pdf_missing_eof_raises_incomplete_inventory(tmp_path: Path) -> None:
    cvm = importlib.import_module("overlay.ingest.parsers.cvm")
    manifest = _load_manifest()

    trunc_pdf_bytes = b"%PDF-1.4\n1 0 obj\n<< /Length 100 >>\nstream\nBT (Art. 1"
    trunc_pdf = tmp_path / "truncated.pdf"
    trunc_pdf.write_bytes(trunc_pdf_bytes)

    with pytest.raises(IncompleteInventoryError):
        list(cvm.parse(trunc_pdf, manifest))
    with pytest.raises(IncompleteInventoryError):
        cvm.parse_inventory(trunc_pdf_bytes, manifest)



def test_portal_search_requires_all_unique_result_rows(monkeypatch):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    url = "https://conteudo.cvm.gov.br/legislacao/index.html?pasta=resolucoes&itensPagina=2"
    page = """<html><body><span>2 resultados encontrados</span>
    <a href="/legislacao/navigation.html">Portal</a>
    <h3><a href="/legislacao/resolucoes/resol002.html">Resolução 2</a></h3>
    </body></html>"""
    monkeypatch.setattr(sources, "fetch_bytes_with_retry", lambda url: page.encode())
    with pytest.raises(IncompleteInventoryError):
        sources.collect_category_act_urls(url)
    page = page.replace("</body>", '<h3><a href="/legislacao/resolucoes/resol001.html">Resolução 1</a></h3></body>')
    assert len(sources.collect_category_act_urls(url)) == 2


def test_html_attachment_preserves_wrapper_identity_and_status(monkeypatch):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    url = "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol253.html"
    attachment = "/legislacao/resolucoes/anexos/200/resol253.htm"
    wrapper = f"""<html><h2>Resolução CVM 253 (Revogada)</h2>
    <p>Mon Nov 30 12:00:00 BRST 2026</p>
    <p>Altera a Resolução CVM 251, de 5 de novembro de 2026.</p>
    <a href="{attachment}">[HTML]</a></html>""".encode()
    body = "<html><p>Art. 1º Altera a norma de 5 de novembro de 2026.</p></html>".encode()
    monkeypatch.setattr(sources, "fetch_bytes_with_retry", lambda u: wrapper if u == url else body)
    doc = sources.fetch_and_parse_act_url(url, _load_manifest())
    assert doc["availability"] == "full_text"
    assert doc["date"] == "2026-11-30"
    assert doc["status"] == "revoked"
    assert doc["capture"]["sha256"] == hashlib.sha256(body).hexdigest()


def test_pdf_hexadecimal_text_is_searchable():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    from overlay.ingest.parsers.cvm.tests.pdf_fixture import article_pdf

    pdf = article_pdf("Art. 1 Texto legal")
    assert sources.extract_text_from_pdf_bytes(bytes(pdf)).strip() == "Art. 1 Texto legal"


def test_amending_instruction_only_uses_its_own_attachments(monkeypatch):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    base = "https://conteudo.cvm.gov.br/legislacao/instrucoes/"
    wrapper = """<html><h2>Instrução CVM 553 (Revogada)</h2><p>Fri Oct 02 12:00:00 BRT 2015</p>
    <p>Altera <a href="anexos/inst301consolid.docx">301/99</a>.</p>
    <a href="anexos/inst553.docx">Instrução CVM 553 (redação original)</a></html>""".encode()
    own = _make_minimal_docx_bytes(["Art. 1º Texto da instrução 553."])
    other = _make_minimal_docx_bytes(["Art. 1º Texto da instrução 301."])
    captures = {base + "inst553.html": wrapper, base + "anexos/inst553.docx": own,
                base + "anexos/inst301consolid.docx": other}
    monkeypatch.setattr(sources, "fetch_bytes_with_retry", captures.__getitem__)
    doc = sources.fetch_and_parse_act_url(base + "inst553.html", _load_manifest())
    assert doc["capture"]["sha256"] == hashlib.sha256(own).hexdigest()
    assert not doc["consolidated"]


def test_attachment_outage_is_a_failure_not_wrapper_only_metadata(monkeypatch):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    wrapper = '<html><h2>Resolução CVM 30</h2><a href="resol030.pdf">[PDF]</a></html>'.encode()
    url = "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol030.html"

    def fetch(target):
        if target == url:
            return wrapper
        raise TimeoutError("attachment unavailable")

    monkeypatch.setattr(sources, "fetch_bytes_with_retry", fetch)
    with pytest.raises(IncompleteInventoryError, match="resol030.pdf"):
        sources.fetch_and_parse_act_url(url, _load_manifest())


def test_warm_cache_recovers_truncated_attachment(tmp_path, monkeypatch):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    url = "https://conteudo.cvm.gov.br/legislacao/resolucoes/resol030.pdf"
    key = hashlib.sha256(url.encode()).hexdigest()[:24]
    path = tmp_path / "cvm" / f"cvm_{key}.pdf"
    path.parent.mkdir()
    path.write_bytes(b"%PDF-1.4 truncated")
    complete = b"%PDF-1.4 example\n%%EOF"
    monkeypatch.setattr(sources, "fetch_bytes_with_retry", lambda _: complete)
    assert sources.fetch_binary_cached(url, cache_dir=tmp_path) == complete
    assert path.read_bytes() == complete


def test_operative_text_without_numbered_articles_is_full_text():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    text = (
        "DELIBERAÇÃO CVM Nº 1, DE 23 DE FEVEREIRO DE 1978.\n"
        "A COMISSÃO DE VALORES MOBILIÁRIOS torna público que o Colegiado\n"
        "RESOLVE:\nI - Instituir a seguinte nomenclatura de atos a serem expedidos pela Comissão."
    )
    doc = sources.build_normalized_document(
        raw_bytes=b"%PDF-example", capture_media_type="application/pdf",
        capture_role="original_text", manifest=_load_manifest(),
        source_url="https://conteudo.cvm.gov.br/legislacao/deliberacoes/deli0001/deli001.html",
        raw_html="<html><h2>Deliberação CVM 1 (Revogada)</h2></html>", extracted_text=text,
    )
    assert doc["availability"] == "full_text"
    assert doc["articles"] == []
    assert doc["text"] == text
    assert doc["status"] == "revoked"


@pytest.mark.parametrize("attachment", ["deli898site.htm", "deli898_consolidada.pdf"])
def test_portal_deliberation_filename_variants(attachment):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    root = "https://conteudo.cvm.gov.br/legislacao/deliberacoes/"
    href = root + "anexos/0800/" + attachment
    candidates = dict(sources._attachment_candidates([(href, "[DOC]", {})], root + "deli0800/deli898.html"))
    assert href in candidates


def test_portal_wrapper_summary_uses_act_content_only():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    html = """<html><title>Resolução CVM 30</title><div>Você está aqui:</div>
    <h2>Resolução CVM 30</h2><section class="pull-left contentArticle">
    <p>Tue May 11 10:00:00 BRT 2021</p><p>Dispõe sobre o dever de adequação.</p>
    </section><div>Art. 1º Documento relacionado.</div></html>"""
    doc = sources.build_normalized_document(
        raw_bytes=html.encode(), capture_media_type="text/html", capture_role="act_record",
        source_url="https://conteudo.cvm.gov.br/legislacao/resolucoes/resol030.html",
        raw_html=html, manifest=_load_manifest(),
    )
    assert doc["availability"] == "metadata_only"
    assert doc["text"] == "Dispõe sobre o dever de adequação."


def test_signed_act_heading_corrects_catalogue_timestamp():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    urn, _, _, signed, _ = sources.extract_identity_metadata(
        title_candidates=["Deliberação CVM 564"],
        html_paragraphs=["Mon Nov 17 00:00:00 BRT 2008"],
        text="DELIBERAÇÃO CVM Nº 564, DE 17 DE DEZEMBRO DE 2008\nAprova o Pronunciamento Técnico.",
    )
    assert signed == "2008-12-17"
    assert urn == "urn:jl:cvm:deliberacao:2008-12-17;564"


@pytest.mark.parametrize("decision", [
    "DELIBEROU,\nI – Fixar a data da reunião.",
    "O Colegiado decidiu revogar a Deliberação CVM nº 36.",
    "O Colegiado resolveu que:\nI – Esta Deliberação entra em vigor na data indicada.",
])
def test_operative_decision_in_running_prose(decision):
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    text = "DELIBERAÇÃO CVM Nº 37, DE 1 DE JULHO DE 1987.\n" + decision
    doc = sources.build_normalized_document(
        raw_bytes=text.encode(), capture_media_type="application/pdf",
        capture_role="original_text", manifest=_load_manifest(),
        source_url="https://conteudo.cvm.gov.br/legislacao/deliberacoes/deli0001/deli037.html",
        extracted_text=text,
    )
    assert doc["text"] == text
    assert doc["availability"] == "full_text"
    assert doc["articles"] == []


def test_spelled_out_article_headings():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    _, articles = sources.extract_articles_from_text("Artigo 7º O pedido de registro será instruído com documentos.")
    assert [a["number"] for a in articles] == ["7"]


def test_quoted_annex_article_does_not_replace_operative_decision():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    text = (
        "DELIBERAÇÃO CVM Nº 601, DE 7 DE OUTUBRO DE 2009\n"
        "DELIBEROU:\nI - aprovar e tornar obrigatória a Interpretação Técnica ICPC 08.\n"
        "ANEXO\n“Art. 202. Os acionistas têm direito de receber o dividendo obrigatório.”"
    )
    doc = sources.build_normalized_document(
        raw_bytes=text.encode(), capture_media_type="application/pdf", capture_role="original_text",
        manifest=_load_manifest(), source_url=sources.CVM_BASE_URL+"deliberacoes/deli0600/deli601.html",
        extracted_text=text,
    )
    assert doc["text"] == text


def test_original_attachment_mentioning_consolidated_guidance_remains_original():
    from overlay.ingest.parsers.cvm import cvm_sources as sources

    doc = sources.build_normalized_document(
        raw_bytes=b"original", capture_media_type="application/pdf", capture_role="original_text",
        manifest=_load_manifest(), source_url=sources.CVM_BASE_URL+"deliberacoes/deli0001/deli012.html",
        extracted_text="DELIBERAÇÃO CVM Nº 12, DE 19 DE MAIO DE 1981.\n"
                       "Considerando a orientação já consolidada pelo Colegiado, DELIBEROU: definir o procedimento.",
    )
    assert doc["availability"] == "full_text"
    assert doc["consolidated"] is False
