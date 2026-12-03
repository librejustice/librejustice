"""Extract a provision and its dated evidence from the local Brazilian corpus."""

import json
import re
import unicodedata
from datetime import date

from overlay.ingest.core.store import now_iso_utc
from .corpus import CONFIG, OVERLAY, SCHEMA, articles, documents

MESSAGES = json.loads((OVERLAY / "locales/pt-BR/jl.json").read_text())["jl"]
STOP = set(
    (
        "a as o os um uma de do dos da das no nos na nas e em por para que qual quais como sobre "
        "art artigo lei onde encontro leio texto numero base esta estao trata dispoe segundo "
        "regula sao paulo estado estadual paulista municipio municipal federal qual era passou"
    ).split()
)


def fold(text):
    return "".join(
        c
        for c in unicodedata.normalize("NFKD", text.lower())
        if not unicodedata.combining(c)
    )


def tokens(text):
    return set(re.findall(r"[a-z0-9]+", fold(text))) - STOP


def concepts(words):
    # Match common Portuguese inflections without changing the quoted source.
    return {
        word[:-1] if len(word) > 4 and word.endswith("s") else word for word in words
    }


def subject_words(doc):
    # The ementa (or first article on older records) names the subject of the
    # instrument. Citations in subordinate clauses usually name another law.
    opening = doc.get("text", "").lstrip().partition("\n")[0][:1200]
    opening = re.split(
        r";|\b(?:de acordo com|nos termos d[oa]|e revoga)\b", fold(opening), maxsplit=1
    )[0]
    return concepts(tokens(opening))


def retrieve(question, jurisdiction, store_dir):
    text = fold(question)
    words = tokens(question)
    # Citizens describe the transaction; the provision uses the legal name
    # of the right. Require both distance and withdrawal signals, since a
    # defect claim may concern an online purchase too.
    remote = words & {
        "internet",
        "online",
        "distancia",
        "virtual",
        "telefone",
        "domicilio",
    }
    withdrawal = any(
        word.startswith(("devolv", "devolu", "arrepend", "desisti")) for word in words
    )
    if remote and withdrawal:
        words.update(
            ("desistir", "contrato", "arrependimento", "estabelecimento", "domicilio")
        )
    if "zoneamento" in words:
        words.update(("parcelamento", "ocupacao", "solo"))
    article_num = re.search(
        r"\b(?:art\.?|artigo)\s*(\d+(?:-[a-z]+)?)o?\b(?:,\s*(?:inciso\s+)?([ivxlcdm]+)\b)?",
        text,
    )
    law_reference = re.search(
        r"\b(?:lei(?:[ -]complementar| municipal| estadual| federal)?|decreto(?:-lei)?|"
        r"resolucao(?: cvm)?|instrucao(?: cvm)?)\s+(?:n(?:o|umero)?[.°]?\s*)?([0-9][0-9.]*)",
        text,
    )
    query = concepts(words)
    best = None
    best_score = 0
    wanted_number = law_reference[1].replace(".", "") if law_reference else None
    for doc in documents(
        store_dir, words=words, number=wanted_number, jurisdiction=jurisdiction
    ):
        if jurisdiction and doc["jurisdiction"] != jurisdiction:
            continue
        title_matches = query & concepts(tokens(doc["title"]))
        type_matches = query & concepts(tokens(doc.get("doc_type", "")))
        subject_matches = query & subject_words(doc)
        number = doc["number"].replace(".", "")
        if law_reference and law_reference[1].replace(".", "") != number:
            continue
        number_match = number in re.findall(r"\d+", text.replace(".", ""))
        for article in articles(doc):
            if article_num:
                target = article_num[1]
                if article_num[2]:
                    target += ", " + article_num[2]
                number_pattern = re.escape(target) + r"(?:$|,)"
                if not re.match(number_pattern, fold(article["number"])):
                    continue
            score = (
                len(query & concepts(tokens(article["text"])))
                + 5 * len(title_matches)
                + len(query & concepts(tokens(article.get("title_path", ""))))
                + 5 * len(type_matches)
                + 4 * len(subject_matches)
                + 15 * number_match
            )
            if score > best_score:
                best, best_score = (doc, article), score
    return best


