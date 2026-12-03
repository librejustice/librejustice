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
