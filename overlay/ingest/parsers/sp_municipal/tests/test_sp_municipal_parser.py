from __future__ import annotations

import email.message
import hashlib
import io
import json
import re
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any, Self

import jsonschema
import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[5]
MANIFEST_PATH = REPO_ROOT / "overlay" / "manifests" / "sp_municipal.yaml"
README_PATH = REPO_ROOT / "overlay" / "ingest" / "parsers" / "sp_municipal" / "README.md"
DOCUMENT_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "normalized-document.schema.json"
MANIFEST_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "source-manifest.schema.json"
SENTINELS_PATH = REPO_ROOT / "overlay" / "fixtures" / "sentinels.yaml"
DATED_LOOKUPS_PATH = REPO_ROOT / "overlay" / "fixtures" / "dated_lookups.yaml"
CAPTURES_PATH = REPO_ROOT / "overlay" / "fixtures" / "captures.yaml"

RAW_DIR = REPO_ROOT / "overlay" / "fixtures" / "raw" / "sp_municipal"
SAMPLE_JSON = RAW_DIR / "sample.json"
LEI_13392_CONSOLIDATED = RAW_DIR / "lei13392_2002_consolidated.html"
LEI_13392_DETAIL = RAW_DIR / "lei13392_2002_detail.html"


class _BytesResp:
    def __init__(self, payload: bytes) -> None:
        self._bio = io.BytesIO(payload)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_args: object) -> None:
        return None

    def read(self, n: int = -1) -> bytes:
        return self._bio.read(n)


def _load_manifest() -> dict[str, Any]:
    return yaml.safe_load(MANIFEST_PATH.read_text(encoding="utf-8"))


def _load_doc_validator() -> jsonschema.Draft202012Validator:
    schema = json.loads(DOCUMENT_SCHEMA_PATH.read_text(encoding="utf-8"))
    return jsonschema.Draft202012Validator(schema)


def _load_capture_entry(rel_path: str) -> dict[str, Any]:
    data = yaml.safe_load(CAPTURES_PATH.read_text(encoding="utf-8"))
    for entry in data["captures"]:
        if entry["path"] == rel_path:
            return entry
    raise KeyError(f"Missing capture entry {rel_path}")


def _load_dated_lookup(case_id: str) -> dict[str, Any]:
    data = yaml.safe_load(DATED_LOOKUPS_PATH.read_text(encoding="utf-8"))
    for case in data["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup case {case_id}")


def test_sp_municipal_manifest_valid() -> None:
    manifest_schema = json.loads(MANIFEST_SCHEMA_PATH.read_text(encoding="utf-8"))
    manifest = _load_manifest()
    jsonschema.Draft202012Validator(manifest_schema).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["source_id"] == "sp_municipal"
    assert manifest["parser"] == "sp_municipal"
    assert manifest["jurisdiction"] == "br.sp.municipal.sao_paulo"
    assert manifest["licence_status"] == "verified"
    assert manifest["invalid_ratio_threshold"] <= 0.05
    assert "prefeitura.sp.gov.br" in manifest["text_source"]
    assert manifest.get("discovery_sources")
    assert str(manifest.get("inventory_scope", "")).strip()

    sentinels_data = yaml.safe_load(SENTINELS_PATH.read_text(encoding="utf-8"))
    municipal_sentinels = {
        entry["id"]
        for entry in sentinels_data["sentinels"]
        if entry["jurisdiction"] == "br.sp.municipal.sao_paulo"
    }
    assert len(municipal_sentinels) == 4
    assert municipal_sentinels.issubset(set(manifest["core_set"]))


def test_sp_municipal_readme_and_exports() -> None:
    import overlay.ingest.parsers.sp_municipal as pkg
    import overlay.ingest.parsers.sp_municipal.parser as mod

    readme_text = README_PATH.read_text(encoding="utf-8")
    source_choice_lines = [
        line for line in readme_text.splitlines() if re.match(r"^source_choice:\s+", line)
    ]
    assert len(source_choice_lines) == 1
    assert "legislacao.prefeitura.sp.gov.br" in source_choice_lines[0]
    assert re.search(r"9\.610/1998|public domain|dom[íi]nio p[úu]blico", readme_text, re.IGNORECASE)

    for fn_name in ("parse", "parse_inventory", "count_inventory", "count_index", "resolve_article_at"):
        assert callable(getattr(pkg, fn_name, None)), f"Missing {fn_name} on package"
        assert callable(getattr(mod, fn_name, None)), f"Missing {fn_name} on parser module"


