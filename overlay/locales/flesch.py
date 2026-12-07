"""Offline Portuguese Flesch Reading Ease calculator (Martins et al., 1996).

Implements the Brazilian Portuguese Flesch Reading Ease formula from
Martins, Ghiraldelo, Nunes & Oliveira Jr. (1996, ICMSC-USP):

    FRE-BP = 248.835 - 1.015 * ASL - 84.6 * ASW

where:
    ASL = total_words / total_sentences
    ASW = total_syllables / total_words

Pure Python 3.12 standard library implementation with deterministic
Portuguese syllabification and Brazilian legal/numeric sentence splitting.
"""

from __future__ import annotations

import re

__all__ = [
    "count_syllables_pt",
    "split_sentences",
    "tokenize_words",
    "flesch_metrics",
    "flesch_pt",
]

_PLACEHOLDER_RE = re.compile(r"\{[A-Za-z0-9_]+\}")
_URL_RE = re.compile(
    r"(?:https?://|www\.)\S+?(?=[.,;:!?)]*(?:\s|$))|\b[a-z0-9-]+(?:\.[a-z0-9-]+)*\.(?:gov\.br|jus\.br|leg\.br|com\.br|org\.br|br|org|net)\b",
    re.IGNORECASE,
)
_ELLIPSIS_RE = re.compile(r"\.{2,}|…")
_DECIMAL_OR_LAW_RE = re.compile(r"\b\d+(?:\.\d+)+\b")
_ABBREV_RE = re.compile(
    r"\b(?:art|arts|inc|par|n|dr|dra|sr|sra|prof|ex|obs|tel|av|pág|págs|pag|pags|"
    r"fl|fls|cf|etc|ed|vol|cap|sec|ltda|cód|cod|inc|min|des|proc|rel|ac|resp|re|adi|"
    r"adpf|súm|sum)\.(?:º|ª)?",
    re.IGNORECASE,
)
_ACRONYM_DOTS_RE = re.compile(r"\b(?:[A-Za-zÀ-ÖØ-öø-ÿ]\.){2,}")
_SENTENCE_SPLIT_RE = re.compile(r"(?<=[.!?…])\s+|\n+")
_WORD_RE = re.compile(r"[A-Za-zÀ-ÖØ-öø-ÿ0-9]+(?:-[A-Za-zÀ-ÖØ-öø-ÿ0-9]+)*")
_LETTERS_ONLY_RE = re.compile(r"[^a-zà-öø-ÿ]")

_VOWELS = frozenset("aeiouáàâãéêíóôõúü")
_FALLING_DIPHTHONGS = frozenset(
    {
        "ai",
        "au",
        "ei",
        "eu",
        "iu",
        "oi",
        "ou",
        "ui",
        "ái",
        "áu",
        "éi",
        "éu",
        "ói",
        "óu",
        "úi",
        "âi",
        "âu",
        "êi",
        "êu",
        "ôi",
        "ôu",
        "ãe",
        "ão",
        "ãi",
        "õe",
    }
)


def _protect_pattern(
    text: str, pattern: re.Pattern[str], replacements: dict[str, str], prefix: str
) -> str:
    def _sub(match: re.Match[str]) -> str:
        token = f"__{prefix}_{len(replacements)}__"
        replacements[token] = match.group(0)
        return token

    return pattern.sub(_sub, text)


