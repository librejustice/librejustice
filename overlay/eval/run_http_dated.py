"""Verify dated answers and their native article routes on a provisioned API."""
import argparse
import http.client
import json
import os
import re
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.parse import urlencode, urlsplit

from overlay.eval.dataset import ROOT, dated_cases, read_questions
from overlay.eval.detectors import inspect_answer
from overlay.locales import load_jl

# Public paths produced by load-legal-corpus for the pinned documents.
ARTICLE_PATHS = {
    "urn:lex:br:federal:lei:2018-08-14;13709": "lei-n-13-709/52",
    "urn:lex:br;sao.paulo:estadual:lei.complementar:1999-12-29;863": "lei-complementar-n-863/6",
    "urn:jl:sp_municipal:lei:2002-07-17;13392": "lei-n-13-392-de-17-de-julho-de-2002/2-i",
}


def request(base, path, key=None, payload=None, expected=200):
    url = urlsplit(base)
    if url.scheme not in ("http", "https") or not url.hostname:
        raise ValueError("A full HTTP or HTTPS base URL is required")
    connection = http.client.HTTPSConnection if url.scheme == "https" else http.client.HTTPConnection
    client = connection(url.hostname, url.port, timeout=35)
    headers = {"Authorization": "Bearer " + key} if key else {}
    data = None
    if payload:
        data = json.dumps(payload).encode()
        headers["Content-Type"] = "application/json"
    try:
        client.request("POST" if payload else "GET", url.path.rstrip("/") + path, data, headers)
        response = client.getresponse()
        raw = response.read()
        if response.status != expected:
            raise ValueError(f"{path}: expected HTTP {expected}, got {response.status}")
        return json.loads(raw)
    finally:
        client.close()


def validate_native(row, case, source_url, status, start, end):
    for field, value in {
        "number": case["article"], "source_url": source_url, "status": status,
        "valid_from": start, "valid_to": end,
    }.items():
        if row.get(field) != value:
            raise ValueError(f"Native {field}: expected {value!r}, got {row.get(field)!r}")
    text = row["text"].casefold()
    if case["expected_text_contains"].casefold() not in text or (
        case.get("expected_text_excludes") and case["expected_text_excludes"].casefold() in text
    ):
        raise ValueError("Native dated wording disagrees with the frozen case")


def validate_unavailable(row, case, source_url, observed):
    fields = {
        "status": "unknown", "history": "unavailable", "as_of": case["as_of"],
        "observed_on": observed, "source_url": source_url, "number": case["article"],
        "text": None, "valid_from": None, "valid_to": None, "versions": [],
    }
    for field, expected in fields.items():
        if field not in row or row[field] != expected:
            raise ValueError(f"Native unavailable history: {field} must be {expected!r}")
    note = (row.get("note") or "").casefold()
    if not re.search(r"histórico[^.]*\b(?:indisponível|desconhecido|incompleto|incerto)\b", note):
        raise ValueError("Native note fails to disclose that prior history is unavailable")
    if case["expected_text_contains"].casefold() not in note:
        raise ValueError("Native unavailable-history note omits the subject of the observed provision")


def verify_case(base, key, case, question, doc):
    day = case["as_of"]
    reply = request(base, "/api/overlay/answer", payload={
        "question": question, "jurisdiction": case["expected_jurisdiction"], "as_of": day,
    })
    violations = inspect_answer(reply, {doc["id"]: doc}, load_jl(), False, case)
    if violations or reply["citations"] != [doc["id"]] or len(reply["citation_details"]) != 1:
        raise ValueError(f"Answer evidence disagrees: {violations}, citations={reply['citations']}")
    if case["expected_text_contains"].casefold() not in reply["text"].casefold():
        raise ValueError("Visible answer omits the frozen wording or subject")
    if case["expected_status"] in ("not_yet_in_force", "unknown") and reply["quotes"]:
        raise ValueError("Status-only answer supplied an operative quotation")

    path = "/api/norm/br/" + ARTICLE_PATHS[doc["id"]] + "?"
    dated_path = path + urlencode({"as_of": day})
    if case["expected_history"] == "unavailable":
        observed = doc["fetched_at"][:10]
        validate_unavailable(request(base, dated_path, key), case, doc["source_url"], observed)
        # The later source observation remains retrievable through its own dated route.
        row = request(base, path + urlencode({"as_of": observed}), key)
        validate_native(row, case, doc["source_url"], "VIGUEUR", observed, None)
        note = row.get("note") or ""
        if observed not in note or "observa" not in note.casefold():
            raise ValueError("Native record lacks a dated observation note")
    else:
        article = next(a for a in doc["articles"] if a["number"] == case["article"])
        matches = [v for v in article["versions"]
                   if (v["effective_from"] or "") <= day <= (v["effective_to"] or "9999-12-31")]
        if len(matches) != 1 or matches[0]["evidence"] != case["expected_evidence"]:
            raise ValueError("Expected one capture-backed version with the frozen evidence type")
        version = matches[0]
        row = request(base, dated_path, key)
        validate_native(row, case, doc["source_url"], case["expected_status"],
                        version["effective_from"] or "0001-01-01", version["effective_to"])
    print(f"{case['id']} {day} {case['expected_status']} {case['expected_history']} OK")


def main():
    from overlay.ci.prepare_eval_store import prepare

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deployment", choices=("full", "partial"), required=True)
    parser.add_argument("--base-url", default="http://127.0.0.1:3000")
    args = parser.parse_args()
    key = os.environ.get("JL_HTTP_READ_KEY")
    if not key:
        parser.error("Set JL_HTTP_READ_KEY to a read credential for the native article route")
    questions = {q["id"]: q["question"] for q in read_questions(ROOT / "eval/questions.yaml")}
    cases = dated_cases()
    with TemporaryDirectory() as temp:
        if args.deployment == "partial":
            doc = json.loads((ROOT / "eval/dl7_partial.json").read_text())
            documents = {doc["id"]: doc}
        else:
            store = Path(temp) / "store"
            prepare(store)
            documents = {}
            for path in store.glob("*.jsonl"):
                with path.open(encoding="utf-8") as stream:
                    for line in stream:
                        doc = json.loads(line)
                        if doc["id"] in ARTICLE_PATHS:
                            documents[doc["id"]] = doc
        for case_id, case in cases.items():
            if (case["expected_history"] == "unavailable") == (args.deployment == "partial"):
                try:
                    verify_case(args.base_url, key, case, questions[case_id], documents[case["doc_id"]])
                except (ValueError, KeyError, OSError) as exc:
                    parser.exit(1, f"{case_id}: {exc}\n")


if __name__ == "__main__":
    main()
