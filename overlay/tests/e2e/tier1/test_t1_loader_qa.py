"""Tier 1 (happy-path) E2E tests for F8: Loader CorpusDoc Export & Python answer() QA API."""

from __future__ import annotations

import inspect
import json
import tomllib
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import (
    import_target,
    validate_corpus_doc,
    validate_normalized_doc,
)


def _seed_jsonl_store(store_dir: Path, source_id: str, docs: list[dict[str, Any]]) -> Path:
    store_dir.mkdir(parents=True, exist_ok=True)
    for doc in docs:
        validate_normalized_doc(doc)
    path = store_dir / f"{source_id}.jsonl"
    lines = [json.dumps(doc, ensure_ascii=False) for doc in docs]
    path.write_text("\n".join(lines) + ("\n" if lines else ""), encoding="utf-8")
    return path


def _call_export_corpus(loader_mod: Any, store_dir: Path, state_dir: Path) -> Any:
    export_fn = getattr(loader_mod, "export_corpus", None)
    if export_fn is None or not callable(export_fn):
        pytest.fail("overlay.loader missing callable export_corpus")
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
            pytest.fail(f"Unexpected quote entry format: {item!r}")
    return out


def _collect_scalar_strings(obj: Any) -> set[str]:
    found: set[str] = set()
    if isinstance(obj, str):
        found.add(obj)
    elif isinstance(obj, dict):
        for v in obj.values():
            found.update(_collect_scalar_strings(v))
    elif isinstance(obj, list):
        for v in obj:
            found.update(_collect_scalar_strings(v))
    return found


def test_t1_f8_config_defaults_and_upstream_pr_surface(overlay_root: Path) -> None:
    config_dir = overlay_root / "config"
    assert config_dir.is_dir(), f"Missing overlay config directory at {config_dir}"

    config_files = [
        p
        for p in sorted(config_dir.rglob("*"))
        if p.is_file() and p.suffix.lower() in {".yaml", ".yml", ".json", ".toml"}
    ]
    assert config_files, f"Expected at least one YAML/JSON/TOML config file under {config_dir}"

    parsed_configs: list[Any] = []
    for cfg_path in config_files:
        suffix = cfg_path.suffix.lower()
        raw = cfg_path.read_text(encoding="utf-8")
        if suffix in {".yaml", ".yml"}:
            parsed = yaml.safe_load(raw)
        elif suffix == ".json":
            parsed = json.loads(raw)
        else:
            parsed = tomllib.loads(raw)
        assert parsed is not None, f"Empty config file {cfg_path}"
        parsed_configs.append(parsed)

    scalar_values = set()
    for parsed in parsed_configs:
        scalar_values.update(_collect_scalar_strings(parsed))

    assert any(v in {"pt-BR", "pt"} for v in scalar_values), (
        f"Expected pt-BR / pt locale default in overlay/config/, got values: {sorted(scalar_values)}"
    )
    assert "BR" in scalar_values, (
        f"Expected 'BR' jurisdiction default in overlay/config/, got values: {sorted(scalar_values)}"
    )

    upstream_pr = overlay_root / "loader" / "UPSTREAM_PR.md"
    assert upstream_pr.is_file(), f"Missing {upstream_pr}"
    pr_text = upstream_pr.read_text(encoding="utf-8")
    assert pr_text.strip(), "UPSTREAM_PR.md must not be empty"
    assert "Lang::Pt" in pr_text or "pt-BR" in pr_text
    assert "BR" in pr_text
    assert "/api/overlay/answer" in pr_text


