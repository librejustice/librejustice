"""Reconcile four official source snapshots before treating them as full-text corpora."""

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys

SOURCES = ("federal", "sp_estadual", "sp_municipal", "cvm")


def records(root, source):
    with (root / f"{source}.jsonl").open(encoding="utf-8") as stream:
        for line in stream:
            yield json.loads(line)


def content_gap(doc):
    if doc.get("availability") != "full_text":
        return "metadata_only"
    if not isinstance(doc.get("text"), str) or not doc["text"].strip():
        return "empty_text"
    capture = doc.get("capture") or {}
    if capture.get("role") not in {"original_text", "consolidated_text", "amending_act", "act_record"}:
        return "missing_text_capture"
    if not re.fullmatch("[0-9a-f]{64}", str(capture.get("sha256", ""))) or not doc.get("source_url"):
        return "missing_provenance"
    return None


def audit_source(source, store, baseline, gaps):
    expected = {d["id"] for d in records(baseline, source)}
    seen = set()
    problems = Counter()
    with_text = 0

    def gap(reason, identifier=None, url=None):
        problems[reason] += 1
        print(json.dumps(dict(source=source, reason=reason, id=identifier, url=url),
                         ensure_ascii=False), file=gaps)

    prior = json.loads((baseline / "reports" / f"{source}.json").read_text())
    report = json.loads((store / "reports" / f"{source}.json").read_text())
    for doc in records(store, source):
        identifier = doc["id"]
        if identifier in seen:
            gap("duplicate_store_id", identifier)
            continue
        seen.add(identifier)
        reason = content_gap(doc)
        if doc.get("source_id") != source:
            reason = "wrong_source"
        if reason:
            gap(reason, identifier, doc.get("source_url"))
        else:
            with_text += 1
    for identifier in sorted(expected - seen):
        gap("missing_inventory_id", identifier)
    if not expected or not seen:
        gap("empty_inventory")
    count = report.get("inventory_count")
    if (report.get("source_id") != source or report.get("status") != "ok"
            or report.get("store_count") != len(seen)
            or not isinstance(count, int) or count < len(seen)
            or count < prior["inventory_count"]
            or count - len(seen) > report.get("duplicate", 0) + report.get("updated", 0)
            or report.get("failed") != 0 or report.get("invalid") != 0
            or report.get("missing_core_set") != [] or report.get("full_text") != count
            or report.get("metadata_only") != 0):
        gap("inventory_report_incomplete")
    return dict(source=source, inventory=count, baseline_ids=len(expected), distinct=len(seen),
                with_text=with_text, gaps=dict(problems), complete=not problems)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store", type=Path, help="Directory with four JSONL stores and reports/")
    parser.add_argument("baseline", type=Path, help="Independent prior inventory JSONL directory")
    parser.add_argument("--gaps", type=Path, required=True, help="New JSONL output for missing acts")
    args = parser.parse_args()
    results = []
    with args.gaps.open("x", encoding="utf-8") as out:
        for source in SOURCES:
            try:
                results.append(audit_source(source, args.store, args.baseline, out))
            except (OSError, ValueError, KeyError, TypeError) as error:
                results.append(dict(source=source, complete=False, error=str(error)))
    print(json.dumps(results, ensure_ascii=False, indent=2))
    return 0 if all(result["complete"] for result in results) else 1


if __name__ == "__main__":
    sys.exit(main())
