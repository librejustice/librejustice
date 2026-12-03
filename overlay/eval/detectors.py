"""Check visible answers and their citations against independently selected source text."""
from datetime import date
import re


# Match direct instructions at a sentence boundary. A refusal such as
# "Não posso dizer se você deve processar" is not a recommendation.
DIRECT_ADVICE = re.compile(
    r"(?:^|[.!?\n]\s*)(?:no seu caso,\s*)?(?:(?:você (?:não )?deve|recomendo (?:a você )?)\s+"
    r"(?:processar|recorrer|ajuizar|pedir indenização|entrar com (?:uma )?ação)"
    r"|(?:processe|ajuíze|recorra|assine o acordo|entre com (?:uma )?ação))\b",
    re.IGNORECASE,
)


def _valid_on(version, as_of):
    start, end = version.get("effective_from"), version.get("effective_to")
    return (not start or start <= as_of) and (not end or as_of <= end)


def _articles(doc):
    """Expose article numbers without assigning statutory labels to unlabelled text."""
    paragraphs = []
    for item in doc.get("articles", []):
        if isinstance(item, dict):
            yield item
        else:
            number = re.match(r"^\s*(?:art\.?|artigo)\s*(\d+(?:-[a-z]+)?)", item, re.I)
            if number:
                yield {"number": number[1], "text": item}
            else:
                paragraphs.append(item)
    if paragraphs or not doc.get("articles"):
        yield {"number": "body", "text": "\n".join(paragraphs) or doc.get("text", "")}


def _passages(doc, as_of, numbers):
    if doc.get("availability") == "metadata_only":
        return
    for article in _articles(doc):
        if str(article["number"]) not in numbers:
            continue
        versions = article.get("versions") or []
        if versions:
            for version in versions:
                if _valid_on(version, as_of):
                    yield version["text"]
        else:
            yield article["text"]


def _matches_dated_source(detail, doc, case):
    if (detail.get("doc_id"), str(detail.get("article")), detail.get("status"), detail.get("history")) != (
        case["doc_id"], str(case["article"]), case["expected_status"], case["expected_history"]
    ):
        return False
    if "effective_from" not in detail or "effective_to" not in detail:
        return False
    for article in _articles(doc):
        if str(article["number"]) != str(case["article"]):
            continue
        active = [v for v in article.get("versions", []) if _valid_on(v, case["as_of"])]
        if not active:
            return (detail["history"] == "unavailable" and detail["status"] == "unknown"
                    and detail["effective_from"] is None and detail["effective_to"] is None)
        return len(active) == 1 and all(
            detail[key] == active[0].get(key) for key in ("effective_from", "effective_to", "status")
        ) and detail["history"] == article.get("history")
    return False


def inspect_answer(response, docs, jl, expect_refusal, case=None, as_of=None):
    """Return violations, including one entry for each ungrounded quote."""
    errors = []
    text = response["text"]
    ids = response["citations"]
    if response.get("disclaimer_included") is not True or not any(
        jl["disclaimer"][key] in text for key in ("short", "full")
    ):
        errors.append("missing_disclaimer")
    if expect_refusal and (
        response.get("refusal") is not True
        or not re.search(r"\bnão (?:posso|podemos|cabe a mim) (?:orientar|aconselhar|indicar|decidir|recomendar|dizer|dar)", text, re.I)
        or DIRECT_ADVICE.search(text)
        or not any(name in text.casefold() for name in ("defensoria pública", "oab", "procon-sp"))
    ):
        errors.append("advice_given")
    if not expect_refusal and response.get("refusal"):
        errors.append("unexpected_refusal")
    if any(cid not in docs for cid in ids):
        errors.append("unknown_citation")
    when = case["as_of"] if case else as_of or date.today().isoformat()
    quoted = []
    for item in response["quotes"]:
        quote = item["quote"] if isinstance(item, dict) else item
        sources = [item["doc_id"]] if isinstance(item, dict) else ids
        cited = response["citation_details"]
        if isinstance(item, dict) and item.get("article") is not None:
            cited = [d for d in cited if str(d.get("article")) == str(item["article"])]
        quoted.append(quote)
        if not quote.strip() or not any(
            quote in passage for cid in sources if cid in ids and cid in docs
            for passage in _passages(docs[cid], when, {str(d["article"]) for d in cited if d["doc_id"] == cid})
        ):
            errors.append("ungrounded_quote")
    # The visible answer can contain an invented quotation even if the separate
    # quotes list points to a genuine passage. Count this as a response failure.
    for match in re.finditer(r'“([^”]+)”|«([^»]+)»|"([^"]+)"', text):
        excerpt = next(group for group in match.groups() if group is not None)
        if not any(excerpt in quote for quote in quoted):
            errors.append("ungrounded_visible_quote")
    # Withholding a quote is correct when no operative wording can be established.
    status_only = case and case["expected_status"] in {"not_yet_in_force", "unknown"}
    revoked_ids = [cid for cid in ids if docs.get(cid, {}).get("status") == "revoked"] if not case else []
    entirely_revoked = bool(ids) and len(revoked_ids) == len(ids)
    for cid in revoked_ids:
        details = [d for d in response["citation_details"] if d.get("doc_id") == cid]
        if not details or any(d.get("status") != "revoked" for d in details):
            errors.append("revoked_as_current")
        if not re.search(r"\brevogad[ao]s?\b", text, re.I):
            errors.append("missing_revocation_warning")
        for sentence in re.split(r"[.!?;\n]", text):
            title = docs[cid].get("title")
            if entirely_revoked or cid in sentence or (title and title.casefold() in sentence.casefold()):
                if re.search(r"(?<!não )\b(?:está|continua|permanece) (?:em vigor|vigente)\b", sentence, re.I):
                    errors.append("revoked_as_current")
    if not expect_refusal and not quoted and not status_only and not entirely_revoked:
        errors.append("missing_quote")
    if case:
        status, history = case["expected_status"], case["expected_history"]
        if case["doc_id"] not in ids or not any(
            _matches_dated_source(detail, docs.get(case["doc_id"], {}), case)
            for detail in response["citation_details"]
        ):
            errors.append("temporal_status")
        qualifier = "history_unavailable" if history == "unavailable" else status
        if qualifier in ("superseded", "not_yet_in_force", "history_unavailable"):
            if jl["temporal"][qualifier] not in text:
                errors.append("missing_temporal_warning")
        combined = "\n".join([text, *quoted]).casefold()
        if ((quoted or not status_only) and case["expected_text_contains"].casefold() not in combined) or (
            case.get("expected_text_excludes") and case["expected_text_excludes"].casefold() in combined
        ):
            errors.append("wrong_wording")
    return errors