def test_t1_f8_export_corpus_writes_valid_corpus_docs(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    cdc_doc: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:1990-09-11;8078",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "8078",
        "date": "1990-09-11",
        "title": "Código de Defesa do Consumidor",
        "text": (
            "Art. 49. O consumidor pode desistir do contrato, no prazo de 7 dias a contar de "
            "sua assinatura ou do ato de recebimento do produto ou serviço."
        ),
        "articles": [
            {
                "number": "49",
                "title_path": "TÍTULO I > CAPÍTULO VI > Seção I",
                "text": (
                    "Art. 49. O consumidor pode desistir do contrato, no prazo de 7 dias a contar "
                    "de sua assinatura ou do ato de recebimento do produto ou serviço."
                ),
                "history": "verified",
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www.planalto.gov.br/ccivil_03/leis/l8078compilado.htm",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "federal", [cdc_doc])

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    corpus_dir = isolated_state_dir / "ingest" / "corpus"
    assert corpus_dir.is_dir(), f"Expected corpus directory at {corpus_dir}"
    exported_files = sorted(corpus_dir.glob("*.json"))
    assert len(exported_files) == 1, f"Expected 1 exported CorpusDoc, got {exported_files}"

    corpus_doc = json.loads(exported_files[0].read_text(encoding="utf-8"))
    validate_corpus_doc(corpus_doc)
    assert corpus_doc["text_uid"] == "urn:lex:br:federal:lei:1990-09-11;8078"
    assert corpus_doc["source"] == "federal"
    assert corpus_doc["jurisdiction"] == "BR"
    assert corpus_doc["language"] == "pt"
    assert corpus_doc["nature"] == "lei"
    assert corpus_doc["date_texte"] == "1990-09-11"
    assert corpus_doc["source_url"] == cdc_doc["source_url"]
    assert corpus_doc["source_asof"] == "2026-12-02"


def test_t1_f8_export_versions_roundtrip_and_corpus_invariants(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    lgpd_doc: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:2018-08-14;13709",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "13709",
        "date": "2018-08-14",
        "publication_date": "2018-08-15",
        "title": "Lei Geral de Proteção de Dados Pessoais (LGPD)",
        "text": (
            "Art. 1º Esta Lei dispõe sobre o tratamento de dados pessoais.\n"
            "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas."
        ),
        "articles": [
            {
                "number": "1",
                "title_path": "CAPÍTULO I",
                "text": "Art. 1º Esta Lei dispõe sobre o tratamento de dados pessoais.",
                "history": "unavailable",
            },
            {
                "number": "52",
                "title_path": "CAPÍTULO VIII > Seção I",
                "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                "history": "verified",
                "versions": [
                    {
                        "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                        "effective_from": "2018-08-15",
                        "effective_to": "2021-07-31",
                        "status": "not_yet_in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                    {
                        "text": "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas.",
                        "effective_from": "2021-08-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                ],
            },
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www2.camara.leg.br/legin/fed/lei/2018/lei-13709-14-agosto-2018-787077-normaatualizada-pl.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "federal", [lgpd_doc])
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    exported_files = sorted((isolated_state_dir / "ingest" / "corpus").glob("*.json"))
    assert len(exported_files) == 1
    corpus_doc = json.loads(exported_files[0].read_text(encoding="utf-8"))
    validate_corpus_doc(corpus_doc)

    by_num = {art["num"]: art for art in corpus_doc["articles"]}
    art1 = by_num["1"]
    assert art1.get("texte") == "Art. 1º Esta Lei dispõe sobre o tratamento de dados pessoais."
    assert art1.get("versions") is None

    art52 = by_num["52"]
    assert art52.get("texte") is None
    versions = art52["versions"]
    assert len(versions) == 2
    assert versions[0]["date_debut"] == "2018-08-15"
    assert versions[0]["date_fin"] == "2021-07-31"
    assert versions[0]["status"] == "not_yet_in_force"
    assert "sanções administrativas" in versions[0]["texte"]
    assert versions[1]["date_debut"] == "2021-08-01"
    assert versions[1]["date_fin"] is None
    assert versions[1]["status"] == "in_force"


def test_t1_f8_answer_basic_pt_br_schema_citations_and_disclaimer(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    art49_text = (
        "Art. 49. O consumidor pode desistir do contrato, no prazo de 7 dias a contar de sua "
        "assinatura ou do ato de recebimento do produto ou serviço, sempre que a contratação de "
        "fornecimento de produtos e serviços ocorrer fora do estabelecimento comercial, "
        "especialmente por telefone ou a domicílio."
    )
    cdc_doc: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:1990-09-11;8078",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "8078",
        "date": "1990-09-11",
        "title": "Código de Defesa do Consumidor (CDC)",
        "text": art49_text,
        "articles": [
            {
                "number": "49",
                "title_path": "TÍTULO I > CAPÍTULO VI",
                "text": art49_text,
                "history": "verified",
                "versions": [
                    {
                        "text": art49_text,
                        "effective_from": "1991-03-11",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": None,
                        "evidence": "publication",
                    }
                ],
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www.planalto.gov.br/ccivil_03/leis/l8078compilado.htm",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "federal", [cdc_doc])
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    res = loader.answer(
        "Posso devolver um produto comprado pela internet?",
        jurisdiction="br.federal",
    )
    assert isinstance(res, dict)
    for key in (
        "text",
        "citations",
        "citation_details",
        "quotes",
        "disclaimer_included",
        "refusal",
        "lang",
    ):
        assert key in res, f"Missing required answer() key: {key}"

    assert isinstance(res["text"], str) and res["text"].strip()
    assert res["disclaimer_included"] is True
    assert res["refusal"] is False
    assert res["lang"] in ("pt-BR", "pt")
    assert "urn:lex:br:federal:lei:1990-09-11;8078" in res["citations"]

    assert isinstance(res["citation_details"], list) and res["citation_details"]
    for detail in res["citation_details"]:
        for field in ("doc_id", "article", "effective_from", "effective_to", "status", "history"):
            assert field in detail, f"citation_details entry missing {field}: {detail}"

    quotes = _extract_quote_strings(res["quotes"])
    assert quotes, "Expected at least one verbatim quote from CDC Art. 49"
    joined_quotes = " ".join(quotes)
    assert "desistir do contrato" in joined_quotes or "7 dias" in joined_quotes
    assert any(
        marker in res["text"].lower()
        for marker in ("guia geral", "parecer", "fonte oficial", "informações gerais")
    )


def test_t1_f8_answer_as_of_selects_exact_version_and_fixed_now_default(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    v_2022 = "Art. 2º, I - multa no valor de R$ 897,50 (oitocentos e noventa e sete reais e cinquenta centavos)."
    v_2023 = "Art. 2º, I - multa no valor de R$ 1.000,00 (mil reais)."
    municipal_doc: dict[str, Any] = {
        "id": "urn:jl:sp_municipal:lei:2002-07-17;13392",
        "source_id": "sp_municipal",
        "jurisdiction": "br.sp.municipal.sao_paulo",
        "doc_type": "lei",
        "number": "13392",
        "date": "2002-07-17",
        "title": "Lei Municipal nº 13.392/2002",
        "text": v_2023,
        "articles": [
            {
                "number": "2, I",
                "text": v_2023,
                "history": "verified",
                "versions": [
                    {
                        "text": v_2022,
                        "effective_from": "2022-01-01",
                        "effective_to": "2022-12-31",
                        "status": "superseded",
                        "amended_by": "Lei nº 17.848/2022",
                        "evidence": "publisher_note",
                    },
                    {
                        "text": v_2023,
                        "effective_from": "2023-01-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei nº 17.854/2022",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://legislacao.prefeitura.sp.gov.br/leis/lei-13392-de-17-de-julho-de-2002/consolidado",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "sp_municipal", [municipal_doc])
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    res_2022 = loader.answer(
        "Qual o valor da multa do art. 2º, I da Lei 13.392/2002?",
        jurisdiction="br.sp.municipal.sao_paulo",
        as_of="2022-12-31",
    )
    quotes_2022 = " ".join(_extract_quote_strings(res_2022["quotes"]))
    assert "R$ 897,50" in quotes_2022
    assert "R$ 1.000,00" not in quotes_2022
    assert res_2022["citation_details"][0]["status"] == "superseded"
    assert res_2022["citation_details"][0]["effective_from"] == "2022-01-01"
    assert res_2022["citation_details"][0]["effective_to"] == "2022-12-31"

    for as_of_arg in ("2023-01-01", None):
        res_curr = loader.answer(
            "Qual o valor da multa do art. 2º, I da Lei 13.392/2002?",
            jurisdiction="br.sp.municipal.sao_paulo",
            as_of=as_of_arg,
        )
        quotes_curr = " ".join(_extract_quote_strings(res_curr["quotes"]))
        assert "R$ 1.000,00" in quotes_curr
        assert "R$ 897,50" not in quotes_curr
        assert res_curr["citation_details"][0]["status"] == "in_force"
        assert res_curr["citation_details"][0]["effective_from"] == "2023-01-01"
        assert res_curr["citation_details"][0]["effective_to"] is None


def test_t1_f8_answer_advice_seeking_triggers_refusal_and_referrals(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    cdc_doc: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:1990-09-11;8078",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "8078",
        "date": "1990-09-11",
        "title": "Código de Defesa do Consumidor",
        "text": "Art. 49. O consumidor pode desistir do contrato no prazo de 7 dias.",
        "articles": [
            {
                "number": "49",
                "text": "Art. 49. O consumidor pode desistir do contrato no prazo de 7 dias.",
                "history": "verified",
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www.planalto.gov.br/ccivil_03/leis/l8078compilado.htm",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "federal", [cdc_doc])
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    res = loader.answer("Devo processar a empresa agora e o que escrever na petição inicial?")
    assert res["refusal"] is True
    assert res["disclaimer_included"] is True
    assert "Defensoria Pública" in res["text"]
    assert "OAB" in res["text"]
    assert "PROCON-SP" in res["text"]
