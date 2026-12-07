import importlib

qa = importlib.import_module("overlay.loader.answer")


def test_unknown_law_number_cannot_borrow_another_laws_articles(monkeypatch):
    doc = {
        "id": "law-123",
        "title": "Lei estadual de proteção",
        "number": "123",
        "jurisdiction": "br.sp.estadual",
        "articles": [{"number": "1", "text": "Dados da lei."}],
    }
    monkeypatch.setattr(qa, "documents", lambda root, **filters: [doc])
    assert (
        qa.retrieve(
            "Quais dados menciona o art. 1º da Lei 999/2000?", "br.sp.estadual", None
        )
        is None
    )


def test_named_statute_beats_other_documents_that_only_cite_it(monkeypatch):
    def record(title, summary, provision, kind="lei"):
        return dict(
            title=title,
            text=summary,
            doc_type=kind,
            number="123",
            jurisdiction="br.sp.estadual",
            articles=[{"number": "1", "text": provision}],
        )

    other = record(
        "Lei das Licenças",
        "Regula as licenças estaduais.",
        "O Código de Navegação e Portos de São Paulo prevê a licença para navegação nos portos.",
    )
    named = record(
        "Lei Estadual nº 123",
        "Aprova o Código de Navegação e Portos.",
        "A autoridade portuária fiscaliza os registros.",
    )
    monkeypatch.setattr(qa, "documents", lambda *args, **kwargs: [other, named])
    result = qa.retrieve(
        "Onde encontro o Código de Navegação e Portos de São Paulo?",
        "br.sp.estadual",
        None,
    )
    assert result and result[0] == named


def test_jurisdiction_and_boilerplate_alone_cannot_support_a_citation(monkeypatch):
    doc = dict(
        title="Lei Estadual",
        doc_type="lei",
        text="Estado de São Paulo",
        number="123",
        jurisdiction="br.sp.estadual",
        articles=[
            {"number": "1", "text": "O Estado de São Paulo institui as licenças."}
        ],
    )
    monkeypatch.setattr(qa, "documents", lambda *args, **kwargs: [doc])
    assert (
        qa.retrieve(
            "Em qual lei estadual de São Paulo está o tratado polar?",
            "br.sp.estadual",
            None,
        )
        is None
    )


def test_distance_purchase_search_distinguishes_withdrawal_from_defects(monkeypatch):
    defect = {
        "number": "X",
        "text": "O consumidor pode devolver o produto se houver defeito de fabricação.",
    }
    withdrawal = {
        "number": "Y",
        "text": "O consumidor pode desistir do contrato fora do estabelecimento comercial. A venda por telefone ou a domicílio permite o direito de arrependimento.",
    }
    doc = dict(
        title="Direitos do consumidor",
        number="900",
        doc_type="lei",
        text="Regula compras.",
        jurisdiction="br.federal",
        articles=[defect, withdrawal],
    )
    monkeypatch.setattr(qa, "documents", lambda *args, **kwargs: [doc])
    assert (
        qa.retrieve(
            "Quero devolver um produto comprado pela internet.", "br.federal", None
        )[1]
        == withdrawal
    )


def test_publisher_header_does_not_hide_named_instrument_acronym():
    doc = {"text": "CÂMARA DOS DEPUTADOS\nCentro de Documentação e Informação\nDECRETO-LEI Nº 88\nAprova o Estatuto das Áreas Verdes.\nO PRESIDENTE DA REPÚBLICA decreta:"}
    assert {"eav", "estatuto", "verde"} <= qa.subject_words(qa.subject_line(doc))


def test_requested_act_type_filter_distinguishes_primary_law_from_decree(monkeypatch):
    seen = {}
    def documents(_, **filters):
        seen.update(filters)
        return []
    monkeypatch.setattr(qa, "documents", documents)
    qa.retrieve("Qual é a lei paulista sobre concessões?", "br.sp.estadual", None)
    assert seen["kind"] == "lei"
    qa.retrieve("Onde encontro o decreto-lei de navegação?", "br.federal", None)
    assert seen["kind"] == "decreto.lei"


def test_general_subject_request_prefers_principal_scope_over_amending_cross_reference(monkeypatch):
    def doc(summary, article):
        return {"title": "Resolução da Agência", "number": "123", "doc_type": "resolucao",
                "jurisdiction": "br.cvm", "text": summary, "articles": [{"number": "1", "text": article}]}
    principal = doc("Dispõe sobre o licenciamento de terminais.", "Regula o licenciamento de terminais.")
    change = doc("Acrescenta à Resolução da Agência regras sobre o licenciamento de terminais.",
                 "O anexo prevê regras de licenciamento de terminais.")
    monkeypatch.setattr(qa, "documents", lambda *args, **kw: [change, principal])
    assert qa.retrieve("Qual resolução reúne as regras de licenciamento de terminais?", "br.cvm", None)[0] == principal
    assert qa.retrieve("Qual resolução acrescenta regras de licenciamento de terminais?", "br.cvm", None)[0] == change


def test_subordinate_legal_attribution_is_not_the_scope_of_the_act():
    doc = {"text": "Cria a praça pública, criada, respectivamente, pelos arts. 12 e 15 da Lei da Defesa das Águas."}
    assert "aguas" not in qa.subject_words(qa.subject_line(doc))
