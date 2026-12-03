from __future__ import annotations

import hashlib
import http.client
import io
import json
import tarfile
import urllib.request
from pathlib import Path
from typing import Any, Self

import jsonschema
import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[5]
MANIFEST_PATH = REPO_ROOT / "overlay" / "manifests" / "federal.yaml"
DOCUMENT_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "normalized-document.schema.json"
MANIFEST_SCHEMA_PATH = REPO_ROOT / "overlay" / "contracts" / "source-manifest.schema.json"
SENTINELS_PATH = REPO_ROOT / "overlay" / "fixtures" / "sentinels.yaml"
DATED_LOOKUPS_PATH = REPO_ROOT / "overlay" / "fixtures" / "dated_lookups.yaml"
CAPTURES_PATH = REPO_ROOT / "overlay" / "fixtures" / "captures.yaml"

FEDERAL_RAW_DIR = REPO_ROOT / "overlay" / "fixtures" / "raw" / "federal"
FEDERAL_SAMPLE_JSON = FEDERAL_RAW_DIR / "sample.json"
ENACTED_MD_SAMPLE = FEDERAL_RAW_DIR / "enacted_legalize_br_sample.md"
PL_BILL_SAMPLE = FEDERAL_RAW_DIR / "pl_bill_sample.md"
LGPD_CAMARA_UPDATED = FEDERAL_RAW_DIR / "lgpd_camara_updated.html"
LGPD_REPUBLICACAO_PARCIAL = FEDERAL_RAW_DIR / "lgpd_republicacao_parcial.html"


def _load_dated_lookup(case_id: str) -> dict[str, Any]:
    data = yaml.safe_load(DATED_LOOKUPS_PATH.read_text(encoding="utf-8"))
    for case in data["cases"]:
        if case["id"] == case_id:
            return case
    raise KeyError(f"Missing dated lookup case {case_id}")


def _load_capture_entry(rel_path: str) -> dict[str, Any]:
    data = yaml.safe_load(CAPTURES_PATH.read_text(encoding="utf-8"))
    for entry in data["captures"]:
        if entry["path"] == rel_path:
            return entry
    raise KeyError(f"Missing capture entry {rel_path}")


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
    assert manifest["schema_version"] == "1.1.0"
    assert manifest.get("text_source")
    assert manifest.get("discovery_sources")
    assert manifest.get("inventory_scope")
    assert "PLV" in manifest["index_count_query"]["exclude_rango"]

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
        "fetch_senado_publication_bytes",
        lambda doc_id, id_binario, cache_dir=None: fake_htmls[(doc_id, id_binario)].encode(),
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
    assert report["inventory_count"] == 2
    assert report["full_text"] == 0
    assert report["metadata_only"] == 2
    assert report["failed"] == 0


def test_article_numbering_edge_cases() -> None:
    from overlay.ingest.parsers.federal.official_sources import (
        extract_articles_from_html,
    )

    html = (
        "<html><body>"
        "<p>Art. 1º Primeiro artigo.</p>"
        "<p>Art. 7º O tratamento de dados pessoais somente poderá ser realizado nas seguintes hipóteses:</p>"
        "<p>Art. 3º-A. O processo penal terá estrutura acusatória.</p>"
        "<p>Art. 8º-A. Fica instituída a Semana Nacional.</p>"
        "<p>Art. 169 Será obrigatória a notificação das doenças profissionais.</p>"
        "<p>Art. l97. Constranger alguém, mediante violência ou grave ameaça:</p>"
        "<p>Art. 227 É dever da família, da sociedade e do Estado assegurar à criança.</p>"
        "<p>Art. 227 da Constituição Federal e Art. 5º da Lei nº 1.000 não devem ser quebrados.</p>"
        "<p>Art. 359-M-A. Quando os delitos deste Capítulo estão inseridos no mesmo contexto.</p>"
        "<p>Art. 359-M-B. Quando os crimes previstos neste Capítulo forem praticados em multidão.</p>"
        "<p>Art. 1.000. A sociedade em conta de participação.</p>"
        "<p>Art. 1.046-A. Regra processual.</p>"
        "<p>Art. 1.583 A guarda será unilateral ou compartilhada.</p>"
        "<p>Art 1.636. O pai ou a mãe que contrai novas núpcias.</p>"
        "<p>Art. 2.031 As associações, sociedades e fundações.</p>"
        "<p>Art. 2.046. Este Código entra em vigor.</p>"
        "<p>\"Art. 15. Decorridos sessenta dias\" (texto alterado de outra lei).</p>"
        "</body></html>"
    )
    _, articles = extract_articles_from_html(html)
    numbers = [art["number"] for art in articles]
    assert numbers == [
        "1",
        "7",
        "3-A",
        "8-A",
        "169",
        "197",
        "227",
        "359-M-A",
        "359-M-B",
        "1000",
        "1046-A",
        "1583",
        "1636",
        "2031",
        "2046",
    ]
    by_num = {art["number"]: art["text"] for art in articles}
    assert by_num["7"].startswith("Art. 7º O tratamento")
    assert "Art. 227 da Constituição Federal" in by_num["227"]
    assert '"Art. 15. Decorridos' in by_num["2046"]


