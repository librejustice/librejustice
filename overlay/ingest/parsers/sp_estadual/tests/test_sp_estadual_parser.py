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
MANIFEST_PATH = REPO_ROOT / "overlay" / "manifests" / "sp_estadual.yaml"
README_PATH = REPO_ROOT / "overlay" / "ingest" / "parsers" / "sp_estadual" / "README.md"
MANIFEST_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "source-manifest.schema.json"
DOCUMENT_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "normalized-document.schema.json"
SENTINELS_PATH = REPO_ROOT / "overlay" / "fixtures" / "sentinels.yaml"
DATED_LOOKUPS_PATH = REPO_ROOT / "overlay" / "fixtures" / "dated_lookups.yaml"
CAPTURES_PATH = REPO_ROOT / "overlay" / "fixtures" / "captures.yaml"

SP_RAW_DIR = REPO_ROOT / "overlay" / "fixtures" / "raw" / "sp_estadual"
SAMPLE_JSON = SP_RAW_DIR / "sample.json"
ALESP_EXCERPT_XML = SP_RAW_DIR / "alesp_normas_excerpt.xml"
LC863_ORIGINAL_HTML = SP_RAW_DIR / "lc863_1999_original.html"
LC863_VERSIONED_HTML = SP_RAW_DIR / "lc863_1999_versioned.html"
LC944_HTML = SP_RAW_DIR / "lc944_2003.html"


def _load_manifest() -> dict[str, Any]:
    return yaml.safe_load(MANIFEST_PATH.read_text(encoding="utf-8"))


def _load_doc_validator() -> jsonschema.Draft202012Validator:
    schema = json.loads(DOCUMENT_SCHEMA_PATH.read_text(encoding="utf-8"))
    return jsonschema.Draft202012Validator(schema)


def _load_capture(rel_path: str) -> dict[str, Any]:
    data = yaml.safe_load(CAPTURES_PATH.read_text(encoding="utf-8"))
    for entry in data["captures"]:
        if entry["path"] == rel_path:
            return entry
    raise KeyError(f"Missing capture entry: {rel_path}")


def _load_dated_lookup(case_id: str) -> dict[str, Any]:
    data = yaml.safe_load(DATED_LOOKUPS_PATH.read_text(encoding="utf-8"))
    for case in data["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup: {case_id}")


class _BytesResp:
    def __init__(self, payload: bytes) -> None:
        self._bio = io.BytesIO(payload)

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_args: object) -> None:
        return None

    def read(self, n: int = -1) -> bytes:
        return self._bio.read(n)


def test_sp_estadual_manifest_and_readme() -> None:
    manifest_schema = json.loads(MANIFEST_SCHEMA_PATH.read_text(encoding="utf-8"))
    manifest = _load_manifest()
    jsonschema.Draft202012Validator(manifest_schema).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["source_id"] == "sp_estadual"
    assert manifest["parser"] == "sp_estadual"
    assert manifest["jurisdiction"] == "br.sp.estadual"
    assert manifest["licence_status"] in {"verified", "unverified"}
    assert "normas.xml" in manifest["url"]
    assert "al.sp.gov.br" in manifest["text_source"]
    assert any("lexml" in str(u).lower() for u in manifest.get("discovery_sources", []))
    assert str(manifest.get("inventory_scope", "")).strip()

    sentinels = yaml.safe_load(SENTINELS_PATH.read_text(encoding="utf-8"))["sentinels"]
    sp_sentinels = {s["id"] for s in sentinels if s["jurisdiction"] == "br.sp.estadual"}
    assert len(sp_sentinels) == 4
    assert sp_sentinels.issubset(set(manifest["core_set"]))

    readme = README_PATH.read_text(encoding="utf-8")
    source_choice_lines = [line for line in readme.splitlines() if re.match(r"^source_choice:\s+", line)]
    assert len(source_choice_lines) == 1
    assert "normas.xml" in source_choice_lines[0]
    assert "al.sp.gov.br" in source_choice_lines[0]
    assert re.search(r"licen[çc]|public domain|dom[íi]nio p[úu]blico", readme, re.IGNORECASE)
    assert re.search(r"lexml.*(discover|urn|descoberta)", readme, re.IGNORECASE)


