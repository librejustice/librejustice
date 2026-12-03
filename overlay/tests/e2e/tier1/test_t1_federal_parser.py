"""Tier 1 (happy-path) E2E tests for F3: Federal Parser (br.federal + S3-Am1 1.1.0)."""

from __future__ import annotations

from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

from overlay.tests.e2e.harness import (
    assert_three_bucket_invariants,
    import_target,
    load_captures,
    load_dated_lookups,
    load_schema,
    load_sentinels,
    make_tar_gz,
    raw_fixture_path,
    read_jsonl_store,
    validate_corpus_doc,
    validate_normalized_doc,
    write_manifest_yaml,
)


def _load_federal_manifest(repo_root: Path) -> dict[str, Any]:
    return yaml.safe_load(
        (repo_root / "overlay" / "manifests" / "federal.yaml").read_text(encoding="utf-8")
    )


def _capture_entry(rel_path: str) -> dict[str, Any]:
    for entry in load_captures()["captures"]:
        if entry["path"] == rel_path:
            return entry
    raise KeyError(f"Missing capture entry: {rel_path}")


def _dated_lookup(case_id: str) -> dict[str, Any]:
    for case in load_dated_lookups()["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup: {case_id}")


def _sample_senado_xml(
    *,
    doc_id: str,
    urn: str,
    tipo: str,
    numero: str,
    data_assinatura: str,
    norma_nome: str,
    ementa: str,
    pub_tipo: str = "ATMVACD",
    id_binario: str = "999001",
    revoked_whole: bool = False,
    pub_data: str | None = None,
) -> str:
    vide_block = (
        "<vides><vide><comentario>Declaração de Revogação Permanente da Norma no Todo</comentario></vide></vides>"
        if revoked_whole
        else "<vides><vide><comentario>Declaração de Alteração Permanente</comentario></vide></vides>"
    )
    pub_date_xml = f"<data>{pub_data}</data>" if pub_data else ""
    return (
        "<?xml version='1.0' encoding='UTF-8'?>"
        "<DetalheDocumento><documentos>"
        f'<documento id="{doc_id}">'
        "<identificacao>"
        f"<tipo>{tipo}</tipo><numero>{numero}</numero><normaNome>{norma_nome}</normaNome>"
        f"<dataassinatura>{data_assinatura}</dataassinatura>"
        f"<urlDocumento>https://normas.leg.br/?urn={urn}</urlDocumento>"
        "</identificacao>"
        "<publicacoes><publicacao>"
        f"<tipo>{pub_tipo}</tipo>{pub_date_xml}<dispositivo>Compilação</dispositivo>"
        f"<idBinario>{id_binario}</idBinario>"
        "</publicacao></publicacoes>"
        f"{vide_block}<ementa>{ementa}</ementa>"
        "</documento></documentos></DetalheDocumento>"
    )


def test_t1_f3_manifest_v1_1_and_sentinels_metadata_only(repo_root: Path) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    manifest = _load_federal_manifest(repo_root)
    jsonschema.Draft202012Validator(load_schema("source-manifest.schema.json")).validate(manifest)

    assert manifest["schema_version"] == "1.1.0"
    assert manifest["jurisdiction"] == "br.federal"
    assert manifest["text_source"]
    assert manifest["discovery_sources"]
    assert manifest["inventory_scope"]
    assert "PLV" in manifest["index_count_query"]["exclude_rango"]

    federal_sentinel_ids = {
        s["id"] for s in load_sentinels()["sentinels"] if s["jurisdiction"] == "br.federal"
    }
    assert federal_sentinel_ids.issubset(set(manifest["core_set"]))

    # Enacted legalize-br markdown must emit availability="metadata_only" with capture sha256
    enacted_path = raw_fixture_path("federal/enacted_legalize_br_sample.md")
    enacted_docs = list(federal.parse(enacted_path, manifest))
    assert len(enacted_docs) == 1
    enacted = enacted_docs[0]
    validate_normalized_doc(enacted)
    assert enacted["id"] == "urn:lex:br:federal:decreto:1988-04-28;95985"
    assert enacted["consolidated"] is False
    assert enacted["status"] == "in_force"
    assert enacted.get("availability") == "metadata_only"
    assert (
        enacted.get("capture", {}).get("sha256")
        == _capture_entry("overlay/fixtures/raw/federal/enacted_legalize_br_sample.md")["sha256"]
    )

    # CDC sample.json must emit full_text and PUB publication_date 1990-09-12
    cdc_docs = list(federal.parse(raw_fixture_path("federal/sample.json"), manifest))
    assert len(cdc_docs) == 1
    cdc = cdc_docs[0]
    validate_normalized_doc(cdc)
    assert cdc["id"] == "urn:lex:br:federal:lei:1990-09-11;8078"
    assert cdc.get("availability") == "full_text"
    assert cdc.get("publication_date") == "1990-09-12"


