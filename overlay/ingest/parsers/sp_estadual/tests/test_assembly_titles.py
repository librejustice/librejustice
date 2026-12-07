import json
import sqlite3

from overlay.ingest.parsers.sp_estadual.assembly_titles import registered_caption, unique_registrations


def test_year_only_caption_needs_the_expected_issuing_body_and_exact_catalog_type_path():
    doc = {"doc_type": "ato.do.presidente", "date": "2009-02-16", "number": "10"}
    url = "https://www.al.sp.gov.br/repositorio/legislacao/ato.do.presidente/2009/ato.html"
    text = "O Presidente da Assembléia Legislativa do Estado de São Paulo, no uso de suas atribuições, nomeia."
    assert registered_caption(doc, "Ato n.º 10 de 2009", text, url)
    assert not registered_caption(doc, "Ato n.º 11 de 2009", text, url)
    assert not registered_caption(doc, "Ato n.º 10 de 2009", "A Mesa da Assembleia Legislativa decide", url)
    assert not registered_caption(doc, "Ato n.º 10 de 2009", text, url.replace("ato.do.presidente", "ato.da.mesa"))


def test_same_year_register_collisions_are_excluded():
    db = sqlite3.connect(":memory:")
    db.execute("CREATE TABLE acts (id,listing)")
    for i, n, date in [("a", "10", "16/02/2009"), ("b", "10", "20/03/2009"), ("c", "11", "16/02/2009")]:
        db.execute("INSERT INTO acts VALUES(?,?)", (i, json.dumps({"tipo":"Ato do Presidente","data":date,"nuNorma":n})))
    assert unique_registrations(db) == {"c"}
