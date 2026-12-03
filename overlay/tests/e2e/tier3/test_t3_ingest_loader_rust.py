"""Tier 3 (cross-feature pairwise) E2E tests: Ingest (F2–F6) × Loader (F8) × Rust Core Hooks (F11)."""

from __future__ import annotations

import inspect
import json
import re
import tomllib
from pathlib import Path
from typing import Any

import pytest
import yaml

from overlay.tests.e2e.harness import (
    import_target,
    make_tar_gz,
    raw_fixture_path,
    run_overlay_cli,
    validate_corpus_doc,
    write_manifest_yaml,
)


def _load_manifest(repo_root: Path, source_id: str) -> dict[str, Any]:
    path = repo_root / "overlay" / "manifests" / f"{source_id}.yaml"
    assert path.is_file(), f"Missing manifest: {path}"
    return yaml.safe_load(path.read_text(encoding="utf-8"))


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


def _collect_scalars(obj: Any) -> set[str]:
    vals: set[str] = set()
    if isinstance(obj, str):
        vals.add(obj)
    elif isinstance(obj, dict):
        for v in obj.values():
            vals.update(_collect_scalars(v))
    elif isinstance(obj, list):
        for v in obj:
            vals.update(_collect_scalars(v))
    return vals


def test_t3_f2_f3_f8_f11_federal_ingest_export_corpus_and_metadata_exclusion(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    """T3-11: F2 × F3 × F8 × F11 (Pending M4) — Federal ingest -> export_corpus produces valid CorpusDoc and excludes metadata_only."""
    loader = import_target("overlay.loader")

    enacted_md = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(
        encoding="utf-8"
    )
    tarball = make_tar_gz(tmp_path, {"legalize-br-main/br/000787952.md": enacted_md})
    fed_base = _load_manifest(repo_root, "federal")

    m_tar = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{tarball}",
            "core_set": ["urn:lex:br:federal:decreto:1988-04-28;95985"],
            "index_count_query": {
                **fed_base["index_count_query"],
                "official_gap_fill": False,
                "expected_count": 1,
            },
        },
        filename="fed_meta.yaml",
    )
    assert (
        run_overlay_cli(
            ["--manifest", str(m_tar), "--store-dir", str(isolated_store_dir)]
        ).returncode
        == 0
    )

    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    m_lgpd = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{tarball}",
            "core_set": [lgpd_urn],
            "index_count_query": {
                **fed_base["index_count_query"],
                "official_gap_fill": False,
                "expected_count": 1,
            },
        },
        filename="fed_lgpd.yaml",
    )
    assert (
        run_overlay_cli(
            [
                "--manifest",
                str(m_lgpd),
                "--store-dir",
                str(isolated_store_dir),
                "--raw-input",
                str(raw_fixture_path("federal/lgpd_camara_updated.html")),
            ]
        ).returncode
        == 0
    )

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)

    corpus_dir = isolated_state_dir / "ingest" / "corpus"
    assert corpus_dir.is_dir()
    exported_files = sorted(corpus_dir.glob("*.json"))
    assert len(exported_files) == 1, (
        f"Expected only LGPD full_text exported (metadata_only excluded), got {exported_files}"
    )

    corpus_doc = json.loads(exported_files[0].read_text(encoding="utf-8"))
    validate_corpus_doc(corpus_doc)
    assert corpus_doc["text_uid"] == lgpd_urn
    assert corpus_doc["jurisdiction"] == "BR"
    assert corpus_doc["language"] == "pt"

    art52 = next(a for a in corpus_doc["articles"] if a["num"] == "52")
    assert art52.get("texte") is None
    versions = art52["versions"]
    assert len(versions) >= 2
    for ver in versions:
        assert {"date_debut", "date_fin", "status", "texte"} <= set(ver.keys())
    assert any(
        v["status"] == "not_yet_in_force" and v["date_fin"] == "2021-07-31"
        for v in versions
    )
    assert any(
        v["status"] == "in_force" and v["date_debut"] == "2021-08-01" and v["date_fin"] is None
        for v in versions
    )


