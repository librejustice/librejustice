"""Reconcile four official source snapshots before treating them as full-text corpora."""

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys

from overlay.ci.annex_inventory import audit_receipts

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
    aliases = {}
    publications = {}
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
        if source in {"federal", "cvm"}:
            publications[identifier] = (doc.get("capture") or {}).get("sha256")
        discovery = doc.get("discovery", {})
        old = discovery.get("id")
        if source == "federal" and old in expected and old != identifier:
            # The register corrects the discovery date; jurisdiction, type,
            # signing year and number still identify the same act.
            pattern = r"(urn:lex:br:federal:[^:]+:\d{4})-\d{2}-\d{2};(\d+)"
            previous = re.fullmatch(pattern, old)
            current = re.fullmatch(pattern, identifier)
            lookup = discovery.get("identity_lookup", {})
            if (previous and current and previous.groups() == current.groups()
                    and lookup.get("url") == "https://legis.senado.leg.br/dadosabertos/legislacao/lista?numero=" + current[2]
                    and re.fullmatch("[0-9a-f]{64}", str(lookup.get("sha256", "")))):
                if old in aliases:
                    gap("ambiguous_discovery_id", old)
                aliases[old] = identifier
        reason = content_gap(doc)
        if doc.get("source_id") != source:
            reason = "wrong_source"
        if reason:
            gap(reason, identifier, doc.get("source_url"))
        else:
            with_text += 1
    for identifier in sorted(aliases.keys() & seen):
        gap("duplicate_discovery_id", identifier)
    for identifier in sorted(expected - seen - aliases.keys()):
        gap("missing_inventory_id", identifier)
    if not expected or not seen:
        gap("empty_inventory")
    if source in {"federal", "cvm"}:
        audit_receipts(source, store / "reports", report.get("annex_inventory"), publications, gap)
    if report.get("pending_annex_checks") or report.get("failed_annex_checks"):
        gap("annex_checks_incomplete")
    count = report.get("inventory_count")
    if (report.get("source_id") != source or report.get("status") != "ok"
            or report.get("store_count") != len(seen)
            or not isinstance(count, int) or count < len(seen)
            or count < prior["inventory_count"]
            or (count > len(seen) and (
                count - len(seen) != prior["inventory_count"] - len(expected)
                or count - len(seen) > prior.get("duplicate", 0) + prior.get("updated", 0)
                or count - len(seen) > report.get("duplicate", 0) + report.get("updated", 0)))
            or report.get("failed") != 0 or report.get("invalid") != 0
            or report.get("missing_core_set") != [] or report.get("full_text") != len(seen)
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