def test_sample_lom_parsing_and_del_separation() -> None:
    from overlay.ingest.parsers.sp_municipal import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()
    capture_meta = _load_capture_entry("overlay/fixtures/raw/sp_municipal/sample.json")

    docs = list(parse(SAMPLE_JSON, manifest))
    assert len(docs) == 1
    doc = docs[0]
    assert list(validator.iter_errors(doc)) == []

    assert doc["id"] == "urn:jl:sp_municipal:lei_organica:1990-04-04;0"
    assert doc["source_id"] == "sp_municipal"
    assert doc["jurisdiction"] == "br.sp.municipal.sao_paulo"
    assert doc["doc_type"] == "lei_organica"
    assert doc["number"] == "0"
    assert doc["date"] == "1990-04-04"
    assert doc["consolidated"] is True
    assert doc["status"] == "in_force"
    assert doc["availability"] == "full_text"
    assert doc["capture"]["sha256"] == capture_meta["sha256"]
    assert doc["capture"]["media_type"] == "application/json"
    assert doc["capture"]["role"] == "consolidated_text"

    by_num = {art["number"]: art for art in doc["articles"]}
    assert {"1", "2", "5", "10", "12", "13", "14"}.issubset(by_num.keys())

    # Struck <del> text and editorial notes must not appear in operative article["text"]
    for art in doc["articles"]:
        norm_text = " ".join(art["text"].split())
        assert "bandeira e o brasão" not in norm_text
        assert "Redação dada pela" not in norm_text
        assert "Incluído pela" not in norm_text

    # Inline <del>Art. 13 ...</del> inside Art. 12's <p> must not leak into Art. 12
    assert "Cabe à Câmara" not in by_num["12"]["text"]
    assert by_num["1"].get("editorial_notes")


def test_lei13392_consolidated_del_editorial_and_caput_isolation() -> None:
    from overlay.ingest.parsers.sp_municipal import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()
    capture_meta = _load_capture_entry(
        "overlay/fixtures/raw/sp_municipal/lei13392_2002_consolidated.html"
    )

    docs = list(parse(LEI_13392_CONSOLIDATED, manifest))
    assert len(docs) == 1
    doc = docs[0]
    assert list(validator.iter_errors(doc)) == []

    assert doc["id"] == "urn:jl:sp_municipal:lei:2002-07-17;13392"
    assert doc["consolidated"] is True
    assert doc["availability"] == "full_text"
    assert doc["capture"]["sha256"] == capture_meta["sha256"]
    assert doc["capture"]["role"] == "consolidated_text"

    struck_phrases = (
        "4.000 (quatro mil) bolsas-treinamento",
        "6.000 (seis mil) bolsas-treinamento",
        "R$ 897,50",
        "R$ 628,25",
        "R$ 1.346,25",
    )
    editorial_markers = ("Redação dada pela", "Incluído pela", "Entra em vigor em")

    for art in doc["articles"]:
        for phrase in struck_phrases:
            assert phrase not in art["text"]
        for marker in editorial_markers:
            assert marker not in art["text"]

    by_num = {art["number"]: art for art in doc["articles"]}
    assert {"2", "2, I", "2, II", "2, III"}.issubset(by_num.keys())

    # Caput "2" includes § 4º sub-incisos without overwriting "2, I" or leaking R$ 1.000,00 / R$ 897,50
    caput_2 = by_num["2"]["text"]
    assert "bolsa-auxílio" in caput_2
    assert "§ 4º" in caput_2
    assert "ampliar o quantitativo de vagas" in caput_2
    assert "R$ 1.000,00" not in caput_2
    assert "R$ 897,50" not in caput_2

    inciso_2_i = by_num["2, I"]
    assert "R$ 1.000,00" in inciso_2_i["text"]
    assert any("17.854/2022" in note for note in inciso_2_i.get("editorial_notes", []))
    assert any("Entra em vigor em" in note for note in inciso_2_i.get("editorial_notes", []))


