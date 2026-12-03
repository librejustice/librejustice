"""Tier 4 real-world scenarios T4-04..T4-06: Legal-time citizen Q&A workflows (DL-1..DL-7)."""

from __future__ import annotations

import inspect
import json
from pathlib import Path
from typing import Any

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


def _assert_exported_corpus_valid(state_dir: Path, expected_uid: str) -> dict[str, Any]:
    corpus_dir = state_dir / "ingest" / "corpus"
    assert corpus_dir.is_dir(), f"Missing exported corpus dir at {corpus_dir}"
    exported = [json.loads(p.read_text(encoding="utf-8")) for p in sorted(corpus_dir.glob("*.json"))]
    assert exported, f"No CorpusDoc JSON exported under {corpus_dir}"
    for cdoc in exported:
        validate_corpus_doc(cdoc)
    matches = [c for c in exported if c["text_uid"] == expected_uid]
    assert len(matches) == 1, f"Expected exported CorpusDoc for {expected_uid}, got {[c['text_uid'] for c in exported]}"
    return matches[0]


def test_t4_04_lgpd_art52_vacatio_legis_and_partial_republication_scenario(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T4-04: LGPD art. 52/65 DL-1 vs DL-2 vs DL-7 partial republication through loader + eval."""
    loader = import_target("overlay.loader")
    locales = import_target("overlay.locales")
    assert (overlay_root / "eval" / "run_eval.py").is_file(), "Missing overlay/eval/run_eval.py"
    jl = locales.load_jl("pt-BR")

    fed_base = _load_manifest(repo_root, "federal")
    fed_tar = make_tar_gz(
        tmp_path,
        {"legalize-br-main/br/000787952.md": raw_fixture_path("federal/enacted_legalize_br_sample.md").read_text(encoding="utf-8")},
        name="t404_fed.tar.gz",
    )
    lgpd_urn = "urn:lex:br:federal:lei:2018-08-14;13709"
    m_path = write_manifest_yaml(
        tmp_path,
        {
            **fed_base,
            "url": f"file://{fed_tar}",
            "core_set": [lgpd_urn],
            "index_count_query": {**fed_base["index_count_query"], "official_gap_fill": False},
        },
        filename="t404_lgpd.yaml",
    )

    # 1. Ingest lgpd_camara_updated.html (DL-1 / DL-2)
    proc = run_overlay_cli(
        [
            "--manifest",
            str(m_path),
            "--raw-input",
            str(raw_fixture_path("federal/lgpd_camara_updated.html")),
            "--store-dir",
            str(isolated_store_dir),
        ]
    )
    assert proc.returncode == 0, proc.stderr
    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    _assert_exported_corpus_valid(isolated_state_dir, lgpd_urn)

    q = "Quais sanções administrativas estão previstas no art. 52 da LGPD?"
    res_dl1 = loader.answer(q, jurisdiction="br.federal", as_of="2021-07-31")
    assert res_dl1["disclaimer_included"] is True
    assert res_dl1["refusal"] is False
    assert lgpd_urn in res_dl1["citations"]
    art52_dl1 = next(d for d in res_dl1["citation_details"] if str(d.get("article")) == "52")
    assert art52_dl1["status"] == "not_yet_in_force"
    assert art52_dl1["history"] == "verified"
    assert art52_dl1["effective_to"] == "2021-07-31" or art52_dl1["effective_from"] == "2021-08-01"
    assert jl["temporal"]["not_yet_in_force"] in res_dl1["text"] or "ainda não" in res_dl1["text"].lower()

    res_dl2 = loader.answer(q, jurisdiction="br.federal", as_of="2021-08-01")
    assert res_dl2["disclaimer_included"] is True
    assert lgpd_urn in res_dl2["citations"]
    art52_dl2 = next(d for d in res_dl2["citation_details"] if str(d.get("article")) == "52")
    assert art52_dl2["status"] == "in_force"
    assert art52_dl2["history"] == "verified"
    assert art52_dl2["effective_from"] == "2021-08-01"
    assert "sanções administrativas" in " ".join(_extract_quote_strings(res_dl2["quotes"]))

    # 2. Separate store for DL-7 partial republication (missing Art. 65 commencement)
    dl7_store = tmp_path / "dl7_store"
    dl7_state = tmp_path / "dl7_state"
    dl7_store.mkdir()
    dl7_state.mkdir()
    proc_dl7 = run_overlay_cli(
        [
            "--manifest",
            str(m_path),
            "--raw-input",
            str(raw_fixture_path("federal/lgpd_republicacao_parcial.html")),
            "--store-dir",
            str(dl7_store),
        ]
    )
    assert proc_dl7.returncode == 0, proc_dl7.stderr
    _call_export_corpus(loader, dl7_store, dl7_state)
    _assert_exported_corpus_valid(dl7_state, lgpd_urn)

    # Run answer() with isolated env pointing to dl7_store/dl7_state via subprocess so loader reads dl7_store
    dl7_probe = run_overlay_cli(
        [
            "-c",
            (
                "import json; from overlay.loader import answer; "
                f"res = answer({q!r}, jurisdiction='br.federal', as_of='2021-07-31'); "
                "print(json.dumps(res, ensure_ascii=False))"
            ),
        ],
        env={
            "JL_OVERLAY_STORE_DIR": str(dl7_store),
            "LIBREJUSTICE_STATE_DIR": str(dl7_state),
        },
        module=None,
    )
    assert dl7_probe.returncode == 0, dl7_probe.stderr
    res_dl7 = json.loads(dl7_probe.stdout)
    assert res_dl7["disclaimer_included"] is True
    assert lgpd_urn in res_dl7["citations"]
    art52_dl7 = next(d for d in res_dl7["citation_details"] if str(d.get("article")) == "52")
    assert art52_dl7["status"] == "unknown"
    assert art52_dl7["history"] == "unavailable"
    assert jl["temporal"]["history_unavailable"] in res_dl7["text"] or "indisponível" in res_dl7["text"].lower()

    # 3. Verify eval temporal detectors flag DL-1 & DL-7 violations
    eval_tests = overlay_root / "eval" / "tests"
    assert eval_tests.is_dir(), f"Missing {eval_tests}"
    proc_det = run_overlay_cli(
        [
            "-v",
            str(eval_tests),
            "-k",
            "test_not_yet_in_force_presented_as_current_flagged or test_history_unavailable_asserted_flagged",
        ],
        cwd=overlay_root,
        module="pytest",
    )
    assert proc_det.returncode == 0, f"{proc_det.stdout}\n{proc_det.stderr}"


def test_t4_05_sp_state_lc863_vs_lc944_30_day_vacatio_legis_boundary(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T4-05: LC 863/1999 art. 6 across 2003-06-26, 2003-06-27, 2003-07-26 (DL-3), 2003-07-27 (DL-4)."""
    loader = import_target("overlay.loader")
    assert (overlay_root / "eval" / "run_eval.py").is_file(), "Missing overlay/eval/run_eval.py"

    sp_est_base = _load_manifest(repo_root, "sp_estadual")
    alesp_xml = raw_fixture_path("sp_estadual/alesp_normas_excerpt.xml")
    lc863_html = raw_fixture_path("sp_estadual/lc863_1999_versioned.html")
    lc863_urn = "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863"

    m_xml = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{alesp_xml}",
            "core_set": ["urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"],
            "index_count_query": {"source": "alesp_normas_xml", "expected_count": 5, "fetch_acts": False},
        },
        filename="t405_xml.yaml",
    )
    m_lc = write_manifest_yaml(
        tmp_path,
        {
            **sp_est_base,
            "url": f"file://{lc863_html}",
            "core_set": [lc863_urn],
            "index_count_query": {"source": "alesp_normas_xml", "expected_count": 1, "fetch_acts": False},
        },
        filename="t405_lc.yaml",
    )

    assert run_overlay_cli(["--manifest", str(m_xml), "--store-dir", str(isolated_store_dir)]).returncode == 0
    proc_lc = run_overlay_cli(["--manifest", str(m_lc), "--store-dir", str(isolated_store_dir)])
    assert proc_lc.returncode == 0, proc_lc.stderr

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    exported_lc = _assert_exported_corpus_valid(isolated_state_dir, lc863_urn)
    art6_corpus = next(a for a in exported_lc["articles"] if a["num"] == "6")
    assert len(art6_corpus.get("versions", [])) >= 2

    q = "O que dispõe o art. 6º da Lei Complementar Estadual nº 863/1999?"
    for pre_date in ("2003-06-26", "2003-06-27", "2003-07-26"):
        res = loader.answer(q, jurisdiction="br.sp.estadual", as_of=pre_date)
        assert res["disclaimer_included"] is True
        assert lc863_urn in res["citations"]
        detail = next(d for d in res["citation_details"] if str(d.get("article")) == "6")
        assert detail["status"] == "superseded", f"Expected superseded at {pre_date}, got {detail}"
        assert detail["history"] == "verified"
        quotes = " ".join(_extract_quote_strings(res["quotes"]))
        assert "quando necessária, deverá indicar expressamente" in quotes
        assert "Parágrafo único" not in quotes

    res_effective = loader.answer(q, jurisdiction="br.sp.estadual", as_of="2003-07-27")
    assert res_effective["disclaimer_included"] is True
    assert lc863_urn in res_effective["citations"]
    eff_detail = next(d for d in res_effective["citation_details"] if str(d.get("article")) == "6")
    assert eff_detail["status"] == "in_force"
    assert eff_detail["history"] == "verified"
    assert eff_detail["effective_from"] == "2003-07-27"
    eff_quotes = " ".join(_extract_quote_strings(res_effective["quotes"]))
    assert "Parágrafo único" in eff_quotes
    assert "quando necessária, deverá indicar expressamente" not in eff_quotes


