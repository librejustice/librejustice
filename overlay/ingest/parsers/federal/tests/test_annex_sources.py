
from overlay.ingest.parsers.federal.annex_sources import collect
from overlay.ingest.parsers.federal.collection import sections


def test_alternate_discovery_binds_assets_to_the_same_camara_record(tmp_path, monkeypatch):
    catalogue = "https://www2.camara.leg.br/legin/fed/decret/example-123-norma-pe.html"
    publication = catalogue.replace("-norma-", "-anexo-")
    pages = {
        "https://www.lexml.gov.br/urn/example": f'<a href="{catalogue}">Câmara</a>'.encode(),
        catalogue: b'<a href="example-123-anexo-pe.html">Annex</a><a href="other-123-anexo.pdf">other</a>',
        publication: b"original",
    }
    monkeypatch.setattr("overlay.ingest.parsers.federal.annex_sources.acquire", lambda u: (pages[u], "text/html"))
    monkeypatch.setattr("overlay.ingest.parsers.federal.annex_sources.extract", lambda *_: "machine")
    first = collect(tmp_path, "example")
    assert not first["errors"]
    assert [a["source_url"] for a in first["assets"]] == [publication]
    monkeypatch.setattr("overlay.ingest.parsers.federal.annex_sources.acquire",
                        lambda _: (_ for _ in ()).throw(AssertionError("unexpected network")))
    assert collect(tmp_path, "example", first) == first


def test_collection_binds_date_number_and_stops_at_next_act():
    text = ("DECRETO N? 96.269, DE 5 DE JULHO DE 1988\nDECRETA: dados A\f dados B\n"
            "DECRETO N? 96.270, DE 5 DE JULHO DE 1988\nOutra norma.")
    result = sections(text)[("decreto", "96269", "1988-07-05")]
    assert len(result) == 1
    section, first, last = result[0]
    assert (first, last) == (1, 2)
    assert "96.270" not in section


def test_rectification_ends_before_volume_index():
    text = ("DECRETO N? 95.718, DE 11 DE FEVEREIRO DE 1988\nRetificação\nLeia-se: 96\n"
            "\f ÍNDICE ALFABÉTICO REMISSIVO\n" + "other" * 9000 +
            "\nDECRETO N? 96.270, DE 5 DE JULHO DE 1988\n")
    section, first, last = sections(text)[("decreto", "95718", "1988-02-11")][0]
    assert (first, last) == (1, 1)
    assert section.endswith("Leia-se: 96")


def test_reviewed_gazette_rejects_changed_bytes(tmp_path):
    from overlay.ingest.parsers.federal.annexes import blob, digest
    from overlay.ingest.parsers.federal.reviewed_gazette import supplement
    identifier = "urn:lex:br:federal:decreto:2011-07-21;seq-sf-1"
    doc = {"id":identifier, "capture":{"sha256":"827a285482dd305b8be7415cd8c528e019d2d9594684c587f2bc6ec02118386c"}}
    gaps, assets = [{"reason":"referenced_annex_absent_after_signature","label":"Anexo I a este Decreto"}], []
    supplement(doc, tmp_path, gaps, assets, lambda _: (b"changed", "application/pdf"), blob, digest)
    assert not assets
    assert len(gaps) == 2
    assert gaps[-1]["reason"] == "reviewed_gazette_digest_changed"
