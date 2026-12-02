from __future__ import annotations

import io
import json
import tarfile
from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[5]
MANIFEST_PATH = REPO_ROOT / "overlay" / "manifests" / "federal.yaml"
DOCUMENT_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "normalized-document.schema.json"
MANIFEST_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "source-manifest.schema.json"
SENTINELS_PATH = REPO_ROOT / "overlay" / "fixtures" / "sentinels.yaml"

FEDERAL_RAW_DIR = REPO_ROOT / "overlay" / "fixtures" / "raw" / "federal"
FEDERAL_SAMPLE_JSON = FEDERAL_RAW_DIR / "sample.json"
ENACTED_MD_SAMPLE = FEDERAL_RAW_DIR / "enacted_legalize_br_sample.md"
PL_BILL_SAMPLE = FEDERAL_RAW_DIR / "pl_bill_sample.md"


def _load_manifest() -> dict[str, Any]:
    return yaml.safe_load(MANIFEST_PATH.read_text(encoding="utf-8"))


def _load_doc_validator() -> jsonschema.Draft202012Validator:
    schema = json.loads(DOCUMENT_SCHEMA_PATH.read_text(encoding="utf-8"))
    return jsonschema.Draft202012Validator(schema)


def _make_tar_gz(tmp_path: Path, files: dict[str, str], name: str = "legalize-br-test.tar.gz") -> Path:
    archive_path = tmp_path / name
    with tarfile.open(archive_path, "w:gz") as tf:
        for rel_path, content in files.items():
            raw = content.encode("utf-8")
            info = tarfile.TarInfo(name=f"legalize-br-main/{rel_path}")
            info.size = len(raw)
            tf.addfile(info, io.BytesIO(raw))
    return archive_path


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
) -> str:
    vide_block = ""
    if revoked_whole:
        vide_block = (
            "<vides><vide>"
            "<comentario>Declaração de Revogação Permanente da Norma no Todo</comentario>"
            "</vide></vides>"
        )
    else:
        vide_block = "<vides><vide><comentario>Declaração de Alteração Permanente</comentario></vide></vides>"
    return (
        "<?xml version='1.0' encoding='UTF-8'?>"
        "<DetalheDocumento>"
        "<documentos>"
        f'<documento id="{doc_id}">'
        "<identificacao>"
        f"<tipo>{tipo}</tipo>"
        f"<numero>{numero}</numero>"
        f"<normaNome>{norma_nome}</normaNome>"
        f"<dataassinatura>{data_assinatura}</dataassinatura>"
        f"<urlDocumento>https://normas.leg.br/?urn={urn}</urlDocumento>"
        "</identificacao>"
        "<publicacoes>"
        "<publicacao>"
        f"<tipo>{pub_tipo}</tipo>"
        "<dispositivo>Compilação</dispositivo>"
        f"<idBinario>{id_binario}</idBinario>"
        "</publicacao>"
        "</publicacoes>"
        f"{vide_block}"
        f"<ementa>{ementa}</ementa>"
        "</documento>"
        "</documentos>"
        "</DetalheDocumento>"
    )


def test_federal_manifest_valid() -> None:
    manifest_schema = json.loads(MANIFEST_SCHEMA_PATH.read_text(encoding="utf-8"))
    manifest = _load_manifest()
    jsonschema.validate(instance=manifest, schema=manifest_schema)

    assert manifest["source_id"] == "federal"
    assert manifest["parser"] == "federal"
    assert manifest["jurisdiction"] == "br.federal"
    assert manifest["licence_status"] == "verified"
    assert manifest["invalid_ratio_threshold"] <= 0.05

    sentinels_data = yaml.safe_load(SENTINELS_PATH.read_text(encoding="utf-8"))
    federal_sentinel_ids = {
        entry["id"]
        for entry in sentinels_data["sentinels"]
        if entry["jurisdiction"] == "br.federal"
    }
    assert federal_sentinel_ids.issubset(set(manifest["core_set"]))