def test_heading_stack_hierarchy() -> None:
    from overlay.ingest.parsers.federal.official_sources import (
        extract_articles_from_html,
    )

    # CDC-like hierarchy without LIVRO/PARTE: CAPÍTULO VI must pop CAPÍTULO I
    cdc_html = (
        "<html><body>"
        "<p>TÍTULO I</p>"
        "<p>CAPÍTULO I</p>"
        "<p>Art. 1º Disposição inicial.</p>"
        "<p>CAPÍTULO VI</p>"
        "<p>Disposições Gerais</p>"
        "<p>Art. 49. O consumidor pode desistir do contrato.</p>"
        "</body></html>"
    )
    _, cdc_arts = extract_articles_from_html(cdc_html)
    cdc_by_num = {a["number"]: a for a in cdc_arts}
    assert cdc_by_num["49"]["title_path"] == "TÍTULO I > CAPÍTULO VI > Disposições Gerais"

    # ECA-like LIVRO I > PARTE GERAL > TÍTULO I, followed by LIVRO II
    eca_html = (
        "<html><body>"
        "<p>LIVRO I</p>"
        "<p>PARTE GERAL</p>"
        "<p>TÍTULO I</p>"
        "<p>Art. 1º Esta Lei dispõe sobre a proteção integral.</p>"
        "<p>LIVRO II</p>"
        "<p>PARTE ESPECIAL</p>"
        "<p>Art. 86. A política de atendimento.</p>"
        "</body></html>"
    )
    _, eca_arts = extract_articles_from_html(eca_html)
    eca_by_num = {a["number"]: a for a in eca_arts}
    assert eca_by_num["1"]["title_path"] == "LIVRO I > PARTE GERAL > TÍTULO I"
    assert eca_by_num["86"]["title_path"] == "LIVRO II > PARTE ESPECIAL"

    # CC-like PARTE GERAL > LIVRO I > TÍTULO I
    cc_html = (
        "<html><body>"
        "<p>PARTE GERAL</p>"
        "<p>LIVRO I</p>"
        "<p>TÍTULO I</p>"
        "<p>Art. 1º Toda pessoa é capaz.</p>"
        "</body></html>"
    )
    _, cc_arts = extract_articles_from_html(cc_html)
    assert cc_arts[0]["title_path"] == "PARTE GERAL > LIVRO I > TÍTULO I"


