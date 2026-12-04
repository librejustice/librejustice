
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