def test_federal_sentinels() -> None:
    from overlay.ingest.parsers.federal import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()

    # 1. Enacted legalize-br markdown fixture (Decreto 95.985/1988)
    enacted_docs = list(parse(ENACTED_MD_SAMPLE, manifest))
    assert len(enacted_docs) == 1
    enacted = enacted_docs[0]
    assert enacted["id"] == "urn:lex:br:federal:decreto:1988-04-28;95985"
    assert enacted["source_id"] == "federal"
    assert enacted["jurisdiction"] == "br.federal"
    assert enacted["consolidated"] is False
    assert enacted["status"] == "in_force"
    assert list(validator.iter_errors(enacted)) == []

    # 2. CDC Lei 8.078/1990 official sample.json fixture
    cdc_docs = list(parse(FEDERAL_SAMPLE_JSON, manifest))
    assert len(cdc_docs) == 1
    cdc = cdc_docs[0]
    assert cdc["id"] == "urn:lex:br:federal:lei:1990-09-11;8078"
    assert cdc["doc_type"] == "lei"
    assert cdc["number"] == "8078"
    assert cdc["date"] == "1990-09-11"
    assert cdc["consolidated"] is True
    assert cdc["status"] == "in_force"
    assert list(validator.iter_errors(cdc)) == []

    # 3. CF/1988 sentinel via official Senado/Câmara payload
    cf_urn = "urn:lex:br:federal:constituicao:1988-10-05;1988"
    cf_payload = {
        "urn": cf_urn,
        "url": f"https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn={cf_urn}",
        "fetched_at": "2026-12-02T23:13:26Z",
        "senado_xml": _sample_senado_xml(
            doc_id="579494",
            urn=cf_urn,
            tipo="CONST",
            numero="1988",
            data_assinatura="05/10/1988",
            norma_nome="Constituição da República Federativa do Brasil de 1988",
            ementa="Constituição da República Federativa do Brasil.",
            pub_tipo="ATMVA",
        ),
        "camara_consolidated_html": (
            "<html><body>"
            "<p>Art. 1º A República Federativa do Brasil, formada pela união indissolúvel dos Estados e Municípios e do Distrito Federal, constitui-se em Estado Democrático de Direito.</p>"
            "<p>Art. 5º Todos são iguais perante a lei, sem distinção de qualquer natureza.</p>"
            "</body></html>"
        ),
    }
    cf_docs = list(parse(cf_payload, manifest))
    assert len(cf_docs) == 1
    cf = cf_docs[0]
    assert cf["id"] == cf_urn
    assert cf["doc_type"] == "constituicao"
    assert cf["number"] == "1988"
    assert cf["date"] == "1988-10-05"
    assert cf["consolidated"] is True
    assert cf["status"] == "in_force"
    assert len(cf["articles"]) == 2
    assert list(validator.iter_errors(cf)) == []


def test_pl_filtered(tmp_path: Path) -> None:
    from overlay.ingest.parsers.federal import parse

    manifest = _load_manifest()
    manifest["index_count_query"] = {**manifest["index_count_query"], "official_gap_fill": False}

    # Direct PL fixture must emit ZERO documents
    assert list(parse(PL_BILL_SAMPLE, manifest)) == []

    # Tarball mixing PL, PLP, PEC, MPV, Municipal, Estadual, and enacted Federal Lei
    pl_text = PL_BILL_SAMPLE.read_text(encoding="utf-8")
    plp_text = pl_text.replace("rango: PL", "rango: PLP").replace("CAMARA-2616963", "CAMARA-9990001")
    pec_text = pl_text.replace("rango: PL", "rango: PEC").replace("CAMARA-2616963", "CAMARA-9990002")
    mpv_text = pl_text.replace("rango: PL", "rango: MPV").replace("CAMARA-2616963", "CAMARA-9990003")
    municipal_text = (
        "---\n"
        "url: \"https://raw.githubusercontent.com/danalec/legalize-br/main/br/0001.md\"\n"
        "fetched_at: \"2026-12-02T23:13:26Z\"\n"
        "titulo: Lei Municipal nº 100\n"
        "identificador: 0001\n"
        "pais: br\n"
        "rango: Lei\n"
        "fecha_publicacion: 1988-05-10\n"
        "estado: vigente\n"
        "extra:\n"
        "  ementa: Lei municipal de teste.\n"
        "  lexml_urn: urn:lex:br;sao.paulo;sao.paulo:municipal:lei:1988-05-10;100\n"
        "  autoridade: Municipal\n"
        "---\n"
    )
    enacted_text = ENACTED_MD_SAMPLE.read_text(encoding="utf-8")

    tarball = _make_tar_gz(
        tmp_path,
        {
            "br/CAMARA-2616963.md": pl_text,
            "br/CAMARA-9990001.md": plp_text,
            "br/CAMARA-9990002.md": pec_text,
            "br/CAMARA-9990003.md": mpv_text,
            "br/0001.md": municipal_text,
            "br/000787952.md": enacted_text,
        },
    )
    docs = list(parse(tarball, manifest))
    assert [d["id"] for d in docs] == ["urn:lex:br:federal:decreto:1988-04-28;95985"]


