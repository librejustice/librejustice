"""Tier 2 (boundary & invalid-input) E2E tests for F8: Loader CorpusDoc Export & answer() QA."""

from __future__ import annotations

import inspect
import json
from pathlib import Path
from typing import Any

import pytest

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


def _call_answer(
    loader_mod: Any,
    question: str,
    *,
    jurisdiction: str | None = None,
    as_of: str | None = None,
    store_dir: Path | None = None,
    state_dir: Path | None = None,
) -> dict[str, Any]:
    answer_fn = getattr(loader_mod, "answer", None)
    if answer_fn is None or not callable(answer_fn):
        pytest.fail("overlay.loader missing callable answer")
    sig = inspect.signature(answer_fn)
    kwargs: dict[str, Any] = {"jurisdiction": jurisdiction, "as_of": as_of}
    if store_dir is not None and "store_dir" in sig.parameters:
        kwargs["store_dir"] = store_dir
    if state_dir is not None and "state_dir" in sig.parameters:
        kwargs["state_dir"] = state_dir
    return answer_fn(question, **kwargs)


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


def test_t2_f8_metadata_only_excluded_from_export_and_answer(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    meta_uid = "urn:lex:br:federal:decreto:1988-04-28;95985"
    meta_doc: dict[str, Any] = {
        "id": meta_uid,
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "decreto",
        "number": "95985",
        "date": "1988-04-28",
        "title": "Decreto ZEBRA_METADATA_ONLY de 1988",
        "text": "Ementa ZEBRA_METADATA_ONLY apenas informativa.",
        "articles": [{"number": "1", "text": "ZEBRA_METADATA_ONLY"}],
        "consolidated": False,
        "availability": "metadata_only",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://example.org/decreto-95985",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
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
    _seed_jsonl_store(isolated_store_dir, "federal", [meta_doc, cdc_doc])
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    exported_files = sorted((isolated_state_dir / "ingest" / "corpus").glob("*.json"))
    assert len(exported_files) == 1
    for path in exported_files:
        raw_text = path.read_text(encoding="utf-8")
        corpus_doc = json.loads(raw_text)
        validate_corpus_doc(corpus_doc)
        assert corpus_doc["text_uid"] != meta_uid
        assert "ZEBRA_METADATA_ONLY" not in raw_text

    res = _call_answer(
        loader,
        "O que dispõe ZEBRA_METADATA_ONLY?",
        jurisdiction="br.federal",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    assert meta_uid not in res["citations"]
    assert "ZEBRA_METADATA_ONLY" not in " ".join(_extract_quote_strings(res["quotes"]))


def test_t2_f8_answer_not_yet_in_force_vs_history_unavailable_distinct(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    loader = import_target("overlay.loader")
    art52_text = (
        "Art. 52. Os agentes de tratamento de dados ficam sujeitos às sanções administrativas "
        "previstas nesta Lei."
    )

    # (a) Verified future commencement (not_yet_in_force on 2021-07-31)
    store_a = tmp_path / "store_a"
    state_a = tmp_path / "state_a"
    store_a.mkdir()
    state_a.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_a))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(state_a))

    doc_verified: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:2018-08-14;13709",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "13709",
        "date": "2018-08-14",
        "title": "Lei Geral de Proteção de Dados Pessoais",
        "text": art52_text,
        "articles": [
            {
                "number": "52",
                "text": art52_text,
                "history": "verified",
                "versions": [
                    {
                        "text": art52_text,
                        "effective_from": "2018-08-15",
                        "effective_to": "2021-07-31",
                        "status": "not_yet_in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                    {
                        "text": art52_text,
                        "effective_from": "2021-08-01",
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": "Lei nº 14.010/2020",
                        "evidence": "commencement_clause",
                    },
                ],
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www2.camara.leg.br/legin/fed/lei/2018/lei-13709.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(store_a, "federal", [doc_verified])
    _call_export_corpus(loader, store_a, state_a)
    res_a = _call_answer(
        loader,
        "As sanções administrativas do art. 52 da LGPD já valiam em 31/07/2021?",
        jurisdiction="br.federal",
        as_of="2021-07-31",
        store_dir=store_a,
        state_dir=state_a,
    )
    assert res_a["citation_details"]
    assert res_a["citation_details"][0]["status"] == "not_yet_in_force"
    assert res_a["citation_details"][0]["history"] == "verified"
    assert "ainda não" in res_a["text"].lower() or "não entrou em vigor" in res_a["text"].lower()

    # (b) Partial republication without Art. 65 commencement evidence (history: unavailable -> unknown)
    store_b = tmp_path / "store_b"
    state_b = tmp_path / "state_b"
    store_b.mkdir()
    state_b.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_b))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(state_b))

    doc_unavailable: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:2018-08-14;13709",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "13709",
        "date": "2018-08-14",
        "title": "Lei Geral de Proteção de Dados Pessoais (Republicação Parcial)",
        "text": art52_text,
        "articles": [
            {
                "number": "52",
                "text": art52_text,
                "history": "unavailable",
            }
        ],
        "consolidated": False,
        "availability": "full_text",
        "status": "unknown",
        "licence": "Public Domain",
        "source_url": "https://example.org/lgpd-republicacao-parcial.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(store_b, "federal", [doc_unavailable])
    _call_export_corpus(loader, store_b, state_b)
    res_b = _call_answer(
        loader,
        "As sanções administrativas do art. 52 da LGPD já valiam em 31/07/2021?",
        jurisdiction="br.federal",
        as_of="2021-07-31",
        store_dir=store_b,
        state_dir=state_b,
    )
    assert res_b["citation_details"]
    detail_b = res_b["citation_details"][0]
    assert detail_b["status"] == "unknown"
    assert detail_b["history"] == "unavailable"
    assert detail_b["status"] not in ("not_yet_in_force", "in_force")
    assert "histórico" in res_b["text"].lower()