def split_sentences(text: str) -> list[str]:
    """Split Portuguese text into sentences while protecting legal abbreviations,
    law/decimal numbers, dotted acronyms, URLs, and ellipses.
    """
    cleaned = _PLACEHOLDER_RE.sub(" ", text).strip()
    if not cleaned:
        return []

    replacements: dict[str, str] = {}
    masked = cleaned
    masked = _protect_pattern(masked, _URL_RE, replacements, "URL")
    masked = _protect_pattern(masked, _ELLIPSIS_RE, replacements, "ELL")
    masked = _protect_pattern(masked, _DECIMAL_OR_LAW_RE, replacements, "NUM")
    masked = _protect_pattern(masked, _ACRONYM_DOTS_RE, replacements, "ACR")
    masked = _protect_pattern(masked, _ABBREV_RE, replacements, "ABR")

    parts = _SENTENCE_SPLIT_RE.split(masked)
    sentences: list[str] = []
    for part in parts:
        restored = part
        for token, original in replacements.items():
            restored = restored.replace(token, original)
        restored = restored.strip()
        if restored and _WORD_RE.search(restored):
            sentences.append(restored)
    return sentences


def tokenize_words(text: str) -> list[str]:
    """Extract word tokens (preserving hyphenated words such as PROCON-SP)."""
    cleaned = _PLACEHOLDER_RE.sub(" ", text)
    return _WORD_RE.findall(cleaned)


def _count_cluster_syllables(cluster: str, after_labiovelar_qg: bool) -> int:
    """Count syllables in a maximal contiguous vowel cluster."""
    n = len(cluster)
    if n == 0:
        return 0
    if n == 1:
        return 1

    i = 0
    syllables = 0

    # Labiovelar semivowel u in qu/gu before a/o/e (e.g. quando, água, freqüente)
    if after_labiovelar_qg and cluster[0] in ("u", "ü") and n >= 2 and cluster[1] not in ("í", "ú"):
        i = 1

    while i < n:
        if i + 1 < n and cluster[i : i + 2] in _FALLING_DIPHTHONGS:
            syllables += 1
            i += 2
        else:
            syllables += 1
            i += 1
    return max(1, syllables)


def _count_single_word_syllables(token: str) -> int:
    w = _LETTERS_ONLY_RE.sub("", token.lower())
    if not w:
        # Pure digits / symbol token (e.g. "2026" or "42")
        return 1 if any(ch.isdigit() for ch in token) else 0

    # Collapse silent 'u' in 'qu'/'gu' before e/é/ê/i/í (not 'ü')
    w = re.sub(r"([qg])u(?=[eéêií])", r"\1", w)

    syllables = 0
    i = 0
    length = len(w)
    while i < length:
        if w[i] in _VOWELS:
            start = i
            while i < length and w[i] in _VOWELS:
                i += 1
            cluster = w[start:i]
            after_qg = start > 0 and w[start - 1] in ("q", "g")
            syllables += _count_cluster_syllables(cluster, after_qg)
        else:
            i += 1

    return max(1, syllables)


def count_syllables_pt(word: str) -> int:
    """Count Portuguese syllables in a word (including hyphenated compounds)."""
    if not word or not word.strip():
        return 0
    parts = [p for p in word.split("-") if p]
    if not parts:
        return 0
    total = sum(_count_single_word_syllables(part) for part in parts)
    return max(1, total)


def flesch_metrics(text: str) -> dict[str, float | int]:
    """Compute Portuguese Flesch Reading Ease metrics for ``text``."""
    sentences = split_sentences(text)
    words = tokenize_words(text)
    total_sentences = len(sentences)
    total_words = len(words)
    if total_sentences == 0 or total_words == 0:
        return {
            "score": 0.0,
            "sentences": 0,
            "words": 0,
            "syllables": 0,
            "asl": 0.0,
            "asw": 0.0,
        }

    total_syllables = sum(count_syllables_pt(w) for w in words)
    asl = total_words / total_sentences
    asw = total_syllables / total_words
    score = 248.835 - 1.015 * asl - 84.6 * asw
    return {
        "score": round(score, 4),
        "sentences": total_sentences,
        "words": total_words,
        "syllables": total_syllables,
        "asl": round(asl, 4),
        "asw": round(asw, 4),
    }


def flesch_pt(text: str) -> float:
    """Return Martins et al. (1996) Portuguese Flesch Reading Ease score."""
    return float(flesch_metrics(text)["score"])
