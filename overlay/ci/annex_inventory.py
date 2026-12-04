"""Verify complete, publication-bound annex audit receipts."""
from collections import Counter
import hashlib
import json


def audit_receipts(source, directory, summary, publications, gap):
    filename = f"{source}-annexes.jsonl"
    if not isinstance(summary, dict) or summary.get("receipts") != filename or not (directory / filename).is_file():
        gap("annex_inventory_unverified")
        return
    seen, statuses = set(), Counter()
    digest = hashlib.sha256()
    with (directory / filename).open("rb") as stream:
        for raw in stream:
            digest.update(raw)
            try:
                item = json.loads(raw)
                identifier = item["id"]
                if (not isinstance(identifier, str) or identifier in seen or identifier not in publications
                        or item["publication_sha256"] != publications[identifier]
                        or item["status"] not in {"complete", "unresolved"}
                        or not isinstance(item["assets"], list) or not isinstance(item["gaps"], list)
                        or bool(item["gaps"]) != (item["status"] == "unresolved")):
                    raise ValueError("Inconsistent annex receipt")
            except (KeyError, ValueError, TypeError):
                gap("invalid_annex_receipt")
                continue
            seen.add(identifier)
            statuses[item["status"]] += 1
            if item["status"] == "unresolved":
                gap("annex_content_unresolved", identifier)
    for missing in sorted(publications.keys() - seen):
        gap("missing_annex_receipt", missing)
    if (summary.get("sha256") != digest.hexdigest() or summary.get("inspected") != len(seen)
            or summary.get("complete_acts") != statuses["complete"]
            or summary.get("unresolved_acts") != statuses["unresolved"]):
        gap("annex_summary_mismatch")