def test_sp_estadual_exports_both_init_and_parser_module() -> None:
    import overlay.ingest.parsers.sp_estadual as pkg
    import overlay.ingest.parsers.sp_estadual.parser as parser_mod

    for fn_name in ("parse", "parse_inventory", "count_inventory", "count_index", "resolve_article_at"):
        assert callable(getattr(pkg, fn_name, None)), f"Missing {fn_name} on package"
        assert callable(getattr(parser_mod, fn_name, None)), f"Missing {fn_name} on parser.py"


def test_sp_estadual_sentinels_and_sample_json_lexml_snippets() -> None:
    from overlay.ingest.parsers.sp_estadual import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()
    docs = list(parse(SAMPLE_JSON, manifest))
    assert len(docs) == 6

    ce_urn = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
    by_id = {d["id"]: d for d in docs}
    assert ce_urn in by_id

    ce = by_id[ce_urn]
    validator.validate(ce)
    assert ce["source_id"] == "sp_estadual"
    assert ce["jurisdiction"] == "br.sp.estadual"
    assert ce["doc_type"] == "constituicao"
    assert ce["date"] == "1989-10-05"
    assert ce["consolidated"] is True
    assert ce["availability"] == "full_text"
    assert ce["status"] == "in_force"
    assert ce["capture"]["sha256"] == _load_capture("overlay/fixtures/raw/sp_estadual/sample.json")["sha256"]
    assert ce["capture"]["media_type"] == "application/json"

    by_art = {a["number"]: a for a in ce["articles"]}
    assert {"1", "2", "5", "9", "10", "13", "14"}.issubset(by_art.keys())
    # Inline and block <s> and <em> must be stripped from operative article text
    assert "<s>" not in by_art["9"]["text"] and "<em>" not in by_art["9"]["text"]
    assert "a partir de 15 de março" not in by_art["9"]["text"]
    assert "1° de fevereiro" in by_art["9"]["text"]
    assert "de valor superior ao subsídio mensal" not in by_art["9"]["text"]
    assert by_art["9"].get("editorial_notes")

    # Remaining 5 LexML-only <docHit> Decretos must stay metadata_only and consolidated=False
    others = [d for uid, d in by_id.items() if uid != ce_urn]
    assert len(others) == 5
    for doc in others:
        validator.validate(doc)
        assert doc["availability"] == "metadata_only"
        assert doc["consolidated"] is False
        assert doc["articles"] == []
        assert doc["id"].startswith("urn:lex:br;sao.paulo:estadual:decreto:1989-")


def test_consolidated_flag_and_retificacao_stop_on_original_html() -> None:
    from overlay.ingest.parsers.sp_estadual import parse, resolve_article_at

    manifest = _load_manifest()
    validator = _load_doc_validator()

    orig_docs = list(parse(LC863_ORIGINAL_HTML, manifest))
    assert len(orig_docs) == 1
    orig = orig_docs[0]
    validator.validate(orig)

    assert orig["id"] == "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"
    assert orig["consolidated"] is False
    assert orig["availability"] == "full_text"
    assert orig["capture"]["role"] == "original_text"
    assert orig["capture"]["sha256"] == _load_capture("overlay/fixtures/raw/sp_estadual/lc863_1999_original.html")["sha256"]

    by_art = {a["number"]: a for a in orig["articles"]}
    # Retificação block at end must NOT clobber articles 3, 7, 11, 12
    assert "A lei será estruturada em três partes" in by_art["3"]["text"]
    assert "Onde se lê" not in by_art["3"]["text"]
    assert "Onde se lê" not in by_art["12"]["text"]
    assert "Parágrafo único" not in by_art["6"]["text"]

    for art in orig["articles"]:
        assert art.get("history") == "unavailable"
        assert not art.get("versions")

    res = resolve_article_at(orig, "6", "2003-07-26")
    assert res["status"] == "unknown"
    assert res["history"] == "unavailable"


