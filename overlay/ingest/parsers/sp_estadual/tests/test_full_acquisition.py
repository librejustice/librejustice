import json

import pytest

from overlay.ingest.parsers.sp_estadual.acquire import acquire, discover


def test_resume_keeps_original_content_and_does_not_retry_missing(tmp_path):
    urls = ["https://www.al.sp.gov.br/repositorio/legislacao/lei/2000/a.html"]
    catalog = {"content": [{"idNorma": "11", "urlIntegraListaPesquisa": urls[0]},
                           {"idNorma": "12"}], "number": 0, "totalPages": 1, "totalElements": 2}
    def fetch(url):
        if "/normas?" in url:
            return json.dumps(catalog).encode()
        if "/norma/12" in url:
            return b'{"idNorma":"12"}'
        assert url == urls[0]
        return b"<html><body>Artigo 1 - Lei.</body></html>"

    db = discover(tmp_path, fetch)
    assert acquire(tmp_path, db, workers=2, fetch=fetch) == {"captured": 1, "no_link": 1}
    assert next((tmp_path / "blobs").rglob("*.gz")).exists()
    def fail(url):
        pytest.fail("Unexpected network access on resume")
    assert acquire(tmp_path, db, workers=2, fetch=fail) == {"captured": 1, "no_link": 1}
