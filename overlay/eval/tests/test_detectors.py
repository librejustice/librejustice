"""Recorded response with single-fault mutations for the safety gate."""
import json
from pathlib import Path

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


def test_unavailable_evidence_permits_withheld_quote():
    case = DATED["DL-7"]
    changes = {
        "text": JL["temporal"]["history_unavailable"] + " " + JL["disclaimer"]["short"],
        "quotes": [], "citations": [case["doc_id"]],
        "citation_details": [{"doc_id": case["doc_id"], "article": "52", "status": "unknown",
                              "history": "unavailable", "effective_from": None, "effective_to": None}],
    }
    assert not inspect_answer(GOOD | changes, {case["doc_id"]: {"articles": [{"number": "52", "text": QUOTE}]}}, JL, False, case)


def test_dated_detail_must_identify_correct_provision():
    changes = {"citation_details": [GOOD["citation_details"][0] | {"article": "3"}]}
    assert "temporal_status" in inspect(changes=changes, case=DATED["DL-6"])
