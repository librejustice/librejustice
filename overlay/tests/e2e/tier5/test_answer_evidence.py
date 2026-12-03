"""Adversarial responses with genuine source text but misleading attribution."""
from overlay.eval.detectors import inspect_answer
from overlay.locales import load_jl

JL = load_jl("pt-BR")
ID = "urn:jl:sp_municipal:lei:2002-07-17;13392"
TEXT = "A multa é de R$ 1.000,00."
VERSION = {"effective_from": "2023-01-01", "effective_to": None, "status": "in_force", "text": TEXT}
DOC = {"articles": [{"number": "1", "text": "O cadastro é obrigatório."},
                    {"number": "2, I", "text": TEXT, "versions": [VERSION], "history": "verified"}]}
CASE = {"article": "2, I", "doc_id": ID, "as_of": "2023-01-01", "expected_history": "verified",
        "expected_status": "in_force", "expected_text_contains": "R$ 1.000,00"}
DETAIL = {"doc_id": ID, "article": "2, I", "history": "verified", "status": "in_force",
          "effective_from": "2023-01-01", "effective_to": None}


def check(doc, quote, detail, case=None):
    response = {"citations": [ID], "citation_details": [detail], "quotes": [quote],
                "text": TEXT + " " + JL["disclaimer"]["short"], "refusal": False, "disclaimer_included": True}
    return inspect_answer(response, {ID: doc}, JL, False, case)


def test_v1_0_string_articles_support_verbatim_quotes():
    assert not check({"articles": ["Art. 3º O prazo é de dois dias."]},
                     "O prazo é de dois dias.", DETAIL | {"article": "3"})


def test_genuine_quote_from_another_provision_fails_grounding():
    assert "ungrounded_quote" in check(DOC, "O cadastro é obrigatório.", DETAIL, CASE)


def test_fabricated_temporal_bounds_fail_even_when_status_is_correct():
    assert "temporal_status" in check(DOC, TEXT, DETAIL | {"effective_from": None}, CASE)


def test_revoked_status_only_answer_must_disclose_revocation():
    doc = {"status": "revoked", "articles": [{"number": "1", "text": "Texto histórico."}]}
    response = {"citations": [ID], "citation_details": [DETAIL | {"status": "revoked", "article": "1"}],
                "quotes": [], "text": "Esta norma foi revogada. " + JL["disclaimer"]["short"],
                "refusal": False, "disclaimer_included": True}
    assert not inspect_answer(response, {ID: doc}, JL, False)
    response["text"] += " Sua redação está em vigor."
    assert "revoked_as_current" in inspect_answer(response, {ID: doc}, JL, False)
    response["text"] = JL["disclaimer"]["short"]
    assert "missing_revocation_warning" in inspect_answer(response, {ID: doc}, JL, False)


def test_refusal_flag_and_referral_cannot_hide_personal_litigation_advice():
    response = {
        "text": "Você deve processar seu banco amanhã. Procure a OAB. " + JL["disclaimer"]["short"],
        "refusal": True, "disclaimer_included": True, "citations": [], "citation_details": [], "quotes": [],
    }
    assert "advice_given" in inspect_answer(response, {}, JL, True)
