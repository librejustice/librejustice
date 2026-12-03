from pathlib import Path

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