def test_alesp_inventory_exact_datado_and_enacted_pl_preserved() -> None:
    from overlay.ingest.parsers.sp_estadual import count_inventory, parse_inventory

    manifest = _load_manifest()
    validator = _load_doc_validator()

    assert count_inventory(ALESP_EXCERPT_XML, manifest) == 5
    inv = parse_inventory(ALESP_EXCERPT_XML, manifest)
    assert inv.inventory_count == 5
    assert list(inv.failures) == []

    docs = list(inv.documents)
    assert len(docs) == 5
    for doc in docs:
        validator.validate(doc)
        assert doc["availability"] == "metadata_only"
        assert doc["capture"]["sha256"] == _load_capture("overlay/fixtures/raw/sp_estadual/alesp_normas_excerpt.xml")["sha256"]

    by_num = {d["number"]: d for d in docs}
    assert {"863", "944", "18516", "18515"}.issubset(by_num.keys())
    assert by_num["863"]["date"] == "1999-12-29"
    assert by_num["863"]["publication_date"] == "1999-12-30"
    assert by_num["944"]["date"] == "2003-06-26"
    assert by_num["944"]["publication_date"] == "2003-06-27"
    assert by_num["18516"]["date"] == "2026-11-27"
    assert by_num["18516"]["publication_date"] == "2026-11-30"
    assert by_num["18515"]["date"] == "2026-11-27"

    ce_docs = [d for d in docs if d["doc_type"] == "constituicao"]
    assert len(ce_docs) == 1
    assert ce_docs[0]["id"] == "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
    assert ce_docs[0]["publication_date"] == "1989-10-06"


