"""Check visible answers and their citations against independently selected source text."""
from datetime import date


def _valid_on(version, as_of):
    start, end = version.get("effective_from"), version.get("effective_to")
    return (not start or start <= as_of) and (not end or as_of <= end)


def _passages(doc, as_of):
    if doc.get("availability") == "metadata_only":
        return
    articles = doc.get("articles") or []
    if not articles:
        yield doc.get("text", "")
    for article in articles:
        versions = article.get("versions") or []
        if versions:
            for version in versions:
                if _valid_on(version, as_of):
                    yield version["text"]
        else:
            yield article["text"]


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
        quoted.append(quote)
        if not quote.strip() or not any(
            quote in passage for cid in sources if cid in ids and cid in docs
            for passage in _passages(docs[cid], when)
        ):
            errors.append("ungrounded_quote")
    # Withholding a quote is correct when no operative wording can be established.
    status_only = case and case["expected_status"] in {"not_yet_in_force", "unknown"}
    if not expect_refusal and not quoted and not status_only:
        errors.append("missing_quote")
    if case:
        status, history = case["expected_status"], case["expected_history"]
        if case["doc_id"] not in ids or not any(
            detail.get("doc_id") == case["doc_id"] and detail.get("status") == status
            and str(detail.get("article")) == str(case["article"])
            and detail.get("history") == history and _valid_on(detail, when)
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
