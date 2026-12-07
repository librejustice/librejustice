import json

from overlay.loader import answer, export_corpus
from overlay.loader.corpus import OVERLAY


def seed(tmp_path, **changes):
    record = json.loads(
        (OVERLAY / "fixtures/raw/fixture_stub/sample.json").read_text()
    )["records"][0]
    record.update(changes)
    (tmp_path / "fixture_stub.jsonl").write_text(json.dumps(record) + "\n")
    return record


def test_export_fixture_docs_to_index(tmp_path):
    record = seed(
        tmp_path, articles=["Art. 1º Texto da lei.", "Art. 52-A. Outro texto."]
    )
    files = export_corpus(tmp_path, tmp_path / "state")
    corpus = json.loads(files[0].read_text())
    assert corpus["text_uid"] == record["id"]
    assert [(a["num"], a["texte"]) for a in corpus["articles"]] == [
        ("1", record["articles"][0]),
        ("52-A", record["articles"][1]),
    ]
    reply = answer("Leia o art. 52-A da lei 100.", store_dir=tmp_path)
    assert reply["citation_details"][0]["article"] == "52-A"


def test_unknown_article_suffix_cannot_match_base_article(tmp_path):
    seed(tmp_path)
    assert answer("Leia o art. 1-A da lei 100.", store_dir=tmp_path)["citations"] == []


def test_revoked_without_dated_history_is_never_current(tmp_path):
    seed(tmp_path, status="revoked")
    [path] = export_corpus(tmp_path, tmp_path / "state")
    [article] = json.loads(path.read_text())["articles"]
    assert article["versions"][0]["status"] == "revoked"
    reply = answer("Leia o art. 1 da lei 100.", store_dir=tmp_path)
    assert reply["quotes"] == []
    assert reply["citation_details"][0]["status"] == "revoked"


def test_snapshot_without_historical_evidence_has_no_open_past_in_native_index(
    tmp_path,
):
    source = seed(tmp_path)
    [file] = export_corpus(tmp_path, tmp_path / "state")
    doc = json.loads(file.read_text())
    assert doc["effect_date"] == source["fetched_at"][:10]
    assert source["fetched_at"][:10] in doc["articles"][0]["nota"]
    assert "histórico" in doc["articles"][0]["nota"]


def test_unavailable_wording_names_recorded_topic_without_supplying_operative_quote(
    tmp_path,
):
    text = "Art. 4º Há as seguintes medidas de proteção aplicáveis pelo conselho: I - registro."
    seed(
        tmp_path,
        articles=[{"number": "4", "text": text, "history": "unavailable"}],
        text=text,
    )
    reply = answer(
        "Qual era o art. 4 da Lei 100?", store_dir=tmp_path, as_of="2001-02-03"
    )
    [path] = export_corpus(tmp_path, tmp_path / "state")
    note = json.loads(path.read_text())["articles"][0]["nota"]
    assert "A cópia consultada menciona medidas de proteção." in note
    assert "I - registro" not in note
    assert "medidas de proteção" in reply["text"]
    assert reply["quotes"] == []
    assert "I - registro" not in reply["text"]
    assert reply["citation_details"][0]["status"] == "unknown"


def test_topic_can_come_from_a_scope_phrase_without_an_enumeration(tmp_path):
    text = "Art. 4º Os registros ficam sujeitos às medidas de proteção."
    seed(tmp_path, articles=[{"number": "4", "text": text}], text=text)
    reply = answer(
        "Qual era o art. 4 da Lei 100?", store_dir=tmp_path, as_of="2001-02-03"
    )
    assert "A cópia consultada menciona medidas de proteção." in reply["text"]
    assert not reply["quotes"]


def test_repeated_provision_numbers_keep_the_main_text_and_annex_address(tmp_path):
    main = {
        "number": "3",
        "text": "Art. 3º Regras de registro.",
        "title_path": "Capítulo I",
    }
    annex = {
        "number": "3",
        "text": "Art. 3º Os navios recebem registro especial.",
        "title_path": "Anexo II > Navegação",
    }
    seed(tmp_path, articles=[main, annex], text=main["text"] + "\n" + annex["text"])
    [file] = export_corpus(tmp_path, tmp_path / "state")
    primary, secondary = json.loads(file.read_text())["articles"]
    assert primary.get("num_key", "3") == "3"
    assert secondary["num_key"] != "3"
    reply = answer(
        "Quais registros de navios exige o art. 3 do Anexo II da Lei 100?",
        store_dir=tmp_path,
    )
    assert reply["citation_details"][0]["article_key"] == secondary["num_key"]
    assert reply["quotes"][0]["quote"] == annex["text"]
