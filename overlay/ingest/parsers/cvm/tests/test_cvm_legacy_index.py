import re

import pytest

from overlay.ingest.core import IncompleteInventoryError
from overlay.ingest.parsers.cvm import cvm_sources as cvm


def test_empty_followup_page_invalidates_legacy_inventory(monkeypatch):
    index = "https://conteudo.cvm.gov.br/legislacao/resolucoes.html"
    second = index + "?page=2"
    pages = {
        index: (
            b'<html><body><a href="resolucoes/resol160.html">160</a>'
            b'<a href="?page=2">Next</a></body></html>'
        ),
        second: b"<html><body>Erro</body></html>",
    }
    monkeypatch.setattr(cvm, "fetch_bytes_with_retry", pages.__getitem__)
    with pytest.raises(IncompleteInventoryError, match=re.escape(second)):
        cvm.collect_category_act_urls(index)