def test_lei13392_dated_lookups_dl5_dl6_and_unavailable_and_invalid_dates() -> None:
    from overlay.ingest.parsers.sp_municipal import parse, resolve_article_at

    manifest = _load_manifest()
    doc = list(parse(LEI_13392_CONSOLIDATED, manifest))[0]

    dl5 = _load_dated_lookup("DL-5")
    dl6 = _load_dated_lookup("DL-6")

    res_dl5 = resolve_article_at(doc, dl5["article"], dl5["as_of"])
    assert res_dl5["doc_id"] == dl5["doc_id"]
    assert res_dl5["status"] == dl5["expected_status"] == "superseded"
    assert res_dl5["history"] == dl5["expected_history"] == "verified"
    assert res_dl5["evidence"] == dl5["expected_evidence"] == "publisher_note"
    assert res_dl5["effective_from"] == "2022-09-29"
    assert res_dl5["effective_to"] == "2022-12-31"
    assert res_dl5["amended_by"] == "Lei nº 17.848/2022"
    assert dl5["expected_text_contains"] in res_dl5["text"]
    assert dl5["expected_text_excludes"] not in res_dl5["text"]

    res_dl6 = resolve_article_at(doc, dl6["article"], dl6["as_of"])
    assert res_dl6["doc_id"] == dl6["doc_id"]
    assert res_dl6["status"] == dl6["expected_status"] == "in_force"
    assert res_dl6["history"] == dl6["expected_history"] == "verified"
    assert res_dl6["evidence"] == dl6["expected_evidence"] == "commencement_clause"
    assert res_dl6["effective_from"] == "2023-01-01"
    assert res_dl6["effective_to"] is None
    assert res_dl6["amended_by"] == "Lei nº 17.854/2022"
    assert dl6["expected_text_contains"] in res_dl6["text"]
    assert dl6["expected_text_excludes"] not in res_dl6["text"]

    # Variant article selector formatting resolves identically
    assert resolve_article_at(doc, "Art. 2º, I", "2023-01-01")["text"] == res_dl6["text"]

    # Pre-enactment date returns not_yet_in_force
    res_pre = resolve_article_at(doc, "2, I", "2002-01-01")
    assert res_pre["status"] == "not_yet_in_force"
    assert res_pre["history"] == "verified"

    # Unamended articles retain history="unavailable" and resolve as status="unknown"
    by_num = {art["number"]: art for art in doc["articles"]}
    for unamended in ("3", "4", "5", "6"):
        assert by_num[unamended]["history"] == "unavailable"
        assert "versions" not in by_num[unamended]
        res_un = resolve_article_at(doc, unamended, "2023-01-01")
        assert res_un["status"] == "unknown"
        assert res_un["history"] == "unavailable"
        assert res_un["text"] == by_num[unamended]["text"]

    # Missing article or inciso returns empty unknown/unavailable
    res_missing = resolve_article_at(doc, "2, IX", "2023-01-01")
    assert res_missing["status"] == "unknown"
    assert res_missing["history"] == "unavailable"
    assert res_missing["text"] == ""

    # Invalid as_of dates must raise ValueError
    for bad_date in ("2023-02-29", "2023-13-01", "2023/01/01", "", "invalid"):
        with pytest.raises(ValueError):
            resolve_article_at(doc, "2, I", bad_date)


