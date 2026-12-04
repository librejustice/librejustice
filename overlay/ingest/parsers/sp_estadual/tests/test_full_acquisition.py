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


def test_annex_writer_can_commit_while_a_source_fetch_is_in_flight(tmp_path):
    import sqlite3
    site = "https://www.al.sp.gov.br/repositorio/legislacao/test.html"
    page = {"content": [{"idNorma": "1", "urlIntegraListaPesquisa": site}],
            "number": 0, "totalPages": 1, "totalElements": 1}
    db = discover(tmp_path, lambda _: json.dumps(page).encode())
    def fetch(_):
        with sqlite3.connect(tmp_path / "acquisition.sqlite") as other:
            other.execute("CREATE TABLE concurrent_archive(url TEXT)")
            other.execute("INSERT INTO concurrent_archive VALUES(?)", (site,))
        return b"<html>source</html>"
    assert acquire(tmp_path, db, fetch=fetch) == {"captured": 1}


def test_wrong_act_html_falls_through_to_authenticated_original_edition(tmp_path):
    from overlay.ingest.parsers.sp_estadual.acquire import retrieve
    wrong = "https://www.al.sp.gov.br/repositorio/legislacao/wrong.html"
    original = "https://www.al.sp.gov.br/repositorio/legislacao/original.html"
    def fetch(url):
        if url == wrong:
            return b'<html><a href="/norma/98">Ficha informativa</a><h1>Ato 98</h1></html>'
        if url == original:
            return b'<html><a href="/norma/?id=1">Ficha informativa</a><h1>Ato 1</h1></html>'
        return json.dumps({"idNorma": "1", "urlIntegraOriginal": original}).encode()
    row = retrieve(tmp_path, ("1", json.dumps({"urlIntegraListaPesquisa": wrong})), fetch)
    assert row[0:2] == ("captured", original)


def test_misdirected_link_can_use_a_corrected_date_only_with_reciprocal_ficha(tmp_path):
    from overlay.ingest.parsers.sp_estadual.acquire import retrieve
    prefix = "https://www.al.sp.gov.br/repositorio/legislacao/decreto/2022/"
    wrong = prefix + "decreto-67248-29.12.2022.html"
    correct = prefix + "decreto-67248-07.11.2022.html"
    def fetch(url):
        if url == wrong:
            return b'<html><a href="/norma/999">Ficha informativa</a></html>'
        if url == correct:
            return b'<html><a href="/norma/?id=205843">Ficha informativa</a></html>'
        return json.dumps({"idNorma": "205843", "data": "07/11/2022", "urlIntegraOriginal": wrong}).encode()
    assert retrieve(tmp_path, ("205843", json.dumps({"urlIntegraListaPesquisa": wrong})), fetch)[:2] == (
        "captured", correct)


def test_slow_first_record_does_not_block_following_work(tmp_path):
    import threading
    origin = "https://www.al.sp.gov.br/repositorio/legislacao/"
    rows = [{"idNorma": str(i), "urlIntegraListaPesquisa": origin + str(i)} for i in range(12)]
    db = discover(tmp_path, lambda _: json.dumps({"number": 0, "totalPages": 1, "totalElements": 12,
                                                   "content": rows}).encode())
    last = threading.Event()
    def fetch(url):
        id_ = int(url.rsplit("/", 1)[1])
        if id_ == 0:
            assert last.wait(30), "later sources were held behind the slow first response"
        if id_ == 11:
            last.set()
        return b"<html>body</html>"
    assert acquire(tmp_path, db, workers=2, fetch=fetch) == {"captured": 12}


def test_durable_body_retries_respect_cooldown_and_resume_without_reloading():
    import tempfile
    from pathlib import Path
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        url = "https://www.al.sp.gov.br/src.html"
        page = {"content": [{"idNorma": "1", "urlIntegraListaPesquisa": url}],
                "number": 0, "totalPages": 1, "totalElements": 1}
        db = discover(root, lambda _: json.dumps(page).encode())
        def timeout(_):
            raise TimeoutError("connection timed out")
        assert acquire(root, db, fetch=timeout) == {"error": 1}
        assert acquire(root, db, fetch=lambda _: pytest.fail("cooldown")) == {"error": 1}
        with db:
            db.execute("UPDATE body_retries SET retry_at=0")
        assert acquire(root, db, fetch=lambda _: b"<html>recovered</html>") == {"captured": 1}
        assert not db.execute("SELECT id FROM body_retries").fetchall()


def test_discovery_can_finish_before_any_annex_download(tmp_path):
    from overlay.ingest.parsers.sp_estadual import assets
    url = "https://www.al.sp.gov.br/repositorio/legislacao/ato.html"
    record = {"content": [{"idNorma": "1", "urlIntegraListaPesquisa": url}], "number": 0, "totalPages": 1, "totalElements": 1}
    db = discover(tmp_path, lambda _: json.dumps(record).encode())
    acquire(tmp_path, db, fetch=lambda _: b'<body><h1>Ato</h1><img src="anexo.png"></body>')
    assets.process(tmp_path, workers=2, stage="discover")
    assert db.execute("SELECT url FROM source_assets").fetchone() == (url.replace("ato.html", "anexo.png"),)
    assert db.execute("SELECT COUNT(*) FROM archives").fetchone() == (0,)


def test_old_empty_response_is_retried_after_the_publisher_restores_the_body(tmp_path):
    url = "https://www.al.sp.gov.br/repositorio/legislacao/lei.html"
    record = {"content": [{"idNorma": "1", "urlIntegraListaPesquisa": url}],
              "number": 0, "totalPages": 1, "totalElements": 1}
    db = discover(tmp_path, lambda _: json.dumps(record).encode())
    with db:
        db.execute("UPDATE acts SET state='error',error='Empty or oversized source response'")
    assert acquire(tmp_path, db, fetch=lambda _: b"<html>restored</html>") == {"captured": 1}