def test_t1_f3_cdc_article_extraction_and_title_path_hierarchy(repo_root: Path) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    manifest = _load_federal_manifest(repo_root)

    cdc_docs = list(federal.parse(raw_fixture_path("federal/sample.json"), manifest))
    assert len(cdc_docs) == 1
    cdc = cdc_docs[0]
    validate_normalized_doc(cdc)
    assert cdc["consolidated"] is True
    assert cdc["status"] == "in_force"
    assert len(cdc["articles"]) >= 90

    by_num = {a["number"]: a for a in cdc["articles"]}
    assert "49" in by_num
    assert "O consumidor pode desistir do contrato, no prazo de 7 dias" in by_num["49"]["text"]

    # Verify sibling heading pop (CAPÍTULO VI pops CAPÍTULO I) via public parse() on payload
    urn = "urn:lex:br:federal:lei:1990-09-11;8078"
    payload = {
        "urn": urn,
        "url": f"https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn={urn}",
        "fetched_at": "2026-12-02T00:00:00Z",
        "senado_xml": _sample_senado_xml(
            doc_id="554200",
            urn=urn,
            tipo="LEI-n",
            numero="8078",
            data_assinatura="11/09/1990",
            norma_nome="CDC",
            ementa="Código de Defesa do Consumidor.",
        ),
        "camara_consolidated_html": (
            "<html><body>"
            "<p>TÍTULO I</p><p>CAPÍTULO I</p><p>Art. 1º Inicial.</p>"
            "<p>CAPÍTULO VI</p><p>Disposições Gerais</p>"
            "<p>Art. 49. O consumidor pode desistir do contrato.</p>"
            "</body></html>"
        ),
    }
    docs = list(federal.parse(payload, manifest))
    assert len(docs) == 1
    parsed_by_num = {a["number"]: a for a in docs[0]["articles"]}
    assert parsed_by_num["49"]["title_path"] == "TÍTULO I > CAPÍTULO VI > Disposições Gerais"


def test_t1_f3_lgpd_dated_lookups_dl1_and_dl2(repo_root: Path) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    resolve_fn = getattr(federal.official_sources, "resolve_article_at", None)
    if not callable(resolve_fn):
        pytest.fail("S3-Am1 official_sources.resolve_article_at not yet implemented")

    manifest = _load_federal_manifest(repo_root)
    dl1 = _dated_lookup("DL-1")
    dl2 = _dated_lookup("DL-2")
    lgpd_path = repo_root / dl1["capture_file"]

    docs = list(federal.parse(lgpd_path, manifest))
    assert len(docs) == 1
    doc = docs[0]
    validate_normalized_doc(doc)
    assert doc["id"] == dl1["doc_id"]
    assert doc["jurisdiction"] == dl1["expected_jurisdiction"]
    assert doc.get("availability") == "full_text"
    assert doc["consolidated"] is True
    assert doc["capture"]["sha256"] == _capture_entry(dl1["capture_file"])["sha256"]

    res_dl1 = resolve_fn(doc, dl1["article"], dl1["as_of"])
    assert res_dl1["status"] == dl1["expected_status"] == "not_yet_in_force"
    assert res_dl1["history"] == dl1["expected_history"] == "verified"
    assert res_dl1["evidence"] == dl1["expected_evidence"] == "commencement_clause"
    assert dl1["expected_text_contains"] in res_dl1["text"]

    res_dl2 = resolve_fn(doc, dl2["article"], dl2["as_of"])
    assert res_dl2["status"] == dl2["expected_status"] == "in_force"
    assert res_dl2["history"] == dl2["expected_history"] == "verified"
    assert res_dl2["evidence"] == dl2["expected_evidence"] == "commencement_clause"
    assert res_dl2["effective_from"] == "2021-08-01"
    assert res_dl2["effective_to"] is None
    assert dl2["expected_text_contains"] in res_dl2["text"]

    # Non-52/53/54 articles must NOT inherit 2021-08-01 commencement
    by_num = {a["number"]: a for a in doc["articles"]}
    for other_num in ("1", "51", "55-A", "65"):
        assert by_num[other_num].get("history") == "unavailable"
        other_res = resolve_fn(doc, other_num, dl1["as_of"])
        assert other_res["status"] == "unknown"
        assert other_res["history"] == "unavailable"


