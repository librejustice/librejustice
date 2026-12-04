from overlay.ingest.parsers.sp_estadual.gazette import decision_segment


def test_extracts_one_named_decision_with_legal_start_and_signed_end():
    record = {"tipo": "Decisão da Mesa", "nomeNorma": "Decisão da Mesa nº 941-A, de 19/05/2010",
              "nuNorma": "941", "data": "19/05/2010"}
    source = ("Outro despacho.\nProcesso RG nº 465/2004\nInteressado: Administração\nAssunto: Convênio.\n"
              "A MESA DA ASSEMBLEIA LEGISLATIVA DO ESTADO DE SÃO PAULO, no uso das atribuições, "
              "DECIDE AUTORIZAR a celebração de convênio.\n(Decisão nº 941-A/2010);\nDESPACHOS DA SECRETARIA")
    result = decision_segment(source, record)
    assert result.startswith("Processo RG") and result.endswith("(Decisão nº 941-A/2010);")
    assert "Outro despacho" not in result and "SECRETARIA" not in result
    assert decision_segment(source.replace("941-A/2010", "941/2010"), record) is None
    assert decision_segment(source[source.index("A MESA"):], record) is None


def test_a_gazette_page_held_for_review_is_viewable_but_does_not_claim_the_whole_act(tmp_path):
    import hashlib
    import sqlite3

    from overlay.ingest.parsers.sp_estadual.acquire import atomic_gzip
    from overlay.ingest.parsers.sp_estadual.inspect_act import inspect

    raw = b"%PDF-original-example"
    sha = hashlib.sha256(raw).hexdigest()
    atomic_gzip(tmp_path / "blobs" / sha[:2] / (sha + ".gz"), raw)
    with sqlite3.connect(tmp_path / "acquisition.sqlite") as db:
        db.execute("CREATE TABLE acts(state,listing,url,sha,fetched,id)")
        db.execute("INSERT INTO acts VALUES('no_link','{}',NULL,NULL,NULL,'101')")
        db.execute("CREATE TABLE gazette_records(id,url,sha,fetched,excerpt)")
        db.execute("INSERT INTO gazette_records VALUES('101','https://www.imprensaoficial.com.br/page',?, '2026-12-03',NULL)",(sha,))
    manifest = inspect(tmp_path, "101", tmp_path / "reader")
    assert manifest["coverage"] == "gazette_page_only"
    assert not manifest["all_source_files_archived"]
    assert (tmp_path / "reader/0000.pdf").read_bytes() == raw
    with sqlite3.connect(tmp_path / "acquisition.sqlite") as db:
        db.execute("UPDATE acts SET state='captured', sha=?", (sha,))
        db.execute("UPDATE gazette_records SET excerpt='Decisão delimitada.'")
    bounded = inspect(tmp_path, "101", tmp_path / "bounded")
    assert bounded["coverage"] == "verified_gazette_excerpt"
    assert bounded["files"][0]["scope"] == "gazette_page"
    assert (tmp_path / "bounded" / bounded["verified_excerpt"]["file"]).read_text() == "Decisão delimitada."


def test_decision_without_assunto_needs_immediate_full_issuer_after_process_number():
    record = {"tipo": "Decisão da Mesa", "nomeNorma": "Decisão da Mesa nº 5.874, de 25/11/2011",
              "nuNorma": "5874", "data": "25/11/2011"}
    text = ("PROCESSO RG. Nº 6721/2011\nA MESA DA ASSEMBLEIA LEGISLATIVA DO ESTADO DE SÃO\n"
            "PAULO, no uso de suas atribuições, DECIDE aprovar o pedido.\n(Decisão nº 5874/2011);")
    assert decision_segment(text, record) == text
    assert decision_segment(text.replace("A MESA", "Despacho de outra autoridade.\nA MESA"), record) is None
    assert decision_segment(text.replace("5874/2011", "5875/2011"), record) is None


def test_between_two_signatures_only_a_complete_assembly_issuer_can_start_a_decision():
    record = {"tipo": "Decisão da Mesa", "nomeNorma": "Decisão da Mesa nº 5875", "data": "25/11/2011"}
    act = ("A MESA DA ASSEMBLEIA LEGISLATIVA DO ESTADO DE SÃO PAULO, no uso de suas atribuições, "
           "DECIDE APROVAR o pedido do interessado.\n(Decisão nº 5875/2011);")
    assert decision_segment("(Decisão nº 5874/2011);\n" + act, record) == act
    assert decision_segment("PROCESSO RG. Nº 5192\n" + act, record).startswith("PROCESSO RG.")
    assert decision_segment("(Decisão nº 5874/2011);\nPoder Legislativo de Serviços.\n" + act, record) is None