def observed_topic(article):
    # Capture a descriptive noun phrase from the source's enumeration or
    # statement of scope, never the list of obligations that follows it.
    phrase = re.search(
        r"\b(?:seguintes|sujeit[oa]s? (?:aos?|às?|a)(?: seguintes)?|dispõe sobre|trata d[aeo]|estabelece regras para)\s+([^:;.\n]+)",
        article["text"],
        re.IGNORECASE,
    )
    if phrase:
        subject = re.split(
            r"[,()]|\b(?:aplicáveis|previst[oa]s?|disciplinad[oa]s?|que|deverá|será)\b",
            phrase[1],
            maxsplit=1,
            flags=re.IGNORECASE,
        )[0].strip()
        if 1 <= len(subject.split()) <= 8:
            return subject
    return None


def evidence(doc, article, when, historical):
    history = article.get("history", "unavailable")
    detail = dict(
        doc_id=doc["id"],
        article=article["number"],
        history=history,
        effective_from=None,
        effective_to=None,
        status="unknown",
    )
    if "article_key" in article:
        detail["article_key"] = article["article_key"]
        detail["title_path"] = article.get("title_path", "")
    for version in article.get("versions", []):
        if (
            (version.get("effective_from") or "")
            <= when
            <= (version.get("effective_to") or "9999-12-31")
        ):
            for key in ("effective_from", "effective_to", "status"):
                detail[key] = version.get(key)
            return detail, version["text"] if detail["status"] in {
                "in_force",
                "superseded",
            } else None
    if not article.get("versions") and not historical:
        detail["status"] = (
            doc["status"]
            if history == "verified" or doc["status"] == "revoked"
            else "unknown"
        )
        return detail, None if detail["status"] == "revoked" else article["text"]
    if not historical and doc["status"] == "revoked":
        detail["status"] = "revoked"
        return detail, None
    detail["history"] = "unavailable"
    return detail, None


def answer(question, *, jurisdiction=None, as_of=None, store_dir=None):
    if not isinstance(question, str) or not question.strip():
        raise ValueError("question must be nonempty")
    if (
        jurisdiction is not None
        and jurisdiction not in SCHEMA["properties"]["jurisdiction"]["enum"]
    ):
        raise ValueError("unknown jurisdiction")
    today = now_iso_utc()[:10]
    when = today if as_of is None else as_of
    if not isinstance(when, str) or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", when):
        raise ValueError("expected YYYY-MM-DD")
    date.fromisoformat(when)
    result = dict(
        text="",
        citations=[],
        citation_details=[],
        quotes=[],
        lang=CONFIG["locale"],
        refusal=False,
        disclaimer_included=True,
    )
    parts = []
    advice = re.search(
        r"\b(devo|deveria|peticao inicial|(?:minha|uma) peticao|me aconselh\w*|meu caso|minha defesa|"
        r"como (?:posso )?(?:ganho|ganhar|vencer) (?:meu|minha|o meu|a minha)|para ganhar|qual estrategia|posso (?:processar|recorrer)|me diga como (?:entrar|ajuizar)|"
        r"(?:redija|escreva|prepare) (?:minha|meu|uma?)|qual (?:recurso|acao) (?:uso|interponho))\b",
        fold(question),
    )
    if advice:
        result["refusal"] = True
        parts.extend(
            [
                "Não posso orientar sua decisão neste caso.",
                *MESSAGES["referral"].values(),
            ]
        )
    elif match := retrieve(question, jurisdiction, store_dir):
        doc, article = match
        detail, quote = evidence(doc, article, when, when != today)
        result["citations"].append(doc["id"])
        result["citation_details"].append(detail)
        parts.append(f"{doc['title']}, art. {article['number']}.")
        if quote:
            result["quotes"].append({"doc_id": doc["id"], "quote": quote})
            parts.append(quote)
        elif topic := observed_topic(article):
            parts.append(f"A cópia consultada menciona {topic}.")
        if detail["status"] in MESSAGES["temporal"]:
            parts.append(MESSAGES["temporal"][detail["status"]])
        if detail["status"] == "revoked":
            parts.append("Esta norma foi revogada.")
        if detail["history"] == "unavailable":
            parts.append(MESSAGES["temporal"]["history_unavailable"])
    else:
        parts.append(
            "Não encontrei uma norma que responda à pergunta nas fontes disponíveis."
        )
    parts.append(MESSAGES["disclaimer"]["short"])
    result["text"] = "\n\n".join(parts)
    return result
