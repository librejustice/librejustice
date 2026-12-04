#!/usr/bin/env python3
"""Offline integrity verification for raw captures under overlay/fixtures/raw/."""
from __future__ import annotations

import hashlib
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[3]
CAPTURES_PATH = REPO_ROOT / "overlay" / "fixtures" / "captures.yaml"
RAW_DIR = REPO_ROOT / "overlay" / "fixtures" / "raw"

SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
ALLOWED_ROLES = frozenset(
    {"inventory", "act_record", "original_text", "consolidated_text", "amending_act"}
)

REQUIRED_AMENDMENT1_CAPTURES = (
    "overlay/fixtures/raw/federal/lgpd_camara_updated.html",
    "overlay/fixtures/raw/federal/lgpd_republicacao_parcial.html",
    "overlay/fixtures/raw/sp_estadual/lc863_1999_versioned.html",
    "overlay/fixtures/raw/sp_estadual/lc863_1999_original.html",
    "overlay/fixtures/raw/sp_estadual/lc944_2003.html",
    "overlay/fixtures/raw/sp_estadual/alesp_normas_excerpt.xml",
    "overlay/fixtures/raw/sp_municipal/lei13392_2002_consolidated.html",
    "overlay/fixtures/raw/sp_municipal/lei13392_2002_detail.html",
)
ALESP_EXCERPT_PATH = "overlay/fixtures/raw/sp_estadual/alesp_normas_excerpt.xml"


def verify_captures(repo_root: Path = REPO_ROOT) -> list[str]:
    errors: list[str] = []
    captures_path = repo_root / "overlay" / "fixtures" / "captures.yaml"
    raw_dir = repo_root / "overlay" / "fixtures" / "raw"

    if not captures_path.is_file():
        return [f"Missing captures manifest: {captures_path}"]

    with captures_path.open("r", encoding="utf-8") as fh:
        data = yaml.safe_load(fh)

    if not isinstance(data, dict) or not isinstance(data.get("captures"), list):
        return ["captures.yaml must contain a 'captures' list"]

    entries_by_path: dict[str, dict] = {}
    for idx, entry in enumerate(data["captures"]):
        if not isinstance(entry, dict):
            errors.append(f"Capture entry #{idx} is not a mapping")
            continue
        rel_path = entry.get("path")
        if not isinstance(rel_path, str) or not rel_path.strip():
            errors.append(f"Capture entry #{idx} missing non-empty 'path'")
            continue
        if rel_path in entries_by_path:
            errors.append(f"Duplicate capture path in captures.yaml: {rel_path}")
            continue
        entries_by_path[rel_path] = entry

        sha = entry.get("sha256")
        if not isinstance(sha, str) or not SHA256_RE.fullmatch(sha):
            errors.append(f"{rel_path}: invalid or missing lowercase sha256 hex")

        for field in ("media_type", "url", "fetched_at"):
            val = entry.get(field)
            if not isinstance(val, str) or not val.strip():
                errors.append(f"{rel_path}: missing non-empty '{field}'")

        role = entry.get("role")
        if role not in ALLOWED_ROLES:
            errors.append(f"{rel_path}: invalid role {role!r} (expected one of {sorted(ALLOWED_ROLES)})")

        abs_path = (repo_root / rel_path).resolve()
        try:
            abs_path.relative_to(raw_dir.resolve())
        except ValueError:
            errors.append(f"{rel_path}: capture path must reside under {raw_dir}")
            continue

        if not abs_path.is_file():
            errors.append(f"{rel_path}: file missing on disk at {abs_path}")
            continue

        actual_sha = hashlib.sha256(abs_path.read_bytes()).hexdigest()
        if isinstance(sha, str) and actual_sha != sha:
            errors.append(
                f"{rel_path}: sha256 mismatch (recorded={sha}, actual={actual_sha})"
            )

    if raw_dir.is_dir():
        disk_files = sorted(
            p.relative_to(repo_root).as_posix()
            for p in raw_dir.rglob("*")
            if p.is_file()
        )
        for disk_rel in disk_files:
            if disk_rel not in entries_by_path:
                errors.append(f"Unlisted raw file not in captures.yaml: {disk_rel}")
    else:
        errors.append(f"Missing raw fixtures directory: {raw_dir}")

    for req_path in REQUIRED_AMENDMENT1_CAPTURES:
        if req_path not in entries_by_path:
            errors.append(f"Missing required Amendment 1 capture in captures.yaml: {req_path}")

    alesp_entry = entries_by_path.get(ALESP_EXCERPT_PATH)
    if alesp_entry is not None:
        rec_count = alesp_entry.get("record_count")
        if isinstance(rec_count, bool) or not isinstance(rec_count, int) or rec_count <= 0:
            errors.append(f"{ALESP_EXCERPT_PATH}: 'record_count' must be a positive integer")
        else:
            alesp_file = repo_root / ALESP_EXCERPT_PATH
            if alesp_file.is_file():
                try:
                    tree = ET.parse(alesp_file)
                    root = tree.getroot()
                    actual_count = sum(
                        1
                        for el in root.iter()
                        if el.tag.split("}")[-1].lower() == "norma"
                    )
                    if actual_count != rec_count:
                        errors.append(
                            f"{ALESP_EXCERPT_PATH}: XML <norma> count ({actual_count}) "
                            f"does not match record_count ({rec_count})"
                        )
                except ET.ParseError as exc:
                    errors.append(f"{ALESP_EXCERPT_PATH}: invalid XML ({exc})")

    return errors


def main() -> int:
    errors = verify_captures(REPO_ROOT)
    if errors:
        for err in errors:
            print(f"FAIL: {err}", file=sys.stderr)
        return 1

    with CAPTURES_PATH.open("r", encoding="utf-8") as fh:
        data = yaml.safe_load(fh)
    print(f"PASS: verified {len(data['captures'])} capture(s) offline with sha256.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
