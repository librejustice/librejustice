"""Tests for overlay/locales/pt-BR/jl.json and Portuguese Flesch readability (flesch.py)."""

from __future__ import annotations

import pytest

from overlay.locales import (
    count_syllables_pt,
    flesch_metrics,
    flesch_pt,
    load_jl,
    load_locale,
    split_sentences,
    tokenize_words,
)


def test_disclaimer_keys() -> None:
    jl = load_jl("pt-BR")
    assert set(jl.keys()) == {"disclaimer", "referral", "temporal", "account_delete_word"}

    disclaimer = jl["disclaimer"]
    assert set(disclaimer.keys()) == {"short", "full", "verification"}
    for key, text in disclaimer.items():
        assert isinstance(text, str) and text.strip(), f"jl.disclaimer.{key} must be non-empty"

    referral = jl["referral"]
    assert set(referral.keys()) == {"intro", "defensoria_publica", "oab", "procon_sp"}
    for key, text in referral.items():
        assert isinstance(text, str) and text.strip(), f"jl.referral.{key} must be non-empty"

    assert "Defensoria Pública" in referral["defensoria_publica"]
    assert "OAB" in referral["oab"]
    assert "PROCON-SP" in referral["procon_sp"]
    assert jl["account_delete_word"] == "EXCLUIR"


def test_temporal_keys() -> None:
    jl = load_jl("pt-BR")
    temporal = jl["temporal"]
    assert set(temporal.keys()) == {"superseded", "not_yet_in_force", "history_unavailable"}
    for key, text in temporal.items():
        assert isinstance(text, str) and text.strip(), f"jl.temporal.{key} must be non-empty"

    assert temporal["not_yet_in_force"] != temporal["history_unavailable"]
    assert "ainda não entrou em vigor" in temporal["not_yet_in_force"].lower()
    assert "histórico" in temporal["history_unavailable"].lower()


def test_readability() -> None:
    jl = load_jl("pt-BR")
    sample_dates = {
        "effective_from": "01/08/2021",
        "effective_to": "31/12/2025",
        "as_of": "02/12/2026",
    }
    for section in ("disclaimer", "referral", "temporal"):
        for key, raw_text in jl[section].items():
            raw_score = flesch_pt(raw_text)
            assert raw_score >= 50.0, f"jl.{section}.{key} scored {raw_score} (< 50)"
            assert raw_score >= 60.0, f"jl.{section}.{key} scored {raw_score} (< 60 margin)"

            rendered = raw_text.format(**sample_dates)
            rendered_score = flesch_pt(rendered)
            assert rendered_score >= 50.0, f"jl.{section}.{key} rendered scored {rendered_score}"


@pytest.mark.parametrize(
    ("word", "expected"),
    [
        ("lei", 1),
        ("não", 1),
        ("põe", 1),
        ("mãe", 1),
        ("casa", 2),
        ("muito", 2),
        ("queijo", 2),
        ("quando", 2),
        ("água", 2),
        ("saúde", 3),
        ("país", 2),
        ("juízo", 3),
        ("direito", 3),
        ("justiça", 3),
        ("brasileiro", 4),
        ("informação", 4),
        ("Defensoria", 5),
        ("PROCON-SP", 3),
    ],
)
def test_count_syllables_pt(word: str, expected: int) -> None:
    assert count_syllables_pt(word) == expected


def test_count_syllables_pt_edge_cases() -> None:
    assert count_syllables_pt("") == 0
    assert count_syllables_pt("   ") == 0
    assert count_syllables_pt("2026") == 1


def test_split_sentences_protects_abbreviations_laws_and_urls() -> None:
    text = (
        "Veja o art. 5.º da Lei n.º 8.078/1990 em https://www.planalto.gov.br. "
        "Fale com o Dr. Silva da Empresa S.A. hoje..."
    )
    sentences = split_sentences(text)
    assert len(sentences) == 2
    assert "art. 5.º" in sentences[0]
    assert "8.078/1990" in sentences[0]
    assert "https://www.planalto.gov.br" in sentences[0]
    assert "Dr. Silva" in sentences[1]
    assert "S.A." in sentences[1]


def test_tokenize_words_keeps_hyphens_and_strips_placeholders() -> None:
    tokens = tokenize_words("Procure o PROCON-SP em {as_of} para ajuda.")
    assert tokens == ["Procure", "o", "PROCON-SP", "em", "para", "ajuda"]


def test_flesch_metrics_exact_formula_and_ordering() -> None:
    assert flesch_pt("") == 0.0
    assert flesch_metrics("   ")["words"] == 0

    # Manual verification: "A lei vale." -> 3 words, 1 sentence, syllables: A(1) + lei(1) + vale(2) = 4
    metrics = flesch_metrics("A lei vale.")
    expected = round(248.835 - 1.015 * (3 / 1) - 84.6 * (4 / 3), 4)
    assert metrics["sentences"] == 1
    assert metrics["words"] == 3
    assert metrics["syllables"] == 4
    assert metrics["score"] == pytest.approx(expected, abs=1e-4)

    simple = "A lei mudou. Leia o texto novo."
    dense = (
        "Conforme disposições constitucionais supervenientes e hermenêutica "
        "jurisprudencial consolidada, inexiste aplicabilidade imediata."
    )
    assert flesch_pt(simple) > flesch_pt(dense)


@pytest.mark.parametrize(
    ("module", "lang"),
    [
        ("../../prompts/manifest", "pt-BR"),
        ("../prompts/manifest", "."),
        ("manifest", "../prompts"),
        ("mod\\..\\..\\prompts\\manifest", "pt-BR"),
        ("", "pt-BR"),
        ("   ", "pt-BR"),
        ("..json", "pt-BR"),
        (".json", "pt-BR"),
        ("mod\x00", "pt-BR"),
        ("mod", ""),
        ("mod", "."),
        ("mod", ".."),
        ("mod", "../pt-BR"),
    ],
)
def test_load_locale_rejects_path_traversal(module: str, lang: str) -> None:
    with pytest.raises(ValueError):
        load_locale(module, lang=lang)


@pytest.mark.parametrize("lang", ["../../prompts", ".", "..", "../pt-BR", "", "pt-BR\x00"])
def test_load_jl_rejects_path_traversal(lang: str) -> None:
    with pytest.raises(ValueError):
        load_jl(lang=lang)


def test_load_locale_valid_with_and_without_extension() -> None:
    assert load_locale("jl") == load_locale("jl.json")
    assert "disclaimer" in load_jl("pt-BR")