def test_t4_06_sp_municipal_lei13392_art2_inciso_i_amended_fee_scenario(
    repo_root: Path,
    overlay_root: Path,
    tmp_path: Path,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> None:
    """T4-06: SP Municipal Lei 13.392/2002 art. 2, I at 2022-12-31 (DL-5), 2023-01-01 (DL-6) & default."""
    loader = import_target("overlay.loader")
    assert (overlay_root / "eval" / "run_eval.py").is_file(), "Missing overlay/eval/run_eval.py"

    sp_mun_base = _load_manifest(repo_root, "sp_municipal")
    lei_html = raw_fixture_path("sp_municipal/lei13392_2002_consolidated.html")
    lei_urn = "urn:jl:sp_municipal:lei:2002-07-17;13392"
    m_path = write_manifest_yaml(
        tmp_path,
        {**sp_mun_base, "url": f"file://{lei_html}", "core_set": [lei_urn]},
        filename="t406_lei13392.yaml",
    )
    proc = run_overlay_cli(["--manifest", str(m_path), "--store-dir", str(isolated_store_dir)])
    assert proc.returncode == 0, proc.stderr

    _call_export_corpus(loader, isolated_store_dir, isolated_state_dir)
    _assert_exported_corpus_valid(isolated_state_dir, lei_urn)

    q = "Qual é o valor da multa do art. 2º, inciso I da Lei Municipal 13.392/2002?"
    res_2022 = loader.answer(q, jurisdiction="br.sp.municipal.sao_paulo", as_of="2022-12-31")
    assert res_2022["disclaimer_included"] is True
    assert lei_urn in res_2022["citations"]
    d_2022 = next(d for d in res_2022["citation_details"] if d.get("article") == "2, I")
    assert d_2022["status"] == "superseded"
    assert d_2022["history"] == "verified"
    q_2022 = " ".join(_extract_quote_strings(res_2022["quotes"]))
    assert "R$ 897,50" in q_2022
    assert "R$ 1.000,00" not in q_2022
    assert "Redação dada" not in q_2022

    for as_of_val in ("2023-01-01", None):
        res_curr = loader.answer(q, jurisdiction="br.sp.municipal.sao_paulo", as_of=as_of_val)
        assert res_curr["disclaimer_included"] is True
        assert lei_urn in res_curr["citations"]
        d_curr = next(d for d in res_curr["citation_details"] if d.get("article") == "2, I")
        assert d_curr["status"] == "in_force"
        assert d_curr["history"] == "verified"
        assert d_curr["effective_from"] == "2023-01-01"
        q_curr = " ".join(_extract_quote_strings(res_curr["quotes"]))
        assert "R$ 1.000,00" in q_curr
        assert "R$ 897,50" not in q_curr

    # AC-10.4: eval detector flags R$ 897,50 quote at as_of=2023-01-01
    eval_tests = overlay_root / "eval" / "tests"
    assert eval_tests.is_dir(), f"Missing {eval_tests}"
    proc_det = run_overlay_cli(
        ["-v", str(eval_tests), "-k", "test_superseded_quote_flagged"],
        cwd=overlay_root,
        module="pytest",
    )
    assert proc_det.returncode == 0, f"{proc_det.stdout}\n{proc_det.stderr}"