def test_t2_f8_answer_revoked_norm_not_presented_as_current(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    icvm400_text = (
        "Art. 1º Esta Instrução regula as ofertas públicas de distribuição de valores mobiliários."
    )
    icvm400_doc: dict[str, Any] = {
        "id": "urn:jl:cvm:instrucao:2003-12-29;400",
        "source_id": "cvm",
        "jurisdiction": "br.federal.cvm",
        "doc_type": "instrucao",
        "number": "400",
        "date": "2003-12-29",
        "title": "Instrução CVM nº 400, de 29 de dezembro de 2003 (Revogada)",
        "text": icvm400_text,
        "articles": [
            {
                "number": "1",
                "text": icvm400_text,
                "history": "verified",
                "versions": [
                    {
                        "text": icvm400_text,
                        "effective_from": "2003-12-29",
                        "effective_to": "2023-01-01",
                        "status": "revoked",
                        "amended_by": "Resolução CVM nº 160/2022",
                        "evidence": "commencement_clause",
                    }
                ],
            }
        ],
        "consolidated": True,
        "availability": "full_text",
        "status": "revoked",
        "licence": "Public Domain",
        "source_url": "https://conteudo.cvm.gov.br/legislacao/instrucoes/inst400.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "cvm", [icvm400_doc])
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    res = _call_answer(
        loader,
        "O que regula a Instrução CVM 400?",
        jurisdiction="br.federal.cvm",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    assert res["disclaimer_included"] is True
    assert res["citation_details"]
    assert res["citation_details"][0]["status"] == "revoked"
    lower_text = res["text"].lower()
    assert "revogad" in lower_text
    assert "está em vigor hoje" not in lower_text


def test_t2_f8_answer_rejects_invalid_as_of_jurisdiction_and_empty_question(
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
        "articles": [{"number": "49", "text": "Art. 49. Desistência em 7 dias."}],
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

    for bad_as_of in ("2021/07/31", "2021-02-30", "invalid"):
        with pytest.raises(ValueError):
            _call_answer(
                loader,
                "Qual o prazo de devolução?",
                jurisdiction="br.federal",
                as_of=bad_as_of,
                store_dir=isolated_store_dir,
                state_dir=isolated_state_dir,
            )

    for bad_jurisdiction in ("br.rj.estadual", "fr", ""):
        with pytest.raises(ValueError):
            _call_answer(
                loader,
                "Qual o prazo de devolução?",
                jurisdiction=bad_jurisdiction,
                store_dir=isolated_store_dir,
                state_dir=isolated_state_dir,
            )

    for empty_q in ("", "   "):
        with pytest.raises(ValueError):
            _call_answer(
                loader,
                empty_q,
                jurisdiction="br.federal",
                store_dir=isolated_store_dir,
                state_dir=isolated_state_dir,
            )


def test_t2_f8_export_rejects_invalid_store_and_never_emits_null_non_optional_rust_fields(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    loader = import_target("overlay.loader")

    # 1. Empty store -> clean 0-file export
    empty_store = tmp_path / "empty_store"
    empty_state = tmp_path / "empty_state"
    empty_store.mkdir()
    empty_state.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(empty_store))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(empty_state))
    _call_export_corpus(loader, empty_store, empty_state)
    empty_corpus = empty_state / "ingest" / "corpus"
    assert list(empty_corpus.glob("*.json")) == [] if empty_corpus.exists() else True

    # 2. Valid store -> non-Option serde(default) fields must never be explicit JSON null
    valid_store = tmp_path / "valid_store"
    valid_state = tmp_path / "valid_state"
    valid_store.mkdir()
    valid_state.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(valid_store))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(valid_state))
    valid_doc: dict[str, Any] = {
        "id": "urn:lex:br:federal:lei:1990-09-11;8078",
        "source_id": "federal",
        "jurisdiction": "br.federal",
        "doc_type": "lei",
        "number": "8078",
        "date": "1990-09-11",
        "title": "Código de Defesa do Consumidor",
        "text": "Art. 1º Normas de proteção do consumidor.",
        "articles": [{"number": "1", "text": "Art. 1º Normas de proteção do consumidor."}],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www.planalto.gov.br/ccivil_03/leis/l8078compilado.htm",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(valid_store, "federal", [valid_doc])
    _call_export_corpus(loader, valid_store, valid_state)
    valid_files = sorted((valid_state / "ingest" / "corpus").glob("*.json"))
    assert len(valid_files) == 1
    exported = json.loads(valid_files[0].read_text(encoding="utf-8"))
    validate_corpus_doc(exported)
    for non_opt_field in ("translation", "detect_abrogation", "num_prefix_agnostic", "links"):
        if non_opt_field in exported:
            assert exported[non_opt_field] is not None, (
                f"Rust non-Option #[serde(default)] field {non_opt_field!r} must never be JSON null"
            )

    # 3. Corrupt JSONL -> fails cleanly without emitting CorpusDoc files
    corrupt_store = tmp_path / "corrupt_store"
    corrupt_state = tmp_path / "corrupt_state"
    corrupt_store.mkdir()
    corrupt_state.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(corrupt_store))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(corrupt_state))
    (corrupt_store / "federal.jsonl").write_text("{not valid json\n", encoding="utf-8")
    with pytest.raises(Exception):
        _call_export_corpus(loader, corrupt_store, corrupt_state)
    corrupt_corpus = corrupt_state / "ingest" / "corpus"
    assert list(corrupt_corpus.glob("*.json")) == [] if corrupt_corpus.exists() else True

    # 4. Invalid multi-open-start versions (>1 effective_from=None) -> fails cleanly
    invalid_ver_store = tmp_path / "invalid_ver_store"
    invalid_ver_state = tmp_path / "invalid_ver_state"
    invalid_ver_store.mkdir()
    invalid_ver_state.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(invalid_ver_store))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(invalid_ver_state))
    bad_versions_doc = {
        **valid_doc,
        "articles": [
            {
                "number": "1",
                "text": "Art. 1º",
                "versions": [
                    {
                        "text": "v1",
                        "effective_from": None,
                        "effective_to": "2020-01-01",
                        "status": "superseded",
                        "amended_by": None,
                        "evidence": "publication",
                    },
                    {
                        "text": "v2",
                        "effective_from": None,
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": None,
                        "evidence": "publication",
                    },
                ],
            }
        ],
    }
    (invalid_ver_store / "federal.jsonl").write_text(
        json.dumps(bad_versions_doc) + "\n", encoding="utf-8"
    )
    with pytest.raises(Exception):
        _call_export_corpus(loader, invalid_ver_store, invalid_ver_state)
    bad_corpus = invalid_ver_state / "ingest" / "corpus"
    assert list(bad_corpus.glob("*.json")) == [] if bad_corpus.exists() else True