def test_articles_extracted() -> None:
    from overlay.ingest.parsers.federal import parse

    manifest = _load_manifest()
    validator = _load_doc_validator()

    docs = list(parse(FEDERAL_SAMPLE_JSON, manifest))
    assert len(docs) == 1
    doc = docs[0]
    assert list(validator.iter_errors(doc)) == []

    articles = doc["articles"]
    assert len(articles) >= 90

    by_num = {art["number"]: art["text"] for art in articles}
    assert "1" in by_num
    assert "proteção e defesa do consumidor" in by_num["1"]

    assert "49" in by_num
    expected_art49_excerpt = (
        "Art. 49. O consumidor pode desistir do contrato, no prazo de 7 dias "
        "a contar de sua assinatura ou do ato de recebimento do produto ou serviço, "
        "sempre que a contratação de fornecimento de produtos e serviços ocorrer "
        "fora do estabelecimento comercial, especialmente por telefone ou a domicílio."
    )
    assert expected_art49_excerpt in by_num["49"]
    assert "direito de arrependimento" in by_num["49"]
    assert expected_art49_excerpt in doc["text"]


def test_pre_1988_gap_fill_and_status_derivation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.parsers.federal import official_sources, parse

    manifest = _load_manifest()
    validator = _load_doc_validator()

    clt_urn = "urn:lex:br:federal:decreto.lei:1943-05-01;5452"
    cp_urn = "urn:lex:br:federal:decreto.lei:1940-12-07;2848"
    revoked_urn = "urn:lex:br:federal:lei:1973-01-11;5869"

    # Mock Senado official fetcher so test stays 100% offline
    fake_xmls = {
        clt_urn: _sample_senado_xml(
            doc_id="530547",
            urn=clt_urn,
            tipo="DEL",
            numero="5452",
            data_assinatura="01/05/1943",
            norma_nome="Decreto-Lei nº 5.452 de 01/05/1943",
            ementa="Aprova a Consolidação das Leis do Trabalho.",
            pub_tipo="ATMVACD",
            id_binario="37353698",
        ),
        cp_urn: _sample_senado_xml(
            doc_id="527942",
            urn=cp_urn,
            tipo="DEL",
            numero="2848",
            data_assinatura="07/12/1940",
            norma_nome="Decreto-Lei nº 2.848 de 07/12/1940",
            ementa="Código Penal.",
            pub_tipo="PUB",
            id_binario="15636360",
        ),
        revoked_urn: _sample_senado_xml(
            doc_id="548000",
            urn=revoked_urn,
            tipo="LEI-n",
            numero="5869",
            data_assinatura="11/01/1973",
            norma_nome="Lei nº 5.869 de 11/01/1973",
            ementa="Institui o Código de Processo Civil.",
            pub_tipo="PUB",
            id_binario="15600001",
            revoked_whole=True,
        ),
    }
    fake_htmls = {
        ("530547", "37353698"): "<html><body><p>Art. 1º Esta Consolidação estatui as normas que regulam as relações individuais e coletivas de trabalho.</p></body></html>",
        ("527942", "15636360"): "<html><body><p>Art. 1º Não há crime sem lei anterior que o defina.</p></body></html>",
        ("548000", "15600001"): "<html><body><p>Art. 1º A jurisdição civil é exercida pelos juízes.</p></body></html>",
    }

    monkeypatch.setattr(
        official_sources,
        "fetch_senado_urn_xml",
        lambda urn, cache_dir=None: fake_xmls[urn].encode("utf-8"),
    )
    monkeypatch.setattr(
        official_sources,
        "fetch_senado_publication_html",
        lambda doc_id, id_binario, cache_dir=None: fake_htmls[(doc_id, id_binario)],
    )

    clt_doc = official_sources.fetch_and_parse_urn(clt_urn, manifest, cache_dir=tmp_path)
    assert clt_doc["id"] == clt_urn
    assert clt_doc["doc_type"] == "decreto.lei"
    assert clt_doc["date"] == "1943-05-01"
    assert clt_doc["consolidated"] is True
    assert clt_doc["status"] == "in_force"
    assert len(clt_doc["articles"]) == 1
    assert list(validator.iter_errors(clt_doc)) == []

    # PUB-only (no ATMV*) must set consolidated=False
    cp_doc = official_sources.fetch_and_parse_urn(cp_urn, manifest, cache_dir=tmp_path)
    assert cp_doc["id"] == cp_urn
    assert cp_doc["consolidated"] is False
    assert cp_doc["status"] == "in_force"
    assert list(validator.iter_errors(cp_doc)) == []

    # Whole-norm revocation in Senado XML must set status="revoked"
    revoked_doc = official_sources.fetch_and_parse_urn(revoked_urn, manifest, cache_dir=tmp_path)
    assert revoked_doc["status"] == "revoked"
    assert list(validator.iter_errors(revoked_doc)) == []

    # Unknown estado in legalize-br markdown must derive status="unknown"
    unknown_md = (
        "---\n"
        "url: \"https://raw.githubusercontent.com/danalec/legalize-br/main/br/000999.md\"\n"
        "fetched_at: \"2026-12-02T23:13:26Z\"\n"
        "titulo: Lei nº 7.777, de 10 de maio de 1988\n"
        "identificador: 000999\n"
        "pais: br\n"
        "rango: Lei\n"
        "fecha_publicacion: 1988-05-10\n"
        "estado: desconhecido\n"
        "extra:\n"
        "  ementa: Ementa de teste com: dois pontos.\n"
        "  lexml_urn: urn:lex:br:federal:lei:1988-05-10;7777\n"
        "  autoridade: Federal\n"
        "---\n"
    )
    unknown_path = tmp_path / "unknown.md"
    unknown_path.write_text(unknown_md, encoding="utf-8")
    unknown_docs = list(parse(unknown_path, manifest))
    assert len(unknown_docs) == 1
    assert unknown_docs[0]["status"] == "unknown"
    assert unknown_docs[0]["consolidated"] is False
    assert "Ementa de teste com: dois pontos." in unknown_docs[0]["text"]


