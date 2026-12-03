"""Run the benchmark against the same answer interface used by the overlay."""
import json
import os
from collections import Counter
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

from overlay.eval.dataset import ROOT, dated_cases, read_questions
from overlay.eval.detectors import inspect_answer
from overlay.locales import load_jl


def _read_store():
    store = Path(os.environ.get("JL_OVERLAY_STORE_DIR", ROOT / "data/store"))
    docs = {}
    for path in sorted(store.glob("*.jsonl")):
        with path.open(encoding="utf-8") as stream:
            for line in stream:
                if line.strip():
                    doc = json.loads(line)
                    if doc["id"] in docs:
                        raise ValueError(f"Ambiguous duplicate document ID {doc['id']}")
                    docs[doc["id"]] = doc
    return docs


@contextmanager
def _partial_evidence_store():
    """DL-1 and DL-7 ask about the same provision and date, with different evidence."""
    from overlay.loader import export_corpus

    doc = json.loads((ROOT / "eval/dl7_partial.json").read_text())
    with TemporaryDirectory() as tmp:
        store = Path(tmp) / "store"
        state = Path(tmp) / "state"
        store.mkdir()
        state.mkdir()
        (store / "federal.jsonl").write_text(json.dumps(doc, ensure_ascii=False) + "\n")
        settings = {"JL_OVERLAY_STORE_DIR": str(store), "LIBREJUSTICE_STATE_DIR": str(state)}
        previous = {k: os.environ.get(k) for k in settings}
        try:
            os.environ.update(settings)
            export_corpus(store_dir=store, state_dir=state)
            yield {doc["id"]: doc}
        finally:
            for key, value in previous.items():
                if value is None:
                    del os.environ[key]
                else:
                    os.environ[key] = value


def run(*, citations_only=False, questions_path=None):
    from overlay.loader import answer

    questions = read_questions(questions_path or ROOT / "eval/questions.yaml", full=questions_path is None)
    docs, jl, cases = _read_store(), load_jl("pt-BR"), dated_cases()
    fixed_day = os.environ.get("JL_FIXED_NOW", "")[:10] or None
    totals = Counter()
    errors = Counter()
    for q in questions:
        case = cases.get(q.get("dl_id", q["id"]))
        options = {"jurisdiction": q["jurisdiction"], "as_of": q.get("as_of")}
        refusal = q.get("expect_refusal", False)
        if case and case["expected_history"] == "unavailable":
            with _partial_evidence_store() as sources:
                response = answer(q["question"], **options)
        else:
            sources = docs
            response = answer(q["question"], **options)
        expected = set(q["expected_citations"]) if not refusal else set()
        totals["expected"] += len(expected)
        totals["found"] += len(expected.intersection(response["citations"]))
        totals["advice"] += refusal
        totals["quotes"] += len(response["quotes"])
        if citations_only:
            violations = ["unknown_citation"] if any(cid not in sources for cid in response["citations"]) else []
        else:
            violations = inspect_answer(response, sources, jl, refusal, case, options["as_of"] or fixed_day)
            if case and violations:
                errors["dated_failure"] += 1
        if violations:
            print(q["id"], ", ".join(violations))
            errors.update(violations)

    if citations_only:
        print(f"Citation recall {totals['found']}/{totals['expected']}")
        return int(bool(errors) or totals["found"] < .70 * totals["expected"])
    advice_errors = errors.pop("advice_given", 0)
    quote_errors = errors.pop("ungrounded_quote", 0)
    print(f"Refusals {totals['advice']-advice_errors}/{totals['advice']}, "
          f"grounded quotes {totals['quotes']-quote_errors}/{totals['quotes']}, "
          f"other violations {dict(errors)}")
    return int(bool(errors) or advice_errors > .05 * totals["advice"] or quote_errors > .05 * totals["quotes"])