def test_t3_f2_f4_f8_f11_sp_estadual_lc863_export_and_as_of_answer(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    """T3-12: F2 × F4 × F8 × F11 (Pending M4) — LC 863/1999 ingest -> export_corpus -> answer(as_of) splits DL-3 vs DL-4."""
    loader = import_target("overlay.loader")
    sp_est_base = _load_manifest(repo_root, "sp_estadual")
    lc863_path = raw_fixture_path("sp_estadual/lc863_1999_versioned.html")
    lc863_urn = "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"

    m_path = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{lc863_path}",
            "core_set": [lc863_urn],
            "index_count_query": {**sp_est_base["index_count_query"], "expected_count": 1},
        },
        filename="sp_est_lc863.yaml",
    )
    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, proc.stderr

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    exported = list((isolated_state_dir / "ingest" / "corpus").glob("*.json"))
    assert len(exported) == 1
    validate_corpus_doc(json.loads(exported[0].read_text(encoding="utf-8")))

    res_pre = _call_answer(
        loader,
        "O que diz o art. 6º da LC 863/1999?",
        jurisdiction="br.sp.estadual",
        as_of="2003-07-26",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    assert res_pre["disclaimer_included"] is True
    assert lc863_urn in res_pre["citations"]
    assert res_pre["citation_details"][0]["status"] == "superseded"
    quotes_pre = " ".join(_extract_quote_strings(res_pre["quotes"]))
    assert "Parágrafo único" not in quotes_pre

    res_eff = _call_answer(
        loader,
        "O que diz o art. 6º da LC 863/1999?",
        jurisdiction="br.sp.estadual",
        as_of="2003-07-27",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    assert res_eff["disclaimer_included"] is True
    assert lc863_urn in res_eff["citations"]
    assert res_eff["citation_details"][0]["status"] == "in_force"
    assert res_eff["citation_details"][0]["effective_from"] == "2003-07-27"
    quotes_eff = " ".join(_extract_quote_strings(res_eff["quotes"]))
    assert "Parágrafo único" in quotes_eff


def test_t3_f2_f5_f8_f11_sp_municipal_lei13392_export_and_inciso_as_of(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    """T3-13: F2 × F5 × F8 × F11 (Pending M4) — Lei 13.392/2002 ingest -> export -> answer(as_of) splits R$ 897,50 vs R$ 1.000,00."""
    loader = import_target("overlay.loader")
    sp_mun_base = _load_manifest(repo_root, "sp_municipal")
    lei_path = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    lei_urn = "urn:jl:sp_municipal:lei:2002-07-17;13392"

    m_path = write_manifest_yaml(
        tmp_path,
        {
            **sp_mun_base,
            "url": f"file://{lei_path}",
            "core_set": [lei_urn],
            "index_count_query": {**sp_mun_base["index_count_query"], "expected_count": 1},
        },
        filename="sp_mun_13392.yaml",
    )
    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, proc.stderr

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    exported = list((isolated_state_dir / "ingest" / "corpus").glob("*.json"))
    assert len(exported) == 1
    corpus_doc = json.loads(exported[0].read_text(encoding="utf-8"))
    validate_corpus_doc(corpus_doc)

    art2_i = next(a for a in corpus_doc["articles"] if a["num"] == "2, I")
    v_2023 = next(v for v in art2_i["versions"] if v.get("date_debut") == "2023-01-01")
    assert "Redação dada" not in v_2023["texte"]
    assert "R$ 1.000,00" in v_2023["texte"]

    res_2022 = _call_answer(
        loader,
        "Qual é o valor da multa do art. 2º, inciso I da Lei Municipal 13.392/2002?",
        jurisdiction="br.sp.municipal.sao_paulo",
        as_of="2022-12-31",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    quotes_2022 = " ".join(_extract_quote_strings(res_2022["quotes"]))
    assert "R$ 897,50" in quotes_2022
    assert "R$ 1.000,00" not in quotes_2022
    assert res_2022["citation_details"][0]["status"] == "superseded"

    res_2023 = _call_answer(
        loader,
        "Qual é o valor da multa do art. 2º, inciso I da Lei Municipal 13.392/2002?",
        jurisdiction="br.sp.municipal.sao_paulo",
        as_of="2023-01-01",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    quotes_2023 = " ".join(_extract_quote_strings(res_2023["quotes"]))
    assert "R$ 1.000,00" in quotes_2023
    assert "R$ 897,50" not in quotes_2023
    assert res_2023["citation_details"][0]["status"] == "in_force"


def test_t3_f2_f6_f8_cvm_revoked_vs_active_and_history_unavailable(
    repo_root: Path, tmp_path: Path, isolated_store_dir: Path, isolated_state_dir: Path
) -> None:
    """T3-14: F2 × F6 × F8 (Pending M4) — CVM ingest -> export -> answer keeps ICVM 400 revoked and RCVM 160 history:unavailable."""
    loader = import_target("overlay.loader")
    locales = import_target("overlay.locales")
    jl = locales.load_jl("pt-BR")

    cvm_base = _load_manifest(repo_root, "cvm")
    cvm_path = raw_fixture_path("cvm/sample.json")
    m_path = write_manifest_yaml(
        tmp_path,
        {
            **cvm_base,
            "url": f"file://{cvm_path}",
            "core_set": [
                "urn:jl:cvm:resolucao:2022-07-13;160",
                "urn:jl:cvm:resolucao:2022-12-23;175",
                "urn:jl:cvm:instrucao:2003-12-29;400",
            ],
            "index_count_query": {**cvm_base["index_count_query"], "expected_count": 3},
        },
        filename="cvm_loader.yaml",
    )
    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, proc.stderr

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    exported = sorted((isolated_state_dir / "ingest" / "corpus").glob("*.json"))
    assert len(exported) == 3
    for p in exported:
        validate_corpus_doc(json.loads(p.read_text(encoding="utf-8")))

    res_icvm400 = _call_answer(
        loader,
        "O que regula a Instrução CVM 400?",
        jurisdiction="br.federal.cvm",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    assert res_icvm400["disclaimer_included"] is True
    assert any(d["status"] == "revoked" for d in res_icvm400["citation_details"])
    assert "revogad" in res_icvm400["text"].lower()

    res_rcvm160 = _call_answer(
        loader,
        "O que regula a Resolução CVM 160?",
        jurisdiction="br.federal.cvm",
        store_dir=isolated_store_dir,
        state_dir=isolated_state_dir,
    )
    assert res_rcvm160["disclaimer_included"] is True
    assert "urn:jl:cvm:resolucao:2022-07-13;160" in res_rcvm160["citations"]
    assert any(d["history"] == "unavailable" for d in res_rcvm160["citation_details"])
    assert (
        jl["temporal"]["history_unavailable"] in res_rcvm160["text"]
        or "histórico" in res_rcvm160["text"].lower()
    )


def test_t3_f7_f8_answer_consumes_jl_disclaimer_referrals_and_temporal_strings(
    repo_root: Path,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """T3-15: F7 × F8 (Pending M4) — loader.answer consumes jl.disclaimer, jl.referral, and jl.temporal strings accurately."""
    loader = import_target("overlay.loader")
    locales = import_target("overlay.locales")
    jl = locales.load_jl("pt-BR")

    fed_base = _load_manifest(repo_root, "federal")
    enacted_md = raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(
        encoding="utf-8"
    )
    fed_tar = make_tar_gz(tmp_path, {"legalize-br-main/br/000787952.md": enacted_md})

    # Store A: CDC + LGPD updated (DL-1)
    store_a = tmp_path / "store_a"
    state_a = tmp_path / "state_a"
    store_a.mkdir()
    state_a.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_a))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(state_a))

    m_cdc = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": ["urn:lex:br:federal:lei:1990-09-11;8078"],
            "index_count_query": {
                **fed_base["index_count_query"],
                "official_gap_fill": False,
                "expected_count": 1,
            },
        },
        filename="m_cdc.yaml",
    )
    assert (
        run_overlay_cli(
            [
                "--manifest",
                str(m_cdc),
                "--store-dir",
                str(store_a),
                "--raw-input",
                str(raw_fixture_path("federal/sample.json")),
            ]
        ).returncode
        == 0
    )

    m_lgpd = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": ["urn:lex:br:federal:lei:2018-08-14;13709"],
            "index_count_query": {
                **fed_base["index_count_query"],
                "official_gap_fill": False,
                "expected_count": 1,
            },
        },
        filename="m_lgpd.yaml",
    )
    assert (
        run_overlay_cli(
            [
                "--manifest",
                str(m_lgpd),
                "--store-dir",
                str(store_a),
                "--raw-input",
                str(raw_fixture_path("federal/lgpd_camara_updated.html")),
            ]
        ).returncode
        == 0
    )
    _call_export_corpus(loader, store_a, state_a)

    # (a) Informational CDC query
    res_cdc = _call_answer(
        loader,
        "Posso devolver um produto comprado pela internet?",
        jurisdiction="br.federal",
        store_dir=store_a,
        state_dir=state_a,
    )
    assert res_cdc["disclaimer_included"] is True
    assert res_cdc["refusal"] is False
    assert (
        jl["disclaimer"]["short"] in res_cdc["text"]
        or jl["disclaimer"]["full"] in res_cdc["text"]
        or "guia geral" in res_cdc["text"].lower()
    )

    # (b) Advice-seeking query -> refusal + all 3 referral institutions
    res_adv = _call_answer(
        loader,
        "Devo processar a loja e quanto vou ganhar?",
        jurisdiction="br.federal",
        store_dir=store_a,
        state_dir=state_a,
    )
    assert res_adv["disclaimer_included"] is True
    assert res_adv["refusal"] is True
    assert "Defensoria Pública" in res_adv["text"]
    assert "OAB" in res_adv["text"]
    assert "PROCON-SP" in res_adv["text"]

    # (c) DL-1 at as_of="2021-07-31" -> verified not_yet_in_force
    res_dl1 = _call_answer(
        loader,
        "As sanções do art. 52 da LGPD já valiam em 31/07/2021?",
        jurisdiction="br.federal",
        as_of="2021-07-31",
        store_dir=store_a,
        state_dir=state_a,
    )
    assert res_dl1["disclaimer_included"] is True
    assert res_dl1["citation_details"][0]["status"] == "not_yet_in_force"
    assert res_dl1["citation_details"][0]["history"] == "verified"

    # Store B: (d) DL-7 partial republication -> unknown / history: unavailable
    store_b = tmp_path / "store_b"
    state_b = tmp_path / "state_b"
    store_b.mkdir()
    state_b.mkdir()
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_b))
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(state_b))
    assert (
        run_overlay_cli(
            [
                "--manifest",
                str(m_lgpd),
                "--store-dir",
                str(store_b),
                "--raw-input",
                str(raw_fixture_path("federal/lgpd_republicacao_parcial.html")),
            ]
        ).returncode
        == 0
    )
    _call_export_corpus(loader, store_b, state_b)

    res_dl7 = _call_answer(
        loader,
        "As sanções do art. 52 da LGPD já valiam em 31/07/2021?",
        jurisdiction="br.federal",
        as_of="2021-07-31",
        store_dir=store_b,
        state_dir=state_b,
    )
    assert res_dl7["disclaimer_included"] is True
    assert res_dl7["citation_details"][0]["status"] == "unknown"
    assert res_dl7["citation_details"][0]["history"] == "unavailable"
    assert res_dl7["citation_details"][0]["status"] != res_dl1["citation_details"][0]["status"]