def test_lei13392_detail_metadata_only_and_paired_merge(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_municipal import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()
    detail_cap = _load_capture_entry("overlay/fixtures/raw/sp_municipal/lei13392_2002_detail.html")

    docs = list(parse(LEI_13392_DETAIL, manifest))
    assert len(docs) == 1
    det = docs[0]
    assert list(validator.iter_errors(det)) == []

    assert det["id"] == "urn:jl:sp_municipal:lei:2002-07-17;13392"
    assert det["date"] == "2002-07-17"
    assert det["publication_date"] == "2002-07-18"
    assert det["availability"] == "metadata_only"
    assert det["consolidated"] is False
    assert det["articles"] == []
    assert det["status"] == "in_force"
    assert det["capture"]["role"] == "act_record"
    assert det["capture"]["sha256"] == detail_cap["sha256"]

    # Revoked detail page + empty customStyle div still emits metadata_only with status="revoked"
    revoked_html = (
        "<!DOCTYPE html><html><head>"
        "<title>LEI Nº 1.234 DE 05 DE MARÇO DE 1995</title></head><body>"
        "<div class='bx-tbHistorico'><h3>Detalhes da Norma (LEI Nº 1.234 de 05 de Março de 1995)</h3>"
        "<table><tbody>"
        "<tr><td class='nameMeta'>Tipo</td><td>LEI</td></tr>"
        "<tr><td class='nameMeta'>Data de assinatura</td><td>05/03/1995</td></tr>"
        "<tr><td class='nameMeta'>Data de publicação</td><td>06/03/1995</td></tr>"
        "<tr><td class='nameMeta'>Ementa</td><td><p>Norma revogada.</p></td></tr>"
        "<tr><td class='nameMeta'>Situação</td><td><p>REVOGADO</p></td></tr>"
        "</tbody></table></div>"
        "<div class='col s12 customStyle'></div>"
        "</body></html>"
    )
    rev_path = tmp_path / "revoked_detail.html"
    rev_path.write_text(revoked_html, encoding="utf-8")
    rev_docs = list(parse(rev_path, manifest))
    assert len(rev_docs) == 1
    assert list(validator.iter_errors(rev_docs[0])) == []
    assert rev_docs[0]["availability"] == "metadata_only"
    assert rev_docs[0]["status"] == "revoked"
    assert rev_docs[0]["publication_date"] == "1995-03-06"

    # Paired consolidated + detail payload merges publication_date onto full_text document
    paired = {
        "url": "https://legislacao.prefeitura.sp.gov.br/lei-13392-de-17-de-julho-de-2002/consolidado",
        "fetched_at": "2026-12-03T00:23:16Z",
        "consolidated_html": LEI_13392_CONSOLIDATED.read_text(encoding="utf-8"),
        "detail_html": LEI_13392_DETAIL.read_text(encoding="utf-8"),
    }
    merged_docs = list(parse(paired, manifest))
    assert len(merged_docs) == 1
    assert merged_docs[0]["availability"] == "full_text"
    assert merged_docs[0]["publication_date"] == "2002-07-18"


@pytest.mark.parametrize("bill_prefix", ["PL", "PDL", "PLO", "PR"])
def test_bills_excluded(bill_prefix: str, tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_municipal import parse, parse_inventory

    manifest = _load_manifest()
    bill_html = (
        f"<!DOCTYPE html><html><head><title>{bill_prefix} 123/2024</title></head>"
        "<body><div class='col s12 customStyle'>"
        f"<p>{bill_prefix} Nº 123, DE 10 DE JANEIRO DE 2024</p>"
        "<p>Art. 1º Proposta legislativa.</p>"
        "</div></body></html>"
    )
    bill_path = tmp_path / f"{bill_prefix.lower()}_123.html"
    bill_path.write_text(bill_html, encoding="utf-8")

    assert list(parse(bill_path, manifest)) == []
    inv = parse_inventory(bill_path, manifest)
    assert inv.inventory_count == 0
    assert inv.documents == []
    assert inv.failures == []


def test_incomplete_inventory_errors(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    from overlay.ingest.core.runner import IncompleteInventoryError
    from overlay.ingest.parsers.sp_municipal import parse_inventory

    manifest = _load_manifest()
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    # 1. Empty / whitespace / truncated HTML / non-detail HTML without articles
    bad_inputs: list[tuple[str, str]] = [
        ("empty.html", ""),
        ("whitespace.html", "   \n\t  "),
        ("truncated.html", "<!DOCTYPE html><html><body><div class='col s12 customStyle'><p>Art. 1º"),
        (
            "no_articles.html",
            "<!DOCTYPE html><html><head><title>LEI Nº 1 DE 1 DE JANEIRO DE 2020</title></head>"
            "<body><div class='col s12 customStyle'><p>Texto sem artigos.</p></div></body></html>",
        ),
        ("corrupt.json", '{"raw_html": "<p>Art. 1º'),
    ]
    for name, content in bad_inputs:
        p = tmp_path / name
        p.write_text(content, encoding="utf-8")
        with pytest.raises(IncompleteInventoryError):
            parse_inventory(p, manifest)

    # 2. Paginated JSON missing page 2
    paginated_missing = {
        "total_pages": 2,
        "pages": [{"page": 1, "records": []}],
    }
    with pytest.raises(IncompleteInventoryError):
        parse_inventory(paginated_missing, manifest)

    # 3. HTTP paginated catalogue failing on page 2
    page1_html = (
        "<!DOCTYPE html><html><body>"
        "<div class='search-results'>"
        "<a href='/leis/lei-13392-de-17-de-julho-de-2002/consolidado'>Lei 13.392/2002</a>"
        "</div>"
        "<ul class='pagination'><li class='next'><a href='?page=2'>Próxima</a></li></ul>"
        "</body></html>"
    ).encode("utf-8")

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "page=2" in url_str:
            raise urllib.error.HTTPError(
                url_str, 503, "Service Unavailable", hdrs=email.message.Message(), fp=io.BytesIO(b"")
            )
        return _BytesResp(page1_html)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)
    with pytest.raises(IncompleteInventoryError):
        parse_inventory("https://legislacao.prefeitura.sp.gov.br/pesquisa?page=1", manifest)


def test_per_act_fetch_failure_yields_failed_record(monkeypatch: pytest.MonkeyPatch) -> None:
    from overlay.ingest.parsers.sp_municipal import parse_inventory

    manifest = _load_manifest()
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    lei_bytes = LEI_13392_CONSOLIDATED.read_bytes()
    cat_html = (
        "<!DOCTYPE html><html><body><div class='search-results'>"
        "<a href='/leis/lei-13392-de-17-de-julho-de-2002/consolidado'>Lei 13.392/2002</a>"
        "<a href='/leis/lei-88888-de-02-de-fevereiro-de-2021/consolidado'>Lei 88.888/2021</a>"
        "<a href='/leis/pl-55-de-01-de-marco-de-2022'>PL 55/2022</a>"
        "</div></body></html>"
    ).encode("utf-8")

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "lei-13392" in url_str:
            return _BytesResp(lei_bytes)
        if "lei-88888" in url_str:
            raise urllib.error.HTTPError(
                url_str, 500, "Internal Server Error", hdrs=email.message.Message(), fp=io.BytesIO(b"")
            )
        return _BytesResp(cat_html)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)
    inv = parse_inventory("https://legislacao.prefeitura.sp.gov.br/pesquisa", manifest)

    assert inv.inventory_count == 2
    assert len(inv.documents) == 1
    assert inv.documents[0]["id"] == "urn:jl:sp_municipal:lei:2002-07-17;13392"
    assert len(inv.failures) == 1
    assert inv.failures[0].id == "urn:jl:sp_municipal:lei:2021-02-02;88888"


def test_run_ingest_tmp_path_idempotency_and_store_preservation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.core.runner import run_ingest

    store_dir = tmp_path / "store"
    store_dir.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_dir))
    monkeypatch.setenv("JL_FIXED_NOW", "2026-12-02T00:00:00Z")
    monkeypatch.setattr(time, "sleep", lambda _s: None)

    def _block_network(*_args: Any, **_kwargs: Any) -> Any:
        raise AssertionError("Unexpected network call in offline unit test")

    monkeypatch.setattr(urllib.request, "urlopen", _block_network)

    manifest = _load_manifest()
    lei_urn = "urn:jl:sp_municipal:lei:2002-07-17;13392"

    # 1. Full-text ingest via JL_OVERLAY_STORE_DIR (no explicit store_dir arg)
    cons_manifest = {
        **manifest,
        "url": f"file://{LEI_13392_CONSOLIDATED}",
        "core_set": [lei_urn],
    }
    cons_manifest_path = tmp_path / "sp_municipal_cons.yaml"
    cons_manifest_path.write_text(yaml.safe_dump(cons_manifest, sort_keys=False), encoding="utf-8")

    exit1, rep1 = run_ingest(manifest_path=cons_manifest_path)
    assert exit1 == 0
    assert rep1["status"] == "ok"
    assert rep1["inventory_count"] == rep1["full_text"] + rep1["metadata_only"] + rep1["failed"] == 1
    assert rep1["full_text"] == 1
    assert rep1["metadata_only"] == 0
    assert rep1["failed"] == 0
    assert rep1["new"] == 1

    store_file = store_dir / "sp_municipal.jsonl"
    assert store_file.is_file()
    stored_lines = [json.loads(line) for line in store_file.read_text(encoding="utf-8").splitlines() if line]
    assert len(stored_lines) == 1
    assert stored_lines[0]["id"] == lei_urn
    assert stored_lines[0]["capture"]["sha256"] == hashlib.sha256(LEI_13392_CONSOLIDATED.read_bytes()).hexdigest()

    # 2. Idempotent replay
    exit2, rep2 = run_ingest(manifest_path=cons_manifest_path)
    assert exit2 == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 0
    assert rep2["duplicate"] == 1

    prior_bytes = store_file.read_bytes()

    # 3. IncompleteInventoryError preserves prior store byte-identically
    trunc_file = tmp_path / "truncated.html"
    trunc_file.write_text("<!DOCTYPE html><html><body><div class='col s12 customStyle'>", encoding="utf-8")
    trunc_manifest = {**cons_manifest, "url": f"file://{trunc_file}"}
    trunc_manifest_path = tmp_path / "sp_municipal_trunc.yaml"
    trunc_manifest_path.write_text(yaml.safe_dump(trunc_manifest, sort_keys=False), encoding="utf-8")

    exit3, rep3 = run_ingest(manifest_path=trunc_manifest_path)
    assert exit3 != 0
    assert rep3["status"] == "error"
    assert store_file.read_bytes() == prior_bytes

    # 4. Detail-only metadata_only ingest accounts accurately in 3-bucket report
    meta_store = tmp_path / "meta_store"
    meta_store.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(meta_store))
    det_manifest = {**cons_manifest, "url": f"file://{LEI_13392_DETAIL}"}
    det_manifest_path = tmp_path / "sp_municipal_det.yaml"
    det_manifest_path.write_text(yaml.safe_dump(det_manifest, sort_keys=False), encoding="utf-8")

    exit4, rep4 = run_ingest(manifest_path=det_manifest_path)
    assert exit4 == 0
    assert rep4["inventory_count"] == rep4["full_text"] + rep4["metadata_only"] + rep4["failed"] == 1
    assert rep4["full_text"] == 0
    assert rep4["metadata_only"] == 1
    assert rep4["failed"] == 0


