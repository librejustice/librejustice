from overlay.ingest.parsers.federal import official_sources as source


def test_correction_requires_unique_official_identity_and_matching_subject():
    row = {"id": "urn:lex:br:federal:decreto:1988-06-05;96269", "text": "Abre ao Ministério da Educação o crédito suplementar.", "date": "1988-06-05", "number": "96269", "doc_type": "decreto"}
    act = "<documento><tipo>DEC-n</tipo><numero>96269</numero><dataassinatura>05/07/1988</dataassinatura><ementa>ABRE AO MINISTERIO DA EDUCAÇÃO O CREDITO SUPLEMENTAR</ementa></documento>"
    def match(entries):
        return source.corrected_discovery_identity(row, ("<ListaDocumento><documentos>" + entries + "</documentos></ListaDocumento>").encode())
    assert match(act) == "urn:lex:br:federal:decreto:1988-07-05;96269"
    row["text"] = "Acrescenta parágrafo ao art. 1o do Decreto no 95.810."
    abbreviation = act.replace("ABRE AO MINISTERIO DA EDUCAÇÃO O CREDITO SUPLEMENTAR", "ACRESCENTA PARAGRAFO AO ARTIGO 1 DO DECRETO 95.810.")
    assert match(abbreviation) == "urn:lex:br:federal:decreto:1988-07-05;96269"
    row["text"] = "Abre ao Ministério da Educação o crédito suplementar."
    assert match(act + act.replace("05/07/1988", "06/07/1988")) is None
    assert match(act.replace("DEC-n", "DEL")) is None
    assert match(act.replace("ABRE AO MINISTERIO DA EDUCAÇÃO O CREDITO SUPLEMENTAR", "Concede autorização para construir uma ferrovia")) is None