def test_t1_f3_pre1988_gap_fill_and_status_derivation_offline(
    repo_root: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    manifest = _load_federal_manifest(repo_root)

    clt_urn = "urn:lex:br:federal:decreto.lei:1943-05-01;5452"
    cp_urn = "urn:lex:br:federal:decreto.lei:1940-12-07;2848"
    rev_urn = "urn:lex:br:federal:lei:1973-01-11;5869"

    fake_xmls = {
        clt_urn: _sample_senado_xml(
            doc_id="530547",
            urn=clt_urn,
            tipo="DEL",
            numero="5452",
            data_assinatura="01/05/1943",
            norma_nome="CLT",
            ementa="Consolidação das Leis do Trabalho.",
            pub_tipo="ATMVACD",
            id_binario="37353698",
        ),
        cp_urn: _sample_senado_xml(
            doc_id="527942",
            urn=cp_urn,
            tipo="DEL",
            numero="2848",
            data_assinatura="07/12/1940",
            norma_nome="Código Penal",
            ementa="Código Penal.",
            pub_tipo="PUB",
            id_binario="15636360",
        ),
        rev_urn: _sample_senado_xml(
            doc_id="548000",
            urn=rev_urn,
            tipo="LEI-n",
            numero="5869",
            data_assinatura="11/01/1973",
            norma_nome="CPC 1973",
            ementa="Código de Processo Civil.",
            pub_tipo="PUB",
            id_binario="15600001",
            revoked_whole=True,
        ),
    }
    fake_htmls = {
        ("530547", "37353698"): "<html><body><p>Art. 1º Esta Consolidação estatui as normas.</p></body></html>",
        ("527942", "15636360"): "<html><body><p>Art. 1º Não há crime sem lei anterior.</p></body></html>",
        ("548000", "15600001"): "<html><body><p>Art. 1º A jurisdição civil.</p></body></html>",
    }

    monkeypatch.setattr(
        federal.official_sources,
        "fetch_senado_urn_xml",
        lambda urn, cache_dir=None: fake_xmls[urn].encode("utf-8"),
    )
    monkeypatch.setattr(
        federal.official_sources,
        "fetch_senado_publication_bytes",
        lambda doc_id, id_binario, cache_dir=None: fake_htmls[(doc_id, id_binario)].encode(),
    )

    clt_doc = federal.official_sources.fetch_and_parse_urn(clt_urn, manifest, cache_dir=tmp_path)
    validate_normalized_doc(clt_doc)
    assert clt_doc["consolidated"] is True
    assert clt_doc["status"] == "in_force"

    cp_doc = federal.official_sources.fetch_and_parse_urn(cp_urn, manifest, cache_dir=tmp_path)
    validate_normalized_doc(cp_doc)
    assert cp_doc["consolidated"] is False
    assert cp_doc["status"] == "in_force"

    rev_doc = federal.official_sources.fetch_and_parse_urn(rev_urn, manifest, cache_dir=tmp_path)
    validate_normalized_doc(rev_doc)
    assert rev_doc["status"] == "revoked"


def test_t1_f3_three_bucket_ingest_and_idempotency(
    repo_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    core = import_target("overlay.ingest.core")
    federal = import_target("overlay.ingest.parsers.federal")

    fetch_camara = getattr(federal.official_sources, "fetch_camara_html", None)
    if not callable(fetch_camara):
        pytest.fail("S3-Am1 official_sources.fetch_camara_html not yet implemented")

    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    lgpd_xml = _sample_senado_xml(
        doc_id="27457334",
        urn=lgpd_urn,
        tipo="LEI-n",
        numero="13709",
        data_assinatura="14/08/2018",
        norma_nome="Lei nº 13.709 de 14/08/2018",
        ementa="LGPD.",
        pub_tipo="PUB",
        id_binario="27457731",
        pub_data="15/08/2018",
    )
    lgpd_html = raw_fixture_path("federal/lgpd_camara_updated.html").read_text(encoding="utf-8")

    monkeypatch.setattr(
        federal.official_sources,
        "fetch_senado_urn_xml",
        lambda urn, cache_dir=None: lgpd_xml.encode("utf-8"),
    )
    monkeypatch.setattr(
        federal.official_sources,
        "fetch_camara_html",
        lambda _url, cache_dir=None: (lgpd_html, lgpd_html.encode("utf-8")),
    )

    enacted_1 = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")
    enacted_2 = enacted_1.replace("000787952", "000787953").replace("95985", "95986")
    tarball = make_tar_gz(
        tmp_path,
        {
            "legalize-br-main/br/000787952.md": enacted_1,
            "legalize-br-main/br/000787953.md": enacted_2,
        },
    )

    manifest = _load_federal_manifest(repo_root)
    manifest["url"] = f"file://{tarball}"
    manifest["core_set"] = [lgpd_urn]
    manifest["invalid_ratio_threshold"] = 0.5
    manifest_path = write_manifest_yaml(tmp_path, manifest, filename="federal_t1.yaml")

    exit1, rep1 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit1 == 0
    assert rep1["inventory_count"] == 3
    assert rep1["full_text"] == 1
    assert rep1["metadata_only"] == 2
    assert rep1["failed"] == 0
    assert rep1["core_set_coverage"] == pytest.approx(1.0)
    assert_three_bucket_invariants(rep1)

    stored = {d["id"]: d for d in read_jsonl_store(isolated_store_dir, "federal")}
    assert stored[lgpd_urn]["availability"] == "full_text"
    assert stored[lgpd_urn].get("publication_date") == "2018-08-15"
    assert stored["urn:lex:br:federal:decreto:1988-04-28;95985"]["availability"] == "metadata_only"

    exit2, rep2 = core.run_ingest(manifest_path=manifest_path, store_dir=isolated_store_dir)
    assert exit2 == 0
    assert rep2["new"] == 0
    assert rep2["updated"] == 0
    assert rep2["duplicate"] == 3


def test_t1_f3_corpus_doc_projection_smoke(repo_root: Path) -> None:
    federal = import_target("overlay.ingest.parsers.federal")
    manifest = _load_federal_manifest(repo_root)

    cdc = list(federal.parse(raw_fixture_path("federal/sample.json"), manifest))[0]
    corpus_doc = {
        "text_uid": cdc["id"],
        "source": cdc["source_id"],
        "jurisdiction": "BR",
        "language": "pt",
        "title": cdc["title"],
        "nature": cdc["doc_type"],
        "date_texte": cdc["date"],
        "source_url": cdc["source_url"],
        "source_asof": cdc["fetched_at"][:10],
        "articles": [
            {
                "num": art["number"],
                "texte": art["text"],
                **({"title_path": art["title_path"]} if "title_path" in art else {}),
            }
            for art in cdc["articles"]
        ],
    }
    validate_corpus_doc(corpus_doc)