def test_publisher_multi_edition_results_archive_each_candidate_in_display_order(tmp_path):
    from overlay.ingest.parsers.sp_estadual.gazette_pages import get_publications
    base = "https://dobuscadireta.imprensaoficial.com.br/"
    links = {base+"default.aspx": b'<iframe src="MultiplosResultados.aspx"></iframe>',
             base+"MultiplosResultados.aspx": b'<tr><td>Executivo I</td><td><iframe src="/pdf/RenderizadorPDF.aspx?ClipID=a"></iframe></td></tr><tr><td>Executivo II</td><td><iframe src="/pdf/RenderizadorPDF.aspx?ClipID=b"></iframe></td></tr>',
             base+"pdf/RenderizadorPDF.aspx?ClipID=a": b"%PDF-source-a",
             base+"pdf/RenderizadorPDF.aspx?ClipID=b": b"%PDF-source-b"}
    result = get_publications(tmp_path, base+"default.aspx", links.__getitem__)
    assert [item["edition"] for item, _ in result] == ["Executivo I", "Executivo II"]
    assert result[0][0]["selector_sha"] == result[1][0]["selector_sha"]
    assert result[0][0]["sha"] != result[1][0]["sha"]
    assert get_publications(tmp_path, base+"default.aspx", lambda _: 1/0) == result


def test_retry_after_a_later_candidate_fails_reuses_earlier_download(tmp_path):
    import pytest
    from overlay.ingest.parsers.sp_estadual.gazette_pages import get_publications
    base = "https://dobuscadireta.imprensaoficial.com.br/"
    first, second = (base + "pdf/RenderizadorPDF.aspx?ClipID=" + key for key in "ab")
    calls = []
    def fetch(url):
        calls.append(url)
        if url == second and calls.count(second) == 1:
            raise TimeoutError("timed out")
        if url in (first, second):
            return b"%PDF-record"
        return (f'<tr><td>Primeira</td><td><iframe src="{first}"></iframe></td></tr>'
                f'<tr><td>Segunda</td><td><iframe src="{second}"></iframe></td></tr>').encode()
    with pytest.raises(TimeoutError):
        get_publications(tmp_path, base, fetch)
    result = get_publications(tmp_path, base, fetch)
    assert len(result) == 2 and calls.count(first) == 1 and calls.count(second) == 2


def test_inspect_all_candidate_pages_without_attributing_either_to_the_act(tmp_path):
    import hashlib
    import json
    import sqlite3
    from overlay.ingest.parsers.sp_estadual.inspect_act import inspect
    from overlay.ingest.parsers.sp_estadual.acquire import atomic_gzip
    docs = []
    for n in range(2):
        raw = f"%PDF-original-{n}".encode()
        sha = hashlib.sha256(raw).hexdigest()
        atomic_gzip(tmp_path / "blobs" / sha[:2] / (sha + ".gz"), raw)
        docs.append({"sha": sha, "pdf_url": f"https://www.imprensaoficial.com.br/{n}", "fetched": "2026-12-03",
                     "sequence": n, "edition": str(n), "viewer_url": "https://dobuscadireta.imprensaoficial.com.br/"})
    with sqlite3.connect(tmp_path / "acquisition.sqlite") as db:
        db.execute("CREATE TABLE acts(state,listing,url,sha,fetched,id)")
        db.execute("INSERT INTO acts VALUES('no_link','{}',NULL,NULL,NULL,'101')")
        db.execute("CREATE TABLE gazette_candidates(id,sources)")
        db.execute("INSERT INTO gazette_candidates VALUES('101',?)", (json.dumps(docs),))
    report = inspect(tmp_path, "101", tmp_path / "proof")
    assert report["coverage"] == "gazette_page_candidates"
    assert not report["all_source_files_archived"]
    assert [row["scope"] for row in report["files"]] == ["gazette_candidate_page"] * 2
    assert (tmp_path / "proof/0001.pdf").read_bytes() == b"%PDF-original-1"