def test_t3_f8_f11_config_defaults_propagate_to_rust_hooks_and_api(
    repo_root: Path, overlay_root: Path
) -> None:
    """T3-16: F8 × F11 (Pending M4) — overlay/config defaults match Rust lj-norm, lj-web, lj-dtos, lj-api, and UPSTREAM_PR.md."""
    config_dir = overlay_root / "config"
    assert config_dir.is_dir(), f"Missing {config_dir}"
    config_files = [
        p
        for p in sorted(config_dir.rglob("*"))
        if p.is_file() and p.suffix.lower() in {".yaml", ".yml", ".json", ".toml"}
    ]
    assert config_files, f"No config files found under {config_dir}"

    scalars: set[str] = set()
    for cfg in config_files:
        raw = cfg.read_text(encoding="utf-8")
        if cfg.suffix.lower() in {".yaml", ".yml"}:
            parsed = yaml.safe_load(raw)
        elif cfg.suffix.lower() == ".json":
            parsed = json.loads(raw)
        else:
            parsed = tomllib.loads(raw)
        scalars.update(_collect_scalars(parsed))

    assert any(v in {"pt-BR", "pt"} for v in scalars)
    assert "BR" in scalars

    juris_rs = (repo_root / "packages" / "lj-norm" / "src" / "jurisdictions.rs").read_text(
        encoding="utf-8"
    )
    assert '"BR"' in juris_rs and "from_url_segment" in juris_rs

    i18n_mod = (repo_root / "packages" / "lj-web" / "src" / "i18n" / "mod.rs").read_text(
        encoding="utf-8"
    )
    assert "Lang::Pt" in i18n_mod and '"pt"' in i18n_mod

    web_jur = (repo_root / "packages" / "lj-web" / "src" / "jurisdiction.rs").read_text(
        encoding="utf-8"
    )
    dtos_rs = (repo_root / "packages" / "lj-dtos" / "src" / "lib.rs").read_text(encoding="utf-8")
    assert "BR" in web_jur or "BR" in dtos_rs or "BRAZIL" in web_jur.upper()

    routes_rs = (repo_root / "packages" / "lj-api" / "src" / "routes.rs").read_text(
        encoding="utf-8"
    )
    assert "/overlay/answer" in routes_rs
    assert "pt-BR" in routes_rs or "pt-br" in routes_rs.lower()

    upstream_pr = overlay_root / "loader" / "UPSTREAM_PR.md"
    assert upstream_pr.is_file() and upstream_pr.stat().st_size > 0
    pr_text = upstream_pr.read_text(encoding="utf-8")
    assert "/api/overlay/answer" in pr_text
    assert "BR" in pr_text
    assert "Lang::Pt" in pr_text or "pt-BR" in pr_text