def test_count_index_and_ingest_integration(tmp_path: Path) -> None:
    from overlay.ingest.core.runner import run_ingest

    enacted_1 = ENACTED_MD_SAMPLE.read_text(encoding="utf-8")
    enacted_2 = (
        enacted_1.replace("000787952", "000787953")
        .replace("95985", "95986")
        .replace("95.985", "95.986")
    )
    pl_text = PL_BILL_SAMPLE.read_text(encoding="utf-8")
    tarball = _make_tar_gz(
        tmp_path,
        {
            "br/000787952.md": enacted_1,
            "br/000787953.md": enacted_2,
            "br/CAMARA-2616963.md": pl_text,
        },
    )
    manifest = _load_manifest()
    manifest["url"] = f"file://{tarball}"
    manifest["core_set"] = ["urn:lex:br:federal:decreto:1988-04-28;95985"]
    manifest["index_count_query"] = {
        "autoridade": "Federal",
        "exclude_rango": ["PL", "PLP", "PEC", "MPV", "PDC", "PLC", "PDS", "REQ"],
        "official_gap_fill": False,
    }
    manifest_path = tmp_path / "federal_test.yaml"
    manifest_path.write_text(yaml.safe_dump(manifest, sort_keys=False), encoding="utf-8")

    store_dir = tmp_path / "store"
    exit_code, report = run_ingest(manifest_path=manifest_path, store_dir=store_dir)
    assert exit_code == 0
    assert report["valid"] == 2
    assert report["invalid"] == 0
    assert report["index_count"] == 2
    assert report["coverage_ratio"] == pytest.approx(1.0)
    assert report["core_set_coverage"] == pytest.approx(1.0)
    assert report["non_consolidated_count"] == 2
