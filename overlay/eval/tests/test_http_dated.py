import pytest

from overlay.eval.dataset import ROOT


def test_native_comparison_requires_publisher_and_exact_bounds():
    entry = ROOT / "eval/run_http_dated.py"
    assert entry.is_file(), "The release gate must exercise native PostgreSQL-backed HTTP reads"
    from overlay.eval.run_http_dated import validate_native

    case = {"article": "6", "expected_text_contains": "Parágrafo único", "expected_text_excludes": "redação anterior"}
    actual = {"number": "6", "source_url": "https://www.al.sp.gov.br/lei", "status": "in_force",
              "valid_from": "2003-07-27", "text": "Artigo 6. Parágrafo único."}
    validate_native(actual, case, actual["source_url"], "in_force", "2003-07-27", None)
    for change in ({"source_url": "https://example.com/inventado"}, {"valid_from": None},
                   {"valid_to": "2003-08-01"}, {"status": "superseded"}, {"text": "redação anterior"}):
        with pytest.raises(ValueError):
            validate_native(actual | change, case, actual["source_url"], "in_force", "2003-07-27", None)


def test_native_unavailable_requires_provenance_and_withholds_historical_text():
    from overlay.eval import run_http_dated as gate

    assert hasattr(gate, "validate_unavailable"), "Validate the structured native result for DL-7"
    case = {"article": "52", "as_of": "2021-07-31", "expected_text_contains": "sanções administrativas"}
    source_url = "https://www2.camara.leg.br/republicacao.html"
    observed = "2026-12-02"
    row = {
        "number": "52", "as_of": case["as_of"], "observed_on": observed, "source_url": source_url,
        "status": "unknown", "history": "unavailable", "text": None, "valid_from": None, "valid_to": None,
        "versions": [], "note": "Histórico indisponível. A cópia consultada menciona sanções administrativas.",
    }
    gate.validate_unavailable(row, case, source_url, observed)
    for change in (
        {"as_of": observed}, {"observed_on": case["as_of"]}, {"number": "65"},
        {"source_url": None}, {"status": "in_force"}, {"history": "verified"},
        {"valid_from": "2018-08-14"}, {"valid_to": observed}, {"versions": [{"status": "in_force"}]},
        {"text": "O artigo estava em vigor."}, {"note": ""},
        {"note": "As sanções administrativas estavam em vigor na data consultada."},
    ):
        with pytest.raises(ValueError):
            gate.validate_unavailable(row | change, case, source_url, observed)
    for required in ("text", "valid_from", "valid_to", "versions"):
        with pytest.raises(ValueError):
            gate.validate_unavailable({k: v for k, v in row.items() if k != required}, case, source_url, observed)
