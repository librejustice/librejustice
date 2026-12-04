"""Extract a provision and its dated evidence from the local Brazilian corpus."""

import json
import re
import unicodedata
from datetime import date

from overlay.ingest.core.store import now_iso_utc
from .corpus import CONFIG, OVERLAY, SCHEMA, articles, documents, observed_topic

MESSAGES = json.loads((OVERLAY / "locales/pt-BR/jl.json").read_text())["jl"]
STOP = set(
    (
        "a as o os um uma de do dos da das no nos na nas e em por para que qual quais como sobre "
        "art artigo lei onde encontro leio texto numero base esta estao trata dispoe segundo "
        "regula sao paulo estado estadual paulista municipio municipal federal qual era passou reune regras"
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


def subject_line(doc):
    # Official HTML/PDF often opens with institutional and instrument headings.
    # The ementa follows these headings and identifies the regulated subject.
    lines = [part.strip() for part in doc.get("text", "")[:4500].splitlines() if part.strip()]
    opening = ""
    for line in lines[:10]:
        plain = fold(line)
        if re.match(r"^(?:camara dos deputados|centro de documentacao|senado federal|presidencia da republica"
                    r"|subchefia para assuntos|casa civil|ministerio da fazenda)\b", plain):
            continue
        if re.match(r"^(?:decreto(?:-lei)?|lei(?: complementar)?|resolucao(?: cvm)?|instrucao(?: cvm)?|deliberacao(?: cvm)?)\s+(?:n[ºo°.]*\s*)?[0-9]", plain):
            continue
        opening = line
        break
    attribution = (r";|\b(?:de acordo com|nos termos d[oa]|e revoga)\b"
                   r"|,\s*(?:criad[oa]s?|instituíd[oa]s?|previst[oa]s?|definid[oa]s?)"
                   r"(?:,\s*respectivamente,)?\s+(?:pel[oa]s?|n[oa]s?)\s+(?:arts?\.|artigos?|lei|decreto)")
    return re.split(attribution, opening, maxsplit=1, flags=re.I)[0]


def subject_words(opening):
    words = concepts(tokens(opening))
    # Names such as "Código de Navegação e Portos" can also be requested by initials.
    named = r"\b[A-ZÀ-Ý][a-zà-ÿ]+(?:\s+(?:(?:d[aeo]s?|e)\s+)?[A-ZÀ-Ý][a-zà-ÿ]+){1,7}"
    for phrase in re.findall(named, opening):
        initials = "".join(word[0] for word in phrase.split() if word[0].isupper())
        if len(initials) >= 3:
            words.add(fold(initials))
    return words


def requested_kind(text):
    match = re.search(r"\b(emenda constitucional|lei organica|lei complementar|decreto[- ]lei|"
                      r"decreto legislativo|constituicao|resolucao|instrucao|deliberacao|decreto|lei)\b", text)
    if not match:
        return None
    return {"lei organica": "lei_organica"}.get(match[0], re.sub("[- ]", ".", match[0]))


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
    kind = requested_kind(law_reference[0] if law_reference else text)
    amendment_terms = r"\b(?:alter|acrescent|revog|modific|emend|nova redacao)"
    asks_change = re.search(amendment_terms, text) is not None
    wanted_number = law_reference[1].replace(".", "") if law_reference else None
    for doc in documents(
        store_dir, words=words, number=wanted_number, jurisdiction=jurisdiction, kind=kind
    ):
        if jurisdiction and doc["jurisdiction"] != jurisdiction:
            continue
        title_matches = query & concepts(tokens(doc["title"]))
        type_matches = query & concepts(tokens(doc.get("doc_type", "")))
        # The class and regulator already contribute through the title. Mentioning
        # another resolution in an amendment is not a substantive subject match.
        topic = query - type_matches - concepts(tokens(jurisdiction or ""))
        opening = subject_line(doc)
        subject_matches = topic & subject_words(opening)
        amendment = re.match(r"(?:alter[ae]|acrescenta|revoga|modifica|da nova redacao)\b", fold(opening))
        scope_score = 4 if amendment and asks_change else 0
        if amendment and not asks_change:
            # The act being amended can regulate a broader subject than this amendment.
            subject_matches = set()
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
                + (scope_score if subject_matches else 0)
            )
            if score > best_score:
                best, best_score = (doc, article), score
    return best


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
