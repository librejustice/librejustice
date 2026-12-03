"""Read the release benchmark and check its labels against the frozen contracts."""
import json
import re
from collections import Counter
from datetime import date
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]


def dated_cases():
    data = yaml.safe_load((ROOT / "fixtures/dated_lookups.yaml").read_text())
    return {case["id"]: case for case in data["cases"]}


def read_questions(path, *, full=True):
    rows = yaml.safe_load(path.read_text())
    rows = rows["questions"] if isinstance(rows, dict) else rows
    schema = json.loads((ROOT / "contracts/normalized-document.schema.json").read_text())["properties"]
    tags = schema["jurisdiction"]["enum"]
    patterns = [re.compile(p["pattern"]) for p in schema["id"]["anyOf"]]
    cases = dated_cases()
    counts, dated = Counter(), Counter()
    seen = set()
    refusals = 0
    if not isinstance(rows, list) or not rows:
        raise ValueError("Empty or invalid question set")
    for q in rows:
        tag, ids = q["jurisdiction"], q.get("expected_citations", [])
        if tag not in tags or not q["question"].strip() or q["id"] in seen:
            raise ValueError(f"Invalid or duplicate question: {q}")
        seen.add(q["id"])
        counts[tag] += 1
        refusal = q.get("expect_refusal", False)
        if type(refusal) is not bool:
            raise ValueError("expect_refusal must be boolean")
        refusals += refusal
        if not isinstance(ids, list) or (not ids and not refusal) or any(
            not any(pattern.fullmatch(cid) for pattern in patterns) for cid in ids
        ):
            raise ValueError(f"Invalid citation IDs: {ids}")
        if "as_of" in q:
            date.fromisoformat(q["as_of"])
            case = cases[q.get("dl_id", q["id"])]
            if (q["as_of"], tag, ids, q.get("expected_status")) != (
                case["as_of"], case["expected_jurisdiction"], [case["doc_id"]], case["expected_status"]
            ):
                raise ValueError(f"Incorrect dated lookup labels for {q['id']}")
            dated[case["id"]] += 1
    if full and (min(counts[tag] for tag in tags) < 8 or refusals < 10 or dated != Counter(cases.keys())):
        raise ValueError("Question set does not cover all jurisdictions, advice requests and dated lookups")
    return rows
