"""Cross-check original federal IDs, attachment bytes and enriched normative passages."""
import argparse
from collections import Counter
import json
from pathlib import Path

from .annexes import digest
from .verify_acquisition import verify


def verify_annexes(baseline, store, archive):
    reports = store / "reports"
    census = {d["id"]: d["availability"] for d in map(json.loads, baseline.open())}
    raw = (reports / "federal-annexes.jsonl").read_bytes()
    receipts = {}
    for item in map(json.loads, raw.splitlines()):
        if item["id"] in receipts:
            raise ValueError("Duplicate act receipt")
        receipts[item["id"]] = item
    summary = json.loads((reports/"federal.json").read_text())["annex_inventory"]
    if digest(raw) != summary["sha256"]:
        raise ValueError("Untrusted federal annex receipt digest")

    def exact(part):
        expected = part["sha256"]
        name = Path("blobs") / expected[:2] / expected
        if str(name) != part["capture_path"]:
            raise ValueError("Untrusted federal capture filename")
        evidence = (archive / name).read_bytes()
        if digest(evidence) != expected or len(evidence) != part["bytes"]:
            raise ValueError("Untrusted federal capture bytes")
        return evidence

    counts = Counter()
    for doc in map(json.loads, (store/"federal.jsonl").open()):
        identity = doc["id"]
        item = receipts.pop(identity)
        if item["publication_sha256"] != doc["capture"]["sha256"] or (item["status"] == "complete") == bool(item["gaps"]):
            raise ValueError("Inconsistent federal receipt")
        base = doc.get("discovery", {}).get("id", identity)
        counts[(census.pop(base), item["status"])] += 1
        passages = {}
        for part in item["assets"]:
            if "sha256" not in part:
                if not item["gaps"]:
                    raise ValueError("Missing attachment bytes on a closed receipt")
                continue
            exact(part)
            for transcript in part.get("transcriptions", []):
                body = exact(transcript).decode().strip()
                passages.setdefault(transcript["sha256"], (part, body))
        for article in doc["articles"]:
            if not isinstance(article, dict) or not article["number"].startswith("anexo-fonte-"):
                continue
            part, body = passages.pop(article["transcription_sha256"])
            if (article["text"] != body or body not in doc["text"] or article["source_sha256"] != part["sha256"]
                    or article["source_url"] != part["source_url"] or article["history"] != "unavailable"):
                raise ValueError("Federal article differs from its attachment")
        if passages:
            raise ValueError("Unindexed federal annex transcript")
        if item.get("gazette_catalogue"):
            exact(item["gazette_catalogue"])
        for part in item.get("collection_sections", []):
            exact(part["section_transcription"])
        for field in ("sources", "assets"):
            for part in item.get("alternate_sources", {}).get(field, []):
                exact(part)
    if receipts or census:
        raise ValueError("Different federal baseline, store and receipt identities")
    if (sum(counts.values()) != summary["inspected"]
            or sum(n for (_, status), n in counts.items() if status == "unresolved") != summary["unresolved_acts"]):
        raise ValueError("Federal annex denominator mismatch")
    return {f"{kind}/{status}": n for (kind,status), n in sorted(counts.items())}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("baseline", "store", "archive", "cache"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    result = verify(args.baseline, args.store/"federal.jsonl", args.cache)
    result["annex_receipts"] = verify_annexes(args.baseline, args.store, args.archive)
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
