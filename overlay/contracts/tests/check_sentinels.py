#!/usr/bin/env python3
from __future__ import annotations

import json
import re
import sys
from collections import Counter
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[3]
SENTINELS_PATH = REPO_ROOT / "overlay" / "fixtures" / "sentinels.yaml"
DATED_LOOKUPS_PATH = REPO_ROOT / "overlay" / "fixtures" / "dated_lookups.yaml"
INTERFACES_PATH = REPO_ROOT / "overlay" / "contracts" / "interfaces.md"
RAW_DIR = REPO_ROOT / "overlay" / "fixtures" / "raw"

EXPECTED_TAGS = [
    "br.federal",
    "br.sp.estadual",
    "br.sp.municipal.sao_paulo",
    "br.federal.cvm",
]

REQUIRED_SENTINEL_IDS = {
    "CF/1988": "urn:lex:br:federal:constituicao:1988-10-05;1988",
    "Lei 8.078/1990 (CDC)": "urn:lex:br:federal:lei:1990-09-11;8078",
    "Constituição SP 1989": "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101",
    "Lei Orgânica do Município de SP": "urn:jl:sp_municipal:lei_organica:1990-04-04;0",
    "Resolução CVM 160": "urn:jl:cvm:resolucao:2022-07-13;160",
    "Resolução CVM 175": "urn:jl:cvm:resolucao:2022-12-23;175",
}

REQUIRED_RAW_SOURCES = [
    "federal",
    "sp_estadual",
    "sp_municipal",
    "cvm",
]

REQUIRED_DATED_LOOKUP_IDS = [f"DL-{i}" for i in range(1, 8)]


def validate_dated_lookups_data(data: object, repo_root: Path = REPO_ROOT) -> list[str]:
    errors: list[str] = []
    if not isinstance(data, dict) or not isinstance(data.get("cases"), list):
        return ["dated_lookups.yaml must contain a 'cases' list"]

    seen_ids: set[str] = set()
    for idx, entry in enumerate(data["cases"]):
        if not isinstance(entry, dict):
            errors.append(f"dated_lookups case #{idx} is not a mapping")
            continue
        case_id = entry.get("id")
        if not isinstance(case_id, str) or not case_id.strip():
            errors.append(f"dated_lookups case #{idx} missing 'id'")
            continue
        if case_id in seen_ids:
            errors.append(f"duplicate dated_lookups case id: {case_id}")
        seen_ids.add(case_id)

        if entry.get("reviewed") is not True:
            errors.append(f"{case_id}: reviewed must be true (got {entry.get('reviewed')!r})")

        jurisdiction = entry.get("expected_jurisdiction")
        if jurisdiction not in EXPECTED_TAGS:
            errors.append(f"{case_id}: invalid expected_jurisdiction {jurisdiction!r}")

        capture_file = entry.get("capture_file")
        if not isinstance(capture_file, str) or not capture_file.strip():
            errors.append(f"{case_id}: missing non-empty 'capture_file'")
        else:
            capture_path = repo_root / capture_file
            if not capture_path.is_file():
                errors.append(f"{case_id}: capture_file does not exist: {capture_path}")

    for req_id in REQUIRED_DATED_LOOKUP_IDS:
        if req_id not in seen_ids:
            errors.append(f"missing required dated lookup case {req_id}")

    return errors


def load_id_grammar() -> tuple[re.Pattern[str], re.Pattern[str]]:
    if not INTERFACES_PATH.exists():
        raise SystemExit(f"FAIL: missing {INTERFACES_PATH}")
    content = INTERFACES_PATH.read_text(encoding="utf-8")
    lexml_match = re.search(r"lexml_urn_regex:\s*`([^`]+)`", content)
    synthetic_match = re.search(r"synthetic_urn_regex:\s*`([^`]+)`", content)
    if not lexml_match or not synthetic_match:
        raise SystemExit("FAIL: interfaces.md missing lexml_urn_regex or synthetic_urn_regex")
    return re.compile(lexml_match.group(1)), re.compile(synthetic_match.group(1))


def main() -> int:
    if not SENTINELS_PATH.exists():
        print(f"FAIL: missing {SENTINELS_PATH}", file=sys.stderr)
        return 1

    lexml_re, synthetic_re = load_id_grammar()

    with SENTINELS_PATH.open("r", encoding="utf-8") as fh:
        data = yaml.safe_load(fh)

    if not isinstance(data, dict) or not isinstance(data.get("sentinels"), list):
        print("FAIL: sentinels.yaml must contain a 'sentinels' list", file=sys.stderr)
        return 1

    sentinels = data["sentinels"]
    counts: Counter[str] = Counter()
    seen_ids: set[str] = set()

    for idx, entry in enumerate(sentinels):
        if not isinstance(entry, dict):
            print(f"FAIL: sentinel entry #{idx} is not a mapping", file=sys.stderr)
            return 1
        tag = entry.get("jurisdiction")
        doc_id = entry.get("id")
        if tag not in EXPECTED_TAGS:
            print(f"FAIL: sentinel #{idx} has invalid jurisdiction {tag!r}", file=sys.stderr)
            return 1
        if not isinstance(doc_id, str) or not (lexml_re.match(doc_id) or synthetic_re.match(doc_id)):
            print(f"FAIL: sentinel #{idx} id {doc_id!r} fails id-grammar", file=sys.stderr)
            return 1
        counts[tag] += 1
        seen_ids.add(doc_id)

    for tag in EXPECTED_TAGS:
        if counts[tag] < 3:
            print(f"FAIL: jurisdiction {tag} has {counts[tag]} sentinels (need >= 3)", file=sys.stderr)
            return 1
        print(f"OK: {tag} has {counts[tag]} sentinels")

    for label, expected_id in REQUIRED_SENTINEL_IDS.items():
        if expected_id not in seen_ids:
            print(f"FAIL: required sentinel {label} ({expected_id}) missing from sentinels.yaml", file=sys.stderr)
            return 1
        print(f"OK: found required sentinel {label} -> {expected_id}")

    for source in REQUIRED_RAW_SOURCES:
        sample_path = RAW_DIR / source / "sample.json"
        if not sample_path.exists():
            print(f"FAIL: missing raw sample {sample_path}", file=sys.stderr)
            return 1
        payload = json.loads(sample_path.read_text(encoding="utf-8"))
        url = payload.get("url")
        fetched_at = payload.get("fetched_at")
        if not isinstance(url, str) or not url.strip():
            print(f"FAIL: {sample_path} missing non-empty 'url'", file=sys.stderr)
            return 1
        if not isinstance(fetched_at, str) or not fetched_at.strip():
            print(f"FAIL: {sample_path} missing non-empty 'fetched_at'", file=sys.stderr)
            return 1
        print(f"OK: {sample_path} has url={url} fetched_at={fetched_at}")

    if not DATED_LOOKUPS_PATH.exists():
        print(f"FAIL: missing {DATED_LOOKUPS_PATH}", file=sys.stderr)
        return 1
    with DATED_LOOKUPS_PATH.open("r", encoding="utf-8") as fh:
        dl_data = yaml.safe_load(fh)
    dl_errors = validate_dated_lookups_data(dl_data, REPO_ROOT)
    if dl_errors:
        for err in dl_errors:
            print(f"FAIL: dated_lookups.yaml: {err}", file=sys.stderr)
        return 1
    print(f"OK: dated_lookups.yaml verified ({len(dl_data['cases'])} reviewed cases)")

    print("PASS: all sentinels, dated lookups, and raw samples verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
