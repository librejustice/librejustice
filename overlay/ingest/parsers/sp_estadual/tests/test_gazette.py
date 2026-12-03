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