def test_sp_municipal_cwd_independence_and_relative_paths(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.parsers.sp_municipal import count_inventory, parse

    manifest = _load_manifest()
    validator = _load_doc_validator()

    monkeypatch.chdir(tmp_path)

    docs_rel = list(parse("overlay/fixtures/raw/sp_municipal/sample.json", manifest))
    assert len(docs_rel) == 1
    assert docs_rel[0]["id"] == "urn:jl:sp_municipal:lei_organica:1990-04-04;0"
    assert count_inventory("fixture://overlay/fixtures/raw/sp_municipal/sample.json", manifest) == 1

    local_html = Path("local_lei.html")
    local_html.write_text(
        "<!DOCTYPE html><html><head><title>LEI Nº 15.001 DE 10 DE MARÇO DE 2010</title></head>"
        "<body><div class='col s12 customStyle'>"
        "<p>LEI Nº 15.001, DE 10 DE MARÇO DE 2010</p>"
        "<p>Art. 1º Texto de teste relativo.</p>"
        "</div></body></html>",
        encoding="utf-8",
    )
    for inp in (local_html, "local_lei.html"):
        local_docs = list(parse(inp, manifest))
        assert len(local_docs) == 1
        validator.validate(local_docs[0])
        assert local_docs[0]["id"] == "urn:jl:sp_municipal:lei:2010-03-10;15001"
        assert local_docs[0]["source_url"].startswith("file:///")


def test_resolve_article_at_pre_commencement_returns_earliest_version_text() -> None:
    from overlay.ingest.parsers.sp_municipal import parse, resolve_article_at

    manifest = _load_manifest()
    doc = list(parse(LEI_13392_CONSOLIDATED, manifest))[0]

    res = resolve_article_at(doc, "2, I", "2002-01-01")
    assert res["status"] == "not_yet_in_force"
    assert res["history"] == "verified"
    assert "QPA7-A" in res["text"]
    assert "R$ 1.000,00" not in res["text"]


def test_inline_del_inside_active_inciso_attaches_to_inciso_not_caput(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_municipal import parse

    manifest = _load_manifest()
    html = (
        "<!DOCTYPE html><html><head><title>LEI Nº 13.392 DE 17 DE JULHO DE 2002</title></head>"
        "<body><div class='col s12 customStyle'>"
        "<p>LEI Nº 13.392, DE 17 DE JULHO DE 2002</p>"
        "<p>Art. 2º A cada bolsa-treinamento corresponderá uma bolsa-auxílio:</p>"
        "<p>I - <del>R$ 897,50</del> R$ 1.000,00 (Redação dada pela "
        '<a href="/leis/lei-17854-de-2-de-dezembro-de-2022">Lei nº 17.854/2022</a>)'
        "(Entra em vigor em 1º de janeiro de 2023)</p>"
        "</div></body></html>"
    )
    p = tmp_path / "inline_del_inciso.html"
    p.write_text(html, encoding="utf-8")

    doc = list(parse(p, manifest))[0]
    by_num = {art["number"]: art for art in doc["articles"]}
    assert "versions" not in by_num["2"]
    assert by_num["2, I"]["history"] == "verified"
    assert len(by_num["2, I"]["versions"]) == 2
    assert "R$ 897,50" in by_num["2, I"]["versions"][0]["text"]
    assert "R$ 1.000,00" in by_num["2, I"]["versions"][1]["text"]


def test_nested_parentheses_in_editorial_note_leaves_no_dangling_paren(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_municipal import parse

    manifest = _load_manifest()
    html = (
        "<!DOCTYPE html><html><head><title>LEI Nº 16.001 DE 05 DE MAIO DE 2015</title></head>"
        "<body><div class='col s12 customStyle'>"
        "<p>LEI Nº 16.001, DE 05 DE MAIO DE 2015</p>"
        "<p>Art. 1º Texto da norma.(Redação dada pela Lei nº 16.000/2015 (art. 2º))</p>"
        "</div></body></html>"
    )
    p = tmp_path / "nested_parens.html"
    p.write_text(html, encoding="utf-8")

    doc = list(parse(p, manifest))[0]
    art1 = doc["articles"][0]
    assert art1["text"] == "Art. 1º Texto da norma."
    assert art1["editorial_notes"] == ["Redação dada pela Lei nº 16.000/2015 (art. 2º)"]


def test_empty_search_results_and_comment_html_and_h4_headings() -> None:
    from overlay.ingest.core.runner import IncompleteInventoryError
    from overlay.ingest.parsers.sp_municipal import parse, parse_inventory

    manifest = _load_manifest()

    empty_cat = "<!DOCTYPE html><html><body><div class='search-results'></div></body></html>"
    with pytest.raises(IncompleteInventoryError):
        parse_inventory(empty_cat, manifest)

    comment_truncated = "<!-- header comment --><html><body><div class='col s12 customStyle'><p>Art. 1º"
    with pytest.raises(IncompleteInventoryError):
        parse_inventory(comment_truncated, manifest)

    h4_html = (
        "<!DOCTYPE html><html><head><title>LEI Nº 16.002 DE 06 DE MAIO DE 2015</title></head>"
        "<body><div class='col s12 customStyle'>"
        "<p>LEI Nº 16.002, DE 06 DE MAIO DE 2015</p>"
        "<h4>CAPÍTULO I</h4>"
        "<p>Art. 1º Texto sob título h4.</p>"
        "</div></body></html>"
    )
    docs = list(parse(h4_html, manifest))
    assert len(docs) == 1
    assert docs[0]["articles"][0].get("title_path") == "CAPÍTULO I"