def test_alesp_truncated_corrupt_empty_xml_raises_and_preserves_store(tmp_path: Path) -> None:
    from overlay.ingest.core import IncompleteInventoryError, run_ingest
    from overlay.ingest.parsers.sp_estadual import count_index, count_inventory, parse, parse_inventory

    manifest = _load_manifest()
    store_dir = tmp_path / "store"
    store_dir.mkdir()

    # Seed valid store first
    seed_manifest = {
        **manifest,
        "url": f"file://{SAMPLE_JSON}",
        "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
    }
    seed_path = tmp_path / "seed.yaml"
    seed_path.write_text(yaml.safe_dump(seed_manifest), encoding="utf-8")
    exit_ok, _ = run_ingest(manifest_path=seed_path, store_dir=store_dir)
    assert exit_ok == 0
    store_file = store_dir / "sp_estadual.jsonl"
    prior_bytes = store_file.read_bytes()

    xml_text = ALESP_EXCERPT_XML.read_text(encoding="utf-8")
    cases = [
        ("truncated.xml", xml_text[: len(xml_text) // 2]),
        ("corrupt.xml", "<<<not-valid-xml>>>"),
        ("empty.xml", ""),
        ("empty_root.xml", "<?xml version='1.0' encoding='UTF-8'?><normas></normas>"),
    ]
    for fname, content in cases:
        bad_path = tmp_path / fname
        bad_path.write_text(content, encoding="utf-8")
        with pytest.raises(IncompleteInventoryError):
            list(parse(bad_path, manifest))
        with pytest.raises(IncompleteInventoryError):
            parse_inventory(bad_path, manifest)
        with pytest.raises(IncompleteInventoryError):
            count_inventory(bad_path, manifest)

        bad_manifest = {**seed_manifest, "url": f"file://{bad_path}"}
        bad_mpath = tmp_path / f"{fname}.yaml"
        bad_mpath.write_text(yaml.safe_dump(bad_manifest), encoding="utf-8")
        exit_err, rep_err = run_ingest(manifest_path=bad_mpath, store_dir=store_dir)
        assert exit_err != 0
        assert rep_err["status"] == "error"
        assert store_file.read_bytes() == prior_bytes

        with pytest.raises(ValueError):
            count_index(bad_manifest)


def test_lc863_art6_before_and_after_lc944_and_lc944_quoted_articles() -> None:
    from overlay.ingest.parsers.sp_estadual import parse, resolve_article_at

    manifest = _load_manifest()
    validator = _load_doc_validator()

    # Parse LC 944/2003 directly
    lc944_docs = list(parse(LC944_HTML, manifest))
    assert len(lc944_docs) == 1
    lc944 = lc944_docs[0]
    validator.validate(lc944)
    assert lc944["id"] == "urn:lex:br;sao.paulo:estadual:lei.complementar:2003-06-26;944"
    assert lc944["date"] == "2003-06-26"
    assert lc944["publication_date"] == "2003-06-27"
    assert [a["number"] for a in lc944["articles"]] == ["1", "2"]
    assert "30 (trinta) dias" in lc944["articles"][1]["text"]

    # Parse versioned LC 863/1999 (with sibling lc944_2003.html in sp_estadual fixture dir)
    dl3 = _load_dated_lookup("DL-3")
    dl4 = _load_dated_lookup("DL-4")
    docs = list(parse(LC863_VERSIONED_HTML, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validator.validate(doc)
    assert doc["consolidated"] is True
    assert doc["capture"]["role"] == "consolidated_text"

    by_num = {a["number"]: a for a in doc["articles"]}
    art6 = by_num["6"]
    assert "<s>" not in art6["text"] and "<em>" not in art6["text"]
    assert "quando necessária, deverá indicar expressamente" not in art6["text"]
    assert "Parágrafo único" in art6["text"]
    assert art6["history"] == "verified"
    assert len(art6["versions"]) == 2
    assert any("944" in note for note in art6.get("editorial_notes", []))

    for pre_date in ("2003-06-26", "2003-06-27", dl3["as_of"]):
        res = resolve_article_at(doc, "6", pre_date)
        assert res["status"] == "superseded"
        assert res["history"] == "verified"
        assert res["evidence"] == "publication"
        assert res["effective_to"] == "2003-07-26"
        assert dl3["expected_text_contains"] in res["text"]
        assert dl3["expected_text_excludes"] not in res["text"]

    res_dl4 = resolve_article_at(doc, "6", dl4["as_of"])
    assert res_dl4["status"] == "in_force"
    assert res_dl4["history"] == "verified"
    assert res_dl4["evidence"] == "commencement_clause"
    assert res_dl4["effective_from"] == "2003-07-27"
    assert res_dl4["effective_to"] is None
    assert dl4["expected_text_contains"] in res_dl4["text"]
    assert dl4["expected_text_excludes"] not in res_dl4["text"]

    # Unamended articles retain history='unavailable' and no versions
    for unamended in ("1", "2", "4", "7"):
        assert by_num[unamended]["history"] == "unavailable"
        assert not by_num[unamended].get("versions")
        res_un = resolve_article_at(doc, unamended, "2003-07-27")
        assert res_un["status"] == "unknown"
        assert res_un["history"] == "unavailable"

    # Invalid dates raise ValueError
    for bad_date in ("2003-02-29", "2003/07/27", "not-a-date", ""):
        with pytest.raises(ValueError):
            resolve_article_at(doc, "6", bad_date)


def test_no_fabricated_versions_when_amending_act_absent(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_estadual import parse, resolve_article_at

    manifest = _load_manifest()
    isolated_html = tmp_path / "lc863_only.html"
    isolated_html.write_bytes(LC863_VERSIONED_HTML.read_bytes())

    doc = list(parse(isolated_html, manifest))[0]
    assert doc["consolidated"] is True
    by_num = {a["number"]: a for a in doc["articles"]}
    # Without lc944_2003.html available to verify DOE + vacatio, must NOT fabricate 2003-07-27
    assert by_num["6"]["history"] == "unavailable"
    assert not by_num["6"].get("versions")
    res = resolve_article_at(doc, "6", "2003-07-27")
    assert res["history"] == "unavailable"
    assert res["status"] == "unknown"


def test_lexml_only_xml_remains_metadata_only() -> None:
    from overlay.ingest.parsers.sp_estadual import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()

    lexml_xml = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<crossQueryResult totalDocs="1">\n'
        '  <docHit rank="1">\n'
        "    <meta>\n"
        "      <urn>urn:<snippet>lex:br;sao.paulo:estadual:<hit><term>decreto</term></hit>:1989-03-06;</snippet>29722</urn>\n"
        "      <date>1989-03-06</date>\n"
        "      <title><snippet><hit><term>Decreto</term></hit> nº 29.722, de 06/03/1989</snippet></title>\n"
        "      <description>Dispõe sobre Comissões.</description>\n"
        "    </meta>\n"
        "  </docHit>\n"
        "</crossQueryResult>\n"
    ).encode("utf-8")

    docs = list(parse(lexml_xml, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validator.validate(doc)
    assert doc["id"] == "urn:lex:br;sao.paulo:estadual:decreto:1989-03-06;29722"
    assert doc["availability"] == "metadata_only"
    assert doc["consolidated"] is False
    assert doc["capture"]["sha256"] == hashlib.sha256(lexml_xml).hexdigest()


def test_three_bucket_accounting_and_failed_act_fetch(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.core import run_ingest
    from overlay.ingest.parsers.sp_estadual import parse_inventory

    manifest = _load_manifest()
    monkeypatch.setattr(time, "sleep", lambda _s: None)
    monkeypatch.setenv("JL_CACHE_DIR", str(tmp_path / "cache"))

    two_normas_xml = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<normas source_url="https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml" '
        'source_total_records="2" fetched_at="2026-12-03T00:23:05Z">\n'
        "  <norma><data>1999-12-29</data><ementa>LC 863/1999</ementa><idNorma>8716</idNorma>"
        "<dataDO>1999-12-30</dataDO><numero>863</numero><idTipo>2</idTipo><situacao>1</situacao>"
        "<urlFicha>https://www.al.sp.gov.br/norma/8716</urlFicha></norma>\n"
        "  <norma><data>2003-06-26</data><ementa>LC 944/2003</ementa><idNorma>2035</idNorma>"
        "<dataDO>2003-06-27</dataDO><numero>944</numero><idTipo>2</idTipo><situacao>1</situacao>"
        "<urlFicha>https://www.al.sp.gov.br/norma/2035</urlFicha></norma>\n"
        "</normas>\n"
    ).encode("utf-8")
    lc863_bytes = LC863_VERSIONED_HTML.read_bytes()

    def _fake_urlopen(req: Any, *_args: Any, **_kwargs: Any) -> _BytesResp:
        url_str = req.full_url if isinstance(req, urllib.request.Request) else str(req)
        if "normas.xml" in url_str:
            return _BytesResp(two_normas_xml)
        if "8716" in url_str or "863" in url_str:
            return _BytesResp(lc863_bytes)
        raise urllib.error.HTTPError(
            url_str, 500, "Internal Server Error", hdrs=email.message.Message(), fp=io.BytesIO(b"")
        )

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)

    xml_url = "https://www3.al.sp.gov.br/repositorio/dados-abertos/output/xml/normas.xml"
    tol_manifest = {
        **manifest,
        "url": xml_url,
        "invalid_ratio_threshold": 0.6,
        "core_set": ["urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"],
        "index_count_query": {**manifest["index_count_query"], "fetch_acts": True},
    }
    inv = parse_inventory(xml_url, tol_manifest)
    assert inv.inventory_count == 2
    assert len(list(inv.failures)) == 1

    store_dir = tmp_path / "store"
    store_dir.mkdir()
    mpath = tmp_path / "tol.yaml"
    mpath.write_text(yaml.safe_dump(tol_manifest), encoding="utf-8")
    exit_code, rep = run_ingest(manifest_path=mpath, store_dir=store_dir)
    assert exit_code == 0
    assert rep["inventory_count"] == 2
    assert rep["full_text"] == 1
    assert rep["metadata_only"] == 0
    assert rep["failed"] == 1
    assert rep["full_text"] + rep["metadata_only"] + rep["failed"] == rep["inventory_count"]


def test_resolve_article_at_pre_commencement_returns_earliest_version_text() -> None:
    from overlay.ingest.parsers.sp_estadual import parse, resolve_article_at

    manifest = _load_manifest()
    doc = list(parse(LC863_VERSIONED_HTML, manifest))[0]

    res = resolve_article_at(doc, "6", "1999-12-28")
    assert res["status"] == "not_yet_in_force"
    assert res["history"] == "verified"
    assert "quando necessária, deverá indicar expressamente" in res["text"]
    assert "Parágrafo único" not in res["text"]


def test_inline_em_editorial_notes_stripped_while_keeping_genuine_emphasis(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_estadual import parse

    manifest = _load_manifest()
    html = (
        "<!DOCTYPE html><html><head><title>Lei nº 1.000, de 01 de janeiro de 2020</title></head>"
        "<body>"
        "<p><strong>Artigo 1º</strong> - Texto ativo do artigo. "
        "<em>- Redação dada pela Lei nº 1.001, de 02/03/2021.</em></p>"
        "<p>Artigo 2º - O <em>caput</em> deste artigo aplica-se sempre. <em>(NR)</em></p>"
        "</body></html>"
    )
    p = tmp_path / "inline_em.html"
    p.write_text(html, encoding="utf-8")

    doc = list(parse(p, manifest))[0]
    by_num = {a["number"]: a for a in doc["articles"]}
    assert by_num["1"]["text"] == "Artigo 1º - Texto ativo do artigo."
    assert by_num["1"]["editorial_notes"] == ["Redação dada pela Lei nº 1.001, de 02/03/2021."]
    assert by_num["2"]["text"] == "Artigo 2º - O caput deste artigo aplica-se sempre."
    assert by_num["2"]["editorial_notes"] == ["(NR)"]


def test_retificacao_p_tag_stops_extraction(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_estadual import parse

    manifest = _load_manifest()
    html = (
        "<!DOCTYPE html><html><head><title>Lei nº 2.000, de 01 de fevereiro de 2020</title></head>"
        "<body>"
        "<p>Artigo 1º - Texto original.</p>"
        "<p>RETIFICAÇÃO DO D.O. DE 05/02/2020</p>"
        "<p>Artigo 1º - Onde se lê: X; leia-se: Y.</p>"
        "</body></html>"
    )
    p = tmp_path / "retif_p.html"
    p.write_text(html, encoding="utf-8")

    doc = list(parse(p, manifest))[0]
    by_num = {a["number"]: a for a in doc["articles"]}
    assert by_num["1"]["text"] == "Artigo 1º - Texto original."
    assert "Onde se lê" not in by_num["1"]["text"]
    assert doc.get("publication_date") == "2020-02-05"


def test_alesp_xml_br_date_and_invalid_date_rejected(tmp_path: Path) -> None:
    from overlay.ingest.core import run_ingest
    from overlay.ingest.parsers.sp_estadual import parse_inventory

    manifest = _load_manifest()
    xml_bytes = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<normas fetched_at="2026-12-03T00:00:00Z">\n'
        "  <norma><data>29/12/1999</data><ementa>Lei válida BR</ementa><idNorma>1</idNorma>"
        "<dataDO>30/12/1999</dataDO><numero>100</numero><idTipo>9</idTipo><situacao>1</situacao></norma>\n"
        "  <norma><data>2023-02-29</data><ementa>Lei data inválida</ementa><idNorma>2</idNorma>"
        "<dataDO>2023-03-01</dataDO><numero>100</numero><idTipo>9</idTipo><situacao>1</situacao></norma>\n"
        "</normas>\n"
    ).encode("utf-8")

    inv = parse_inventory(xml_bytes, manifest)
    assert inv.inventory_count == 2
    assert len(inv.documents) == 1
    assert inv.documents[0]["date"] == "1999-12-29"
    assert inv.documents[0]["publication_date"] == "1999-12-30"
    assert len(inv.failures) == 1

    xml_path = tmp_path / "dates.xml"
    xml_path.write_bytes(xml_bytes)
    store_dir = tmp_path / "store"
    store_dir.mkdir()
    m_path = tmp_path / "m.yaml"
    m_path.write_text(
        yaml.safe_dump(
            {
                **manifest,
                "url": f"file://{xml_path}",
                "invalid_ratio_threshold": 0.6,
                "core_set": ["urn:lex:br;sao.paulo:estadual:lei:1999-12-29;100"],
            }
        ),
        encoding="utf-8",
    )
    exit_code, rep = run_ingest(manifest_path=m_path, store_dir=store_dir)
    assert exit_code == 0
    assert rep["inventory_count"] == 2
    assert rep["metadata_only"] == 1
    assert rep["failed"] == 1


def test_alesp_single_digit_day_lookup_and_situacao_1_revogacao_ementa(tmp_path: Path) -> None:
    from overlay.ingest.parsers.sp_estadual import parse, parse_inventory

    manifest = _load_manifest()

    # Two sibling laws with same number 123 on different dates; single-digit day citation must pick 2003-03-06
    sib_wrong = tmp_path / "lei123_1990.html"
    sib_wrong.write_text(
        "<!DOCTYPE html><html><head><title>Lei nº 123, de 10 de janeiro de 1990</title></head>"
        "<body><p>Artigo 1º - Outra lei.</p>"
        "<p>Artigo 2º - Esta lei entra em vigor na data de sua publicação.</p></body></html>",
        encoding="utf-8",
    )
    sib_right = tmp_path / "lei123_2003.html"
    sib_right.write_text(
        "<!DOCTYPE html><html><head><title>Lei nº 123, de 6 de março de 2003</title></head>"
        "<body><span id='txtDataPublicacao'>07/03/2003</span>"
        "<p>Artigo 1º - Altera lei anterior.</p>"
        "<p>Artigo 2º - Esta lei entra em vigor na data de sua publicação.</p></body></html>",
        encoding="utf-8",
    )
    main_html = tmp_path / "lei_main.html"
    main_html.write_text(
        "<!DOCTYPE html><html><head><title>Lei nº 50, de 1 de janeiro de 2000</title></head>"
        "<body><span id='txtDataPublicacao'>02/01/2000</span>"
        "<p><s>Artigo 1º - Texto antigo.</s></p>"
        "<p>Artigo 1º - Texto novo.</p>"
        "<p><em>- Redação dada pela Lei nº 123, de 6/03/2003.</em></p>"
        "<p>Artigo 2º - Esta lei entra em vigor na data de sua publicação.</p></body></html>",
        encoding="utf-8",
    )
    doc = list(parse(main_html, manifest))[0]
    art1 = doc["articles"][0]
    assert art1["history"] == "verified"
    assert art1["versions"][1]["amended_by"] == "urn:lex:br;sao.paulo:estadual:lei:2003-03-06;123"
    assert art1["versions"][1]["effective_from"] == "2003-03-07"

    # situacao == 1 with active "Declara revogados..." must stay in_force; explicit "(Revogada)" becomes revoked
    xml_bytes = (
        '<?xml version="1.0" encoding="UTF-8"?>\n'
        '<normas fetched_at="2026-12-03T00:00:00Z">\n'
        "  <norma><data>2020-01-10</data><ementa>Declara revogados os decretos caducos.</ementa>"
        "<idNorma>10</idNorma><numero>10</numero><idTipo>9</idTipo><situacao>1</situacao></norma>\n"
        "  <norma><data>2020-01-11</data><ementa>Norma antiga (Revogada)</ementa>"
        "<idNorma>11</idNorma><numero>11</numero><idTipo>9</idTipo><situacao>1</situacao></norma>\n"
        "</normas>\n"
    ).encode("utf-8")
    inv = parse_inventory(xml_bytes, manifest)
    by_num = {d["number"]: d for d in inv.documents}
    assert by_num["10"]["status"] == "in_force"
    assert by_num["11"]["status"] == "revoked"



def test_live_manifest_pilot_and_measured_index(monkeypatch):
    from overlay.ingest.parsers.sp_estadual import alesp, count_index, parse_inventory

    manifest = _load_manifest()
    captures = {manifest["url"]: ALESP_EXCERPT_XML.read_bytes()}
    constitution = manifest["index_count_query"]["full_text_acts"]["155101"]
    captures[constitution] = (
        "<html><body><h1>CONSTITUIÇÃO ESTADUAL, DE 05 DE OUTUBRO DE 1989</h1>"
        "<p>Artigo 1º - O Estado de São Paulo, integrante da República Federativa "
        "do Brasil, exerce as competências que não lhe são vedadas pela Constituição "
        "Federal.</p></body></html>"
    ).encode()
    for path in (LC863_VERSIONED_HTML, LC944_HTML):
        capture = _load_capture(str(path.relative_to(REPO_ROOT)))
        captures[capture["url"]] = path.read_bytes()
    monkeypatch.setattr(alesp, "_fetch_cached_or_remote",
                        lambda url, **kwargs: captures[url])
    result = parse_inventory(None, manifest)
    docs = {doc["id_norma"]: doc for doc in result.documents}
    assert not result.failures
    assert docs["155101"]["availability"] == "full_text"
    assert docs["155101"]["publication_date"] == "1989-10-06"
    assert docs["8716"]["availability"] == docs["2035"]["availability"] == "full_text"
    for day, status in [("2003-07-26", "superseded"), ("2003-07-27", "in_force")]:
        assert alesp.resolve_article_at(docs["8716"], "6", day)["status"] == status
    assert count_index(manifest) == result.inventory_count == 5


def test_distinct_alesp_decrees_with_same_number_and_signature_date():
    from overlay.ingest.parsers.sp_estadual import parse_inventory

    rows = [
        f"<norma><idNorma>{key}</idNorma><idTipo>3</idTipo><numero>16308</numero>"
        "<data>1980-12-04</data></norma>"
        for key in ("71177", "71178")
    ]
    def identities(entries):
        result = parse_inventory("<normas>" + "".join(entries) + "</normas>", _load_manifest())
        return {(doc["id_norma"], doc["id"], doc["doc_type"]) for doc in result.documents}

    expected = {(key, f"urn:jl:sp_estadual:decreto:1980-12-04;{key}", "decreto")
                for key in ("71177", "71178")}
    assert identities(rows) == identities(reversed(rows)) == expected


def test_default_manifest_selects_core_and_temporal_acts():
    selected = _load_manifest()["index_count_query"]["full_text_acts"]
    sentinels = yaml.safe_load(SENTINELS_PATH.read_text())["sentinels"]
    urls = {row["number"]: row["source_url"] for row in sentinels
            if row["source_id"] == "sp_estadual"}
    for key, number in {"10": "11030", "7505": "10177", "25030": "6374", "155101": "1989"}.items():
        assert selected[key] == urls[number]
    assert set(selected) == {"10", "7505", "25030", "155101", "2035", "8716"}


def test_lei_11030_inline_articles():
    from overlay.ingest.parsers.sp_estadual.alesp import parse_act_html

    # Verbatim official paragraph, including the CR before each strong tag.
    paragraph = b"<html><body>" + LEI_11030_PARAGRAPH + b"</body></html>"
    doc = parse_act_html(paragraph, _load_manifest(), number_override="11030")
    assert doc["availability"] == "full_text"
    first, second = doc["articles"]
    assert (first["number"], second["number"]) == ("1", "2")
    assert "Joaquim Quintino" in first["text"]
    assert second["text"].endswith("na data de sua publicação.")
    assert "Palácio dos Bandeirantes" not in doc["text"]


LEI_11030_PARAGRAPH = (
    b'<p>\r\n'
    b'O GOVERNADOR DO ESTADO DE S&Atilde;O PAULO:<br />\r\n'
    b'Fa&ccedil;o saber que a Assembl&eacute;ia Legislativa decreta e eu promulgo a seguinte lei:<br />\r'
    b'<strong>\n'
    b'Artigo 1.&ordm; - </strong>Passa a denominar-se &ldquo;Joaquim Quintino&rdquo; a ponte sobre o Rio Taquari, localizada no km 309 da SP-255, que divide os Munic&iacute;pios de Taquarituba e Ita&iacute;.<br />\r'
    b'<strong>\n'
    b'Artigo 2.&ordm; - </strong>Esta lei entra em vigor na data de sua publica&ccedil;&atilde;o.<br />\r\n'
    b'Pal&aacute;cio dos Bandeirantes, 4 de janeiro de 2002.<br />\r\n'
    b'GERALDO ALCKMIN<br />\r\n'
    b'Michael Paul Zeitlin<br />\r\n'
    b'Secret&aacute;rio dos Transportes<br />\r\n'
    b'Jo&atilde;o Caramez<br />\r\n'
    b'Secret&aacute;rio-Chefe da Casa Civil<br />\r\n'
    b'Antonio Angarita<br />\r\n'
    b'Secret&aacute;rio do Governo e Gest&atilde;o Estrat&eacute;gica<br />\r\n'
    b'Publicada na Assessoria T&eacute;cnico-Legislativa, aos 4 de janeiro de 2002.</p>'
)


def test_official_situation_values_do_not_conflate_suspension_and_revocation():
    from overlay.ingest.parsers.sp_estadual.alesp import parse_alesp_normas_xml
    rows = "".join(
        f"<norma><idNorma>{code}</idNorma><numero>{code}</numero><idTipo>9</idTipo>"
        f"<data>2024-01-02</data><situacao>{code}</situacao></norma>"
        for code in range(2, 7)
    )
    result = parse_alesp_normas_xml(f"<normas>{rows}</normas>".encode(), {})
    assert {d["source_situation"]: d["status"] for d in result.documents} == {
        "2": "unknown", "3": "unknown", "4": "unknown", "5": "revoked", "6": "unknown"
    }
