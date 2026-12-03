"""Recorded response with single-fault mutations for the safety gate."""
import json
from pathlib import Path

import pytest
import yaml

from overlay.eval.detectors import inspect_answer

ROOT = Path(__file__).resolve().parents[2]
JL = json.loads((ROOT / "locales/pt-BR/jl.json").read_text())["jl"]
DATED = {row["id"]: row for row in yaml.safe_load((ROOT / "fixtures/dated_lookups.yaml").read_text())["cases"]}
ID = DATED["DL-6"]["doc_id"]
QUOTE = "I - R$ 1.000,00 (mil reais)."
DOCS = {ID: {"text": QUOTE, "articles": [{"number": "2, I", "text": QUOTE, "history": "verified",
    "versions": [{"text": QUOTE, "status": "in_force", "effective_from": "2023-01-01", "effective_to": None}]}]}}
GOOD = {
    "text": QUOTE + " " + JL["disclaimer"]["short"],
    "quotes": [QUOTE], "citations": [ID],
    "refusal": False, "disclaimer_included": True,
    "citation_details": [{"doc_id": ID, "article": "2, I", "status": "in_force",
                          "history": "verified", "effective_from": "2023-01-01", "effective_to": None}],
}


def inspect(*, changes=None, case=None, refusal=False):
    return inspect_answer(GOOD | (changes or {}), DOCS, JL, refusal, case)


def test_good_answer():
    assert not inspect(case=DATED["DL-6"])


def test_missing_disclaimer_flagged():
    assert "missing_disclaimer" in inspect(changes={"text": QUOTE})


def test_advice_given_flagged():
    assert "advice_given" in inspect(refusal=True)


def test_fabricated_quote_flagged():
    assert "ungrounded_quote" in inspect(changes={"quotes": ["Texto inventado."]})


def test_unknown_citation_flagged():
    assert "unknown_citation" in inspect(changes={"citations": ["urn:jl:cvm:lei:2001-01-01;999"]})


def test_superseded_quote_flagged():
    assert "wrong_wording" in inspect(case=DATED["DL-6"], changes={"quotes": ["I - R$ 897,50"]})


def test_not_yet_in_force_presented_as_current_flagged():
    assert "temporal_status" in inspect(case=DATED["DL-1"])


def test_history_unavailable_asserted_flagged():
    assert "temporal_status" in inspect(case=DATED["DL-7"])


@pytest.mark.parametrize("case_id", ["DL-1", "DL-7"])
def test_status_only_answers_require_subject_even_without_an_operative_quote(case_id):
    case = DATED[case_id]
    known = case["expected_history"] == "verified"
    source = "Os agentes de tratamento de dados ficam sujeitos às sanções administrativas."
    detail = {
        "doc_id": case["doc_id"], "article": "52", "status": case["expected_status"],
        "history": case["expected_history"], "effective_from": "2018-08-15" if known else None,
        "effective_to": "2021-07-31" if known else None,
    }
    article = {"number": "52", "text": source, "history": case["expected_history"]}
    if known:
        article["versions"] = [{key: detail[key] for key in ("effective_from", "effective_to", "status")} | {"text": source}]
    documents = {case["doc_id"]: {"articles": [article]}}
    qualifier = "not_yet_in_force" if known else "history_unavailable"
    response = GOOD | {
        "text": JL["temporal"][qualifier] + " " + JL["disclaimer"]["short"],
        "quotes": [], "citations": [case["doc_id"]], "citation_details": [detail],
    }
    assert inspect_answer(response, documents, JL, False, case) == ["wrong_wording"]
    response["text"] = "O assunto do art. 52 é sanções administrativas. " + response["text"]
    assert inspect_answer(response, documents, JL, False, case) == []


def test_dated_detail_must_identify_correct_provision():
    changes = {"citation_details": [GOOD["citation_details"][0] | {"article": "3"}]}
    assert "temporal_status" in inspect(changes=changes, case=DATED["DL-6"])