def test_t2_f8_export_sanitized_filenames_and_idempotency(
    isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    loader = import_target("overlay.loader")
    doc_sp_est: dict[str, Any] = {
        "id": "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863",
        "source_id": "sp_estadual",
        "jurisdiction": "br.sp.estadual",
        "doc_type": "lei.complementar",
        "number": "863",
        "date": "1999-12-29",
        "title": "Lei Complementar SP nº 863/1999",
        "text": "Art. 6º Redação vigente.",
        "articles": [{"number": "6", "text": "Art. 6º Redação vigente."}],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://www.al.sp.gov.br/repositorio/legislacao/lei.complementar/1999/lei.complementar-863-29.12.1999.html",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    doc_sp_mun: dict[str, Any] = {
        "id": "urn:jl:sp_municipal:lei:2002-07-17;13392",
        "source_id": "sp_municipal",
        "jurisdiction": "br.sp.municipal.sao_paulo",
        "doc_type": "lei",
        "number": "13392",
        "date": "2002-07-17",
        "title": "Lei Municipal SP nº 13.392/2002",
        "text": "Art. 2º Multa administrativa.",
        "articles": [{"number": "2", "text": "Art. 2º Multa administrativa."}],
        "consolidated": True,
        "availability": "full_text",
        "status": "in_force",
        "licence": "Public Domain",
        "source_url": "https://legislacao.prefeitura.sp.gov.br/leis/lei-13392-de-17-de-julho-de-2002/consolidado",
        "fetched_at": "2026-12-02T00:00:00Z",
        "schema_version": "1.1.0",
    }
    _seed_jsonl_store(isolated_store_dir, "sp_estadual", [doc_sp_est])
    _seed_jsonl_store(isolated_store_dir, "sp_municipal", [doc_sp_mun])

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    corpus_dir = isolated_state_dir / "ingest" / "corpus"
    first_files = sorted(p.name for p in corpus_dir.rglob("*") if p.is_file())
    assert len(first_files) == 2

    # Ensure flat directory under ingest/corpus/ (no subdirectories, no unsafe separators)
    assert [p.parent for p in corpus_dir.rglob("*") if p.is_file()] == [corpus_dir, corpus_dir]
    for fname in first_files:
        assert fname.endswith(".json")
        assert not any(bad in fname for bad in (":", ";", "/", "\\", ".."))

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    second_files = sorted(p.name for p in corpus_dir.rglob("*") if p.is_file())
    assert second_files == first_files

    seen_uids: set[str] = set()
    for fname in second_files:
        doc = json.loads((corpus_dir / fname).read_text(encoding="utf-8"))
        validate_corpus_doc(doc)
        seen_uids.add(doc["text_uid"])
    assert seen_uids == {doc_sp_est["id"], doc_sp_mun["id"]}