def test_fetch_incomplete_read_and_cache_validation(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.parsers.federal import official_sources

    monkeypatch.setattr(official_sources.time, "sleep", lambda _s: None)

    # 1. IncompleteRead with >200 partial bytes must NOT be returned; must retry to completion
    attempts = {"count": 0}
    partial_bytes = b"<html><body>" + b"x" * 250
    full_xml = b"<?xml version='1.0'?><DetalheDocumento><documentos/></DetalheDocumento>"

    class _FakeResp:
        def __init__(self, payload: bytes, fail_incomplete: bool) -> None:
            self._payload = payload
            self._fail = fail_incomplete

        def __enter__(self) -> Self:
            return self

        def __exit__(self, *_args: object) -> None:
            return None

        def read(self) -> bytes:
            if self._fail:
                raise http.client.IncompleteRead(partial_bytes, expected=1000)
            return self._payload

    def _fake_urlopen(req: Any, timeout: int = 25) -> _FakeResp:
        attempts["count"] += 1
        if attempts["count"] == 1:
            return _FakeResp(b"", fail_incomplete=True)
        return _FakeResp(full_xml, fail_incomplete=False)

    monkeypatch.setattr(urllib.request, "urlopen", _fake_urlopen)
    data = official_sources._fetch_bytes_with_retry("https://example.org/test.xml")
    assert attempts["count"] == 2
    assert data == full_xml

    # 2. Corrupt XML / HTML cache files must be invalidated & re-fetched, and truncated responses rejected
    urn = "urn:lex:br:federal:lei:2002-01-10;10406"
    urn_key = hashlib.sha256(urn.encode("utf-8")).hexdigest()[:16]
    corrupt_xml = tmp_path / f"senado_urn_{urn_key}.xml"
    corrupt_xml.write_text("<DetalheDocumento><truncated", encoding="utf-8")

    monkeypatch.setattr(
        official_sources,
        "_fetch_bytes_with_retry",
        lambda _url, **_kw: full_xml,
    )
    fetched_xml = official_sources.fetch_senado_urn_xml(urn, cache_dir=tmp_path)
    assert fetched_xml == full_xml
    assert corrupt_xml.read_bytes() == full_xml

    corrupt_html = tmp_path / "senado_pub_123_456.html"
    corrupt_html.write_text("<html><body><p>Truncated", encoding="utf-8")
    monkeypatch.setattr(
        official_sources,
        "_fetch_bytes_with_retry",
        lambda _url, **_kw: b"<html><body><p>Truncated",
    )
    with pytest.raises(ValueError, match="Incomplete HTML"):
        official_sources.fetch_senado_publication_html("123", "456", cache_dir=tmp_path)


def test_tarball_cache_key_and_corrupt_archive(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.core.runner import IncompleteInventoryError
    from overlay.ingest.parsers.federal import legalize_br

    valid_tar = _make_tar_gz(
        tmp_path,
        {"br/000787952.md": ENACTED_MD_SAMPLE.read_text(encoding="utf-8")},
        name="src.tar.gz",
    )
    valid_bytes = valid_tar.read_bytes()

    class _FakeTarResp:
        def __init__(self, payload: bytes) -> None:
            self._bio = io.BytesIO(payload)

        def __enter__(self) -> Self:
            return self

        def __exit__(self, *_args: object) -> None:
            return None

        def read(self, n: int = -1) -> bytes:
            return self._bio.read(n)

    monkeypatch.setattr(
        urllib.request,
        "urlopen",
        lambda _req, timeout=120: _FakeTarResp(valid_bytes),
    )

    cache_dir = tmp_path / "cache"
    p1 = legalize_br.ensure_tarball("https://example.org/a.tar.gz", cache_dir=cache_dir)
    p2 = legalize_br.ensure_tarball("https://example.org/b.tar.gz", cache_dir=cache_dir)
    assert p1 != p2
    assert p1.name != "legalize-br-main.tar.gz"
    assert p1.exists() and p2.exists()

    # Truncated tarball must raise IncompleteInventoryError during iteration/counting
    truncated_tar = tmp_path / "truncated.tar.gz"
    truncated_tar.write_bytes(valid_bytes[: max(10, len(valid_bytes) // 2)])
    manifest = _load_manifest()
    with pytest.raises(IncompleteInventoryError):
        list(legalize_br.iter_tarball_records(truncated_tar, manifest))
    with pytest.raises(IncompleteInventoryError):
        legalize_br.collect_tarball_ids(truncated_tar, manifest)


def test_bill_filter_and_yaml_quoting_hardening(tmp_path: Path) -> None:
    from overlay.ingest.parsers.federal import legalize_br, parse

    manifest = _load_manifest()
    manifest["index_count_query"] = {**manifest["index_count_query"], "official_gap_fill": False}

    # Hyphenated PL, multi-word Projeto de Lei, PEC phrase, PLV, and CAMARA-* with non-empty rango
    assert legalize_br.is_bill_record({"rango": "PL-1234", "identificador": "999"}) is True
    assert legalize_br.is_bill_record({"rango": "Projeto de Lei", "identificador": "999"}) is True
    assert (
        legalize_br.is_bill_record(
            {"rango": "Proposta de Emenda à Constituição", "identificador": "999"}
        )
        is True
    )
    assert legalize_br.is_bill_record({"rango": "PLV", "identificador": "999"}) is True
    assert (
        legalize_br.is_bill_record({"rango": "Lei", "identificador": "CAMARA-2616963"}) is True
    )
    assert (
        legalize_br.is_bill_record({"rango": "Decreto-Lei", "identificador": "5452"}) is False
    )

    quoted_federal_md = (
        "---\n"
        'url: "https://raw.githubusercontent.com/danalec/legalize-br/main/br/000888.md"\n'
        'fetched_at: "2026-12-02T23:13:26Z"\n'
        "titulo: Lei nº 8.888, de 10 de maio de 1994\n"
        "identificador: 000888\n"
        "pais: br\n"
        "rango: Lei\n"
        "fecha_publicacion: 1994-05-10\n"
        "estado: vigente\n"
        "extra:\n"
        "  ementa: Norma com autoridade entre aspas.\n"
        "  lexml_urn: urn:lex:br:federal:lei:1994-05-10;8888\n"
        '  autoridade: "Federal"\n'
        "---\n"
    )
    camara_disguised_md = (
        "---\n"
        'url: "https://dadosabertos.camara.leg.br/api/v2/proposicoes/123"\n'
        'fetched_at: "2026-12-02T23:13:26Z"\n'
        "titulo: Projeto disfarçado\n"
        "identificador: CAMARA-123\n"
        "pais: br\n"
        "rango: Lei\n"
        "fecha_publicacion: 2024-01-01\n"
        "estado: vigente\n"
        "extra:\n"
        "  autoridade: Federal\n"
        "---\n"
    )
    tarball = _make_tar_gz(
        tmp_path,
        {
            "br/000888.md": quoted_federal_md,
            "br/CAMARA-123.md": camara_disguised_md,
        },
    )
    docs = list(parse(tarball, manifest))
    assert [d["id"] for d in docs] == ["urn:lex:br:federal:lei:1994-05-10;8888"]
    assert legalize_br.collect_tarball_ids(tarball, manifest) == {
        "urn:lex:br:federal:lei:1994-05-10;8888"
    }


def test_lgpd_art52_not_yet_in_force() -> None:
    from overlay.ingest.parsers.federal import official_sources, parse

    dl1 = _load_dated_lookup("DL-1")
    manifest = _load_manifest()
    validator = _load_doc_validator()

    docs = list(parse(LGPD_CAMARA_UPDATED, manifest))
    assert len(docs) == 1
    doc = docs[0]
    assert list(validator.iter_errors(doc)) == []
    assert doc["id"] == dl1["doc_id"]
    assert doc["jurisdiction"] == dl1["expected_jurisdiction"]
    assert doc["availability"] == "full_text"
    assert doc["consolidated"] is True

    capture_entry = _load_capture_entry(dl1["capture_file"])
    assert doc["capture"]["sha256"] == capture_entry["sha256"]

    resolved = official_sources.resolve_article_at(doc, dl1["article"], dl1["as_of"])
    assert resolved["status"] == dl1["expected_status"] == "not_yet_in_force"
    assert resolved["history"] == dl1["expected_history"] == "verified"
    assert resolved["evidence"] == dl1["expected_evidence"] == "commencement_clause"
    assert dl1["expected_text_contains"] in resolved["text"]

    # Non-52/53/54 LGPD articles MUST NOT inherit art. 52's 2021-08-01 date
    by_num = {a["number"]: a for a in doc["articles"]}
    for other_num in ("1", "51", "55-A", "65"):
        other = by_num[other_num]
        assert other.get("history") == "unavailable"
        assert "versions" not in other
        other_resolved = official_sources.resolve_article_at(doc, other_num, dl1["as_of"])
        assert other_resolved["status"] == "unknown"
        assert other_resolved["history"] == "unavailable"


def test_lgpd_art52_in_force() -> None:
    from overlay.ingest.parsers.federal import official_sources, parse

    dl2 = _load_dated_lookup("DL-2")
    manifest = _load_manifest()
    validator = _load_doc_validator()

    docs = list(parse(LGPD_CAMARA_UPDATED, manifest))
    assert len(docs) == 1
    doc = docs[0]
    assert list(validator.iter_errors(doc)) == []

    by_num = {a["number"]: a for a in doc["articles"]}
    art52 = by_num["52"]
    assert art52["history"] == "verified"
    assert any(
        v["effective_from"] == "2021-08-01"
        and v["effective_to"] is None
        and v["status"] == "in_force"
        and v["evidence"] == "commencement_clause"
        and "14.010" in (v["amended_by"] or "")
        for v in art52["versions"]
    )

    resolved = official_sources.resolve_article_at(doc, dl2["article"], dl2["as_of"])
    assert resolved["status"] == dl2["expected_status"] == "in_force"
    assert resolved["history"] == dl2["expected_history"] == "verified"
    assert resolved["evidence"] == dl2["expected_evidence"] == "commencement_clause"
    assert resolved["effective_from"] == "2021-08-01"
    assert resolved["effective_to"] is None
    assert dl2["expected_text_contains"] in resolved["text"]


def test_lgpd_missing_evidence_history_unavailable(tmp_path: Path) -> None:
    from overlay.ingest.parsers.federal import official_sources, parse

    dl7 = _load_dated_lookup("DL-7")
    manifest = _load_manifest()
    validator = _load_doc_validator()

    # 1. Partial republication capture (contains Art. 52 only, no Art. 65)
    rep_docs = list(parse(LGPD_REPUBLICACAO_PARCIAL, manifest))
    assert len(rep_docs) == 1
    rep_doc = rep_docs[0]
    assert list(validator.iter_errors(rep_doc)) == []
    assert rep_doc["id"] == dl7["doc_id"]
    assert rep_doc["publication_date"] == "2018-08-15"
    assert rep_doc["capture"]["sha256"] == _load_capture_entry(dl7["capture_file"])["sha256"]

    rep_resolved = official_sources.resolve_article_at(rep_doc, dl7["article"], dl7["as_of"])
    assert rep_resolved["status"] == dl7["expected_status"] == "unknown"
    assert rep_resolved["status"] != "not_yet_in_force"
    assert rep_resolved["history"] == dl7["expected_history"] == "unavailable"
    assert dl7["expected_text_contains"] in rep_resolved["text"]

    # 2. Updated HTML with Art. 65 stripped must also produce history="unavailable"
    updated_html = LGPD_CAMARA_UPDATED.read_text(encoding="utf-8")
    idx_65 = updated_html.find("65. Esta Lei entra em vigor")
    assert idx_65 != -1
    p_start = updated_html.rfind("<p", 0, idx_65)
    stripped_html = updated_html[:p_start] + "</body></html>"
    stripped_path = tmp_path / "lgpd_no_art65.html"
    stripped_path.write_text(stripped_html, encoding="utf-8")

    stripped_docs = list(parse(stripped_path, manifest))
    assert len(stripped_docs) == 1
    stripped_doc = stripped_docs[0]
    assert list(validator.iter_errors(stripped_doc)) == []
    stripped_resolved = official_sources.resolve_article_at(
        stripped_doc, dl7["article"], dl7["as_of"]
    )
    assert stripped_resolved["status"] == "unknown"
    assert stripped_resolved["history"] == "unavailable"


def test_buckets_accounting_and_incomplete_inventory(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.core.runner import run_ingest
    from overlay.ingest.parsers.federal import official_sources

    monkeypatch.setenv("JL_FIXED_NOW", "2026-12-02T00:00:00Z")

    def _block_network(*_args: object, **_kwargs: object) -> None:
        raise AssertionError("Live network access forbidden in offline tests")

    monkeypatch.setattr(urllib.request, "urlopen", _block_network)

    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    fail_urn = "urn:lex:br:federal:lei:1990-09-11;8078"
    lgpd_xml = _sample_senado_xml(
        doc_id="27457334",
        urn=lgpd_urn,
        tipo="LEI-n",
        numero="13709",
        data_assinatura="14/08/2018",
        norma_nome="Lei nº 13.709 de 14/08/2018",
        ementa="Lei Geral de Proteção de Dados Pessoais.",
        pub_tipo="PUB",
        id_binario="27457731",
    ).replace(
        "<idBinario>27457731</idBinario>",
        "<data>15/08/2018</data><idBinario>27457731</idBinario>",
    )
    lgpd_html_text = LGPD_CAMARA_UPDATED.read_text(encoding="utf-8")

    monkeypatch.setattr(
        official_sources,
        "fetch_senado_urn_xml",
        lambda urn, cache_dir=None: lgpd_xml.encode("utf-8") if urn == lgpd_urn else (_ for _ in ()).throw(OSError("offline")),
    )
    monkeypatch.setattr(
        official_sources,
        "fetch_camara_html",
        lambda _url, cache_dir=None: (lgpd_html_text, lgpd_html_text.encode("utf-8")),
    )

    enacted_1 = ENACTED_MD_SAMPLE.read_text(encoding="utf-8")
    enacted_2 = (
        enacted_1.replace("000787952", "000787953")
        .replace("95985", "95986")
        .replace("95.985", "95.986")
    )
    tarball = _make_tar_gz(
        tmp_path,
        {
            "br/000787952.md": enacted_1,
            "br/000787953.md": enacted_2,
        },
    )

    manifest = _load_manifest()
    manifest["url"] = f"file://{tarball}"
    manifest["index_count_query"]["hydrate_discovered"] = False  # exercise metadata-only discovery
    manifest["core_set"] = [lgpd_urn]
    manifest["invalid_ratio_threshold"] = 0.5
    manifest_path = tmp_path / "federal_am1.yaml"
    manifest_path.write_text(yaml.safe_dump(manifest, sort_keys=False), encoding="utf-8")

    store_dir = tmp_path / "store"
    exit_code, report = run_ingest(manifest_path=manifest_path, store_dir=store_dir)
    assert exit_code == 0
    assert report["inventory_count"] == 3
    assert report["full_text"] == 1
    assert report["metadata_only"] == 2
    assert report["failed"] == 0
    assert (
        report["full_text"] + report["metadata_only"] + report["failed"]
        == report["inventory_count"]
    )

    store_file = store_dir / "federal.jsonl"
    prior_bytes = store_file.read_bytes()
    stored = {json.loads(line)["id"]: json.loads(line) for line in store_file.read_text().splitlines() if line}
    assert stored[lgpd_urn]["availability"] == "full_text"
    assert stored[lgpd_urn]["consolidated"] is True
    assert stored[lgpd_urn]["publication_date"] == "2018-08-15"
    assert stored["urn:lex:br:federal:decreto:1988-04-28;95985"]["availability"] == "metadata_only"

    # Failing core_set fetch must be accounted in failed bucket
    manifest_with_fail = dict(manifest)
    manifest_with_fail["core_set"] = [lgpd_urn, fail_urn]
    manifest_fail_path = tmp_path / "federal_am1_fail.yaml"
    manifest_fail_path.write_text(yaml.safe_dump(manifest_with_fail, sort_keys=False), encoding="utf-8")
    exit_code_2, report_2 = run_ingest(manifest_path=manifest_fail_path, store_dir=tmp_path / "store2")
    assert exit_code_2 == 0
    assert report_2["inventory_count"] == 4
    assert report_2["full_text"] == 1
    assert report_2["metadata_only"] == 2
    assert report_2["failed"] == 1
    assert (
        report_2["full_text"] + report_2["metadata_only"] + report_2["failed"]
        == report_2["inventory_count"]
    )

    # Truncated tarball must fail and preserve previous store byte-identically
    raw_tar_bytes = tarball.read_bytes()
    tarball.write_bytes(raw_tar_bytes[: max(10, len(raw_tar_bytes) // 2)])
    exit_code_3, _report_3 = run_ingest(manifest_path=manifest_path, store_dir=store_dir)
    assert exit_code_3 != 0
    assert store_file.read_bytes() == prior_bytes


def test_decimal_section_not_split_and_ocr_uppercase_l() -> None:
    from overlay.ingest.parsers.federal.official_sources import (
        extract_articles_from_html,
    )

    html = (
        "<html><body>"
        "<p>Art. 1º Caput válido.</p>"
        "<p>Art. 1.20 ou Art. 1.2 não deve virar artigo.</p>"
        "<p>Art. 1.5 da norma interna trata de tema diverso.</p>"
        "<p>Art. 2º Segundo artigo.</p>"
        "<p>Art. 3º-A. Dispositivo inserido.</p>"
        "<p>Art. L98. Dispositivo com L maiúsculo de OCR.</p>"
        "<p>Art. 1.000. Artigo mil.</p>"
        "<p>Art. 10.000-B. Artigo dez mil B.</p>"
        "</body></html>"
    )
    _, articles = extract_articles_from_html(html)
    numbers = [art["number"] for art in articles]
    assert numbers == ["1", "2", "3-A", "198", "1000", "10000-B"]
    by_num = {art["number"]: art["text"] for art in articles}
    assert "Art. 1.20" in by_num["1"]
    assert "Art. 1.5 da norma" in by_num["1"]


def test_resolve_article_at_rejects_invalid_calendar_date() -> None:
    from overlay.ingest.parsers.federal.official_sources import resolve_article_at

    doc = {
        "id": "urn:lex:br:federal:lei:2018-08-14;13709",
        "articles": [
            {
                "number": "52",
                "text": "Art. 52. Texto.",
                "history": "verified",
                "versions": [
                    {
                        "text": "Art. 52. Texto.",
                        "effective_from": "2018-08-14",
                        "effective_to": "2021-07-31",
                        "status": "not_yet_in_force",
                        "amended_by": "Lei nº 14.010, de 10/6/2020",
                        "evidence": "commencement_clause",
                    }
                ],
            }
        ],
    }
    for bad_date in ("2021-02-30", "2021-13-01", "2021-04-31", "2021/08/01"):
        with pytest.raises(ValueError):
            resolve_article_at(doc, "52", bad_date)


def test_senado_whitespace_norma_nome_fallback() -> None:
    from overlay.ingest.parsers.federal.official_sources import parse_senado_document

    manifest = _load_manifest()
    validator = _load_doc_validator()
    xml = _sample_senado_xml(
        doc_id="999999",
        urn="urn:lex:br:federal:lei:2020-01-01;1",
        tipo="LEI-n",
        numero="1",
        data_assinatura="01/01/2020",
        norma_nome="   ",
        ementa="Ementa válida.",
    )
    doc = parse_senado_document({"senado_xml": xml}, manifest)
    assert doc["title"].strip() != ""
    assert list(validator.iter_errors(doc)) == []


def test_parse_inventory_validates_tarball_before_core_set_and_dedupes_core_set(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from overlay.ingest.core.runner import IncompleteInventoryError
    from overlay.ingest.parsers.federal import official_sources, parser

    valid_tar = _make_tar_gz(
        tmp_path,
        {"br/000787952.md": ENACTED_MD_SAMPLE.read_text(encoding="utf-8")},
        name="valid.tar.gz",
    )
    raw_bytes = valid_tar.read_bytes()
    corrupt_tar = tmp_path / "corrupt.tar.gz"
    corrupt_tar.write_bytes(raw_bytes[: max(10, len(raw_bytes) // 2)])

    fetch_calls: list[str] = []

    def _mock_fetch(urn: str, manifest: dict[str, Any], cache_dir: Path | None = None) -> dict[str, Any]:
        fetch_calls.append(urn)
        return {
            "id": urn,
            "source_id": "federal",
            "jurisdiction": "br.federal",
            "doc_type": "lei",
            "number": "13709",
            "date": "2018-08-14",
            "title": "LGPD",
            "text": "Art. 1º Teste.",
            "articles": [],
            "consolidated": True,
            "availability": "metadata_only",
            "status": "in_force",
            "licence": "Public Domain",
            "source_url": f"https://example.org/{urn}",
            "fetched_at": "2026-12-02T00:00:00Z",
            "capture": {
                "sha256": "0" * 64,
                "media_type": "text/html",
                "role": "act_record",
                "retrieved_at": "2026-12-02T00:00:00Z",
            },
            "schema_version": "1.1.0",
        }

    monkeypatch.setattr(official_sources, "fetch_and_parse_urn", _mock_fetch)

    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    manifest = _load_manifest()
    manifest["core_set"] = [lgpd_urn, lgpd_urn]

    with pytest.raises(IncompleteInventoryError):
        parser.parse_inventory(corrupt_tar, manifest)
    assert fetch_calls == []

    # Duplicate core_set URNs must be deduplicated so parse_inventory and count_inventory agree
    inv = parser.parse_inventory(valid_tar, manifest)
    cnt = parser.count_inventory(valid_tar, manifest)
    assert fetch_calls == [lgpd_urn, "urn:lex:br:federal:decreto:1988-04-28;95985"]
    assert inv.inventory_count == 2
    assert cnt == 2


def test_heading_preambulo_popped_and_camara_chrome_consolidation() -> None:
    from overlay.ingest.parsers.federal.official_sources import (
        extract_articles_from_html,
        parse_camara_html_document,
    )

    # 1. PREÂMBULO (rank 0) must be popped when TÍTULO I (rank >= 1) starts
    preambulo_html = (
        "<html><body>"
        "<p>PREÂMBULO</p>"
        "<p>Nós, representantes do povo brasileiro...</p>"
        "<p>TÍTULO I</p>"
        "<p>Art. 1º Princípio fundamental.</p>"
        "</body></html>"
    )
    _, pre_arts = extract_articles_from_html(preambulo_html)
    assert pre_arts[0]["title_path"] == "TÍTULO I"

    # 2. Portal-wrapped normaatualizada with "Veja também: Publicação Original" + "(Redação dada pela"
    portal_updated_html = (
        "<html><body>"
        "<div class='vejaTambem'>"
        "<p>Veja também:</p>"
        "<ul><li><a href='x-publicacaooriginal-pl.html'>Publicação Original</a></li></ul>"
        "</div>"
        "<h1>LEI Nº 14.000, DE 10 DE JANEIRO DE 2020</h1>"
        "<p>Art. 1º Texto atualizado. (Redação dada pela Lei nº 14.100, de 2/2/2021)</p>"
        "<p>Art. 10. Regra A.</p>"
        "<p>Art. 11. Regra B.</p>"
        "<p>Art. 20. Esta Lei entra em vigor:</p>"
        "<p>I - dia 15 de março de 2025, quanto aos arts. 10 e 11. (Incluído pela Lei nº 14.200, de 01/02/2024)</p>"
        "</body></html>"
    )
    manifest = _load_manifest()
    doc = parse_camara_html_document(
        portal_updated_html,
        manifest,
        source_url="https://www2.camara.leg.br/legin/fed/lei/2020/lei-14000-normaatualizada-pl.html",
    )
    assert doc["consolidated"] is True
    by_num = {a["number"]: a for a in doc["articles"]}
    assert by_num["10"]["history"] == "verified"
    assert by_num["11"]["history"] == "verified"

    # Partial republication capture must still emit consolidated=False
    rep_doc = parse_camara_html_document(
        LGPD_REPUBLICACAO_PARCIAL.read_bytes(),
        manifest,
        source_path=LGPD_REPUBLICACAO_PARCIAL,
    )
    assert rep_doc["consolidated"] is False
