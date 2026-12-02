from __future__ import annotations

import importlib
import json
import re
import sys
from collections.abc import Iterable
from pathlib import Path
from typing import Any

import jsonschema
import yaml

from overlay.ingest.core.store import JsonlStore, resolve_store_dir

REPO_ROOT = Path(__file__).resolve().parents[3]
CONTRACTS_DIR = REPO_ROOT / "overlay" / "contracts"
MANIFESTS_DIR = REPO_ROOT / "overlay" / "manifests"

MANIFEST_SCHEMA_PATH = CONTRACTS_DIR / "source-manifest.schema.json"
DOCUMENT_SCHEMA_PATH = CONTRACTS_DIR / "normalized-document.schema.json"
INTERFACES_PATH = CONTRACTS_DIR / "interfaces.md"

_DATE_RE = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")
_SLUG_RE = re.compile(r"[a-z0-9_]+")


class IngestError(Exception):
    """Base error for shared overlay ingestion failures."""


class ParserNotFoundError(IngestError):
    """Raised when a manifest parser cannot be resolved."""


def _load_json(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as fh:
        return json.load(fh)


def _load_id_grammar_regexes() -> tuple[re.Pattern[str], re.Pattern[str]]:
    content = INTERFACES_PATH.read_text(encoding="utf-8")
    lexml_match = re.search(r"lexml_urn_regex:\s*`([^`]+)`", content)
    synthetic_match = re.search(r"synthetic_urn_regex:\s*`([^`]+)`", content)
    if not lexml_match or not synthetic_match:
        raise IngestError(f"Could not extract id-grammar regexes from {INTERFACES_PATH}")
    return re.compile(lexml_match.group(1)), re.compile(synthetic_match.group(1))


def _is_valid_urn(doc_id: Any, lexml_re: re.Pattern[str], synthetic_re: re.Pattern[str]) -> bool:
    if not isinstance(doc_id, str) or not doc_id:
        return False
    return bool(lexml_re.fullmatch(doc_id) or synthetic_re.fullmatch(doc_id))


def resolve_manifest_path(
    manifest_path: str | Path | None = None,
    source_id: str | None = None,
) -> Path:
    if manifest_path is not None:
        candidate = Path(manifest_path)
        if candidate.exists():
            return candidate
        repo_candidate = REPO_ROOT / candidate
        if repo_candidate.exists():
            return repo_candidate
        return candidate
    if source_id is not None:
        return MANIFESTS_DIR / f"{source_id}.yaml"
    raise IngestError("Either manifest_path or source_id must be provided")


def load_and_validate_manifest(
    path: Path,
    lexml_re: re.Pattern[str],
    synthetic_re: re.Pattern[str],
) -> dict[str, Any]:
    if not path.exists():
        raise IngestError(f"Manifest file not found: {path}")
    try:
        data = yaml.safe_load(path.read_text(encoding="utf-8"))
    except yaml.YAMLError as exc:
        raise IngestError(f"Invalid manifest YAML in {path}: {exc}") from exc
    if not isinstance(data, dict):
        raise IngestError(f"Manifest must be a YAML mapping: {path}")

    manifest_schema = _load_json(MANIFEST_SCHEMA_PATH)
    try:
        jsonschema.validate(instance=data, schema=manifest_schema)
    except jsonschema.ValidationError as exc:
        raise IngestError(f"Manifest schema validation error in {path}: {exc.message}") from exc

    if not _SLUG_RE.fullmatch(data["source_id"]):
        raise IngestError(f"Manifest validation error: invalid source_id {data['source_id']!r}")
    if not _SLUG_RE.fullmatch(data["parser"]):
        raise IngestError(f"Manifest validation error: invalid parser {data['parser']!r}")

    for core_id in data.get("core_set", []):
        if not _is_valid_urn(core_id, lexml_re, synthetic_re):
            raise IngestError(
                f"Manifest validation error: invalid core_set ID {core_id!r}"
            )
    return data


def resolve_parser(parser_name: str) -> Any:
    if not isinstance(parser_name, str) or not _SLUG_RE.fullmatch(parser_name):
        raise ParserNotFoundError(f"Unknown parser {parser_name!r}: invalid parser name")

    candidates = [
        f"overlay.ingest.parsers.{parser_name}",
        f"overlay.ingest.parsers.{parser_name}.parser",
    ]
    if parser_name == "fixture_stub":
        candidates.append("overlay.ingest.core.testdata.fixture_stub_parser")

    for module_name in candidates:
        try:
            module = importlib.import_module(module_name)
        except ModuleNotFoundError as exc:
            if exc.name and module_name.startswith(exc.name):
                continue
            raise ParserNotFoundError(
                f"Failed to import parser '{parser_name}' ({module_name}): {exc}"
            ) from exc
        if callable(getattr(module, "parse", None)):
            return module

    raise ParserNotFoundError(
        f"Unknown parser '{parser_name}': expected overlay.ingest.parsers.{parser_name} "
        "exposing parse(raw_input, manifest)"
    )


def _resolve_url_or_raw_input(
    manifest: dict[str, Any],
    raw_input: Path | str | bytes | Iterable[Any] | None,
) -> Path | str | bytes | Iterable[Any]:
    if raw_input is not None:
        if isinstance(raw_input, str):
            p = Path(raw_input)
            if p.exists():
                return p
            repo_p = REPO_ROOT / raw_input
            if repo_p.exists():
                return repo_p
        return raw_input

    url = str(manifest["url"])
    if url.startswith("file:///"):
        path = Path(url[len("file://") :])
        if not path.exists():
            raise IngestError(f"Source file not found: {path}")
        return path
    for prefix in ("file://", "fixture://"):
        if url.startswith(prefix):
            rel = url[len(prefix) :]
            candidate = Path(rel)
            path = candidate if candidate.exists() else REPO_ROOT / rel
            if not path.exists():
                raise IngestError(f"Source file not found: {path} (from {url})")
            return path
    return url


def _resolve_index_count(manifest: dict[str, Any], parser_mod: Any) -> int | None:
    count_fn = getattr(parser_mod, "count_index", None)
    if callable(count_fn):
        try:
            counted = count_fn(manifest)
            if isinstance(counted, int) and not isinstance(counted, bool) and counted > 0:
                return counted
        except (OSError, ValueError, TypeError, RuntimeError) as exc:
            print(f"WARNING: count_index failed: {exc}", file=sys.stderr)

    query = manifest.get("index_count_query")
    if isinstance(query, dict):
        for key in ("expected_count", "index_count", "count", "total"):
            val = query.get(key)
            if isinstance(val, int) and not isinstance(val, bool) and val > 0:
                return val
    return None


def _base_report(
    *,
    source_id: str | None = None,
    licence_status: str | None = None,
    invalid_ratio_threshold: float = 0.0,
) -> dict[str, Any]:
    return {
        "source_id": source_id,
        "status": "error",
        "total": 0,
        "valid": 0,
        "invalid": 0,
        "duplicate": 0,
        "new": 0,
        "updated": 0,
        "store_count": 0,
        "non_consolidated_count": 0,
        "non_consolidated": 0,
        "core_set_total": 0,
        "core_set_present": 0,
        "missing_core_set": [],
        "core_set_coverage": 0.0,
        "index_count": None,
        "coverage_ratio": None,
        "invalid_ratio": 0.0,
        "invalid_ratio_threshold": float(invalid_ratio_threshold),
        "licence_status": licence_status,
        "licence_warning": licence_status == "unverified",
        "errors": [],
    }


def _validate_document(
    doc: Any,
    validator: jsonschema.Draft202012Validator,
    lexml_re: re.Pattern[str],
    synthetic_re: re.Pattern[str],
) -> str | None:
    if not isinstance(doc, dict):
        return f"Document must be a JSON object, got {type(doc).__name__}"

    errors = sorted(validator.iter_errors(doc), key=lambda err: list(err.path))
    if errors:
        first = errors[0]
        loc = ".".join(str(part) for part in first.path) or "<root>"
        return f"Schema error at {loc}: {first.message}"

    if not _is_valid_urn(doc.get("id"), lexml_re, synthetic_re):
        return f"Invalid ID grammar (strict fullmatch failed): {doc.get('id')!r}"

    date_val = doc.get("date")
    if not isinstance(date_val, str) or not _DATE_RE.fullmatch(date_val):
        return f"Invalid date format (expected YYYY-MM-DD): {date_val!r}"

    return None


def run_ingest(
    *,
    manifest_path: str | Path | None = None,
    source_id: str | None = None,
    store_dir: str | Path | None = None,
    raw_input: Path | str | bytes | Iterable[Any] | None = None,
) -> tuple[int, dict[str, Any]]:
    """Run manifest-driven ingestion and return (exit_code, report_dict)."""
    lexml_re, synthetic_re = _load_id_grammar_regexes()

    try:
        resolved_manifest = resolve_manifest_path(manifest_path=manifest_path, source_id=source_id)
        manifest = load_and_validate_manifest(resolved_manifest, lexml_re, synthetic_re)
    except IngestError as exc:
        report = _base_report(source_id=source_id)
        report["errors"].append(str(exc))
        return 1, report

    src_id = str(manifest["source_id"])
    licence_status = str(manifest["licence_status"])
    threshold = float(manifest["invalid_ratio_threshold"])
    core_set = list(manifest.get("core_set", []))

    report = _base_report(
        source_id=src_id,
        licence_status=licence_status,
        invalid_ratio_threshold=threshold,
    )
    report["core_set_total"] = len(core_set)
    report["missing_core_set"] = list(core_set)

    if licence_status == "restricted":
        report["errors"].append(
            f"Refusing ingest for source '{src_id}': licence_status is 'restricted'"
        )
        return 2, report

    if licence_status == "unverified":
        print(
            f"WARNING: licence_status is 'unverified' for source '{src_id}'",
            file=sys.stderr,
        )

    try:
        parser_mod = resolve_parser(str(manifest["parser"]))
    except IngestError as exc:
        report["errors"].append(str(exc))
        return 1, report

    try:
        resolved_raw = _resolve_url_or_raw_input(manifest, raw_input)
    except IngestError as exc:
        report["errors"].append(str(exc))
        return 1, report

    doc_schema = _load_json(DOCUMENT_SCHEMA_PATH)
    validator = jsonschema.Draft202012Validator(doc_schema)
    resolved_store_dir = resolve_store_dir(store_dir)
    store = JsonlStore(src_id, store_dir=resolved_store_dir)

    valid = 0
    invalid = 0
    new_count = 0
    duplicate_count = 0
    updated_count = 0
    parse_error: str | None = None

    try:
        emitted = parser_mod.parse(resolved_raw, manifest)
        for idx, doc in enumerate(emitted):
            err = _validate_document(doc, validator, lexml_re, synthetic_re)
            if err is not None:
                invalid += 1
                doc_id = doc.get("id") if isinstance(doc, dict) else None
                report["errors"].append(f"doc[{idx}] ({doc_id!r}): {err}")
                continue
            valid += 1
            outcome = store.upsert(doc)
            if outcome == "new":
                new_count += 1
            elif outcome == "duplicate":
                duplicate_count += 1
            elif outcome == "updated":
                updated_count += 1
    except Exception as exc:  # noqa: BLE001 — boundary around external parser plugins
        parse_error = f"Parser '{manifest['parser']}' failed for source '{src_id}': {exc}"
        report["errors"].append(parse_error)

    if store.dirty or (valid > 0 and not store.path.exists()):
        store.save()

    total = valid + invalid
    store_docs = store.records()
    store_ids = set(store.ids())
    non_consolidated_count = sum(1 for doc in store_docs if not doc.get("consolidated", False))
    missing_core_set = [cid for cid in core_set if cid not in store_ids]
    core_set_present = len(core_set) - len(missing_core_set)
    core_set_coverage = round(core_set_present / len(core_set), 6) if core_set else 1.0
    index_count = _resolve_index_count(manifest, parser_mod)
    coverage_ratio = (
        round(len(store_docs) / index_count, 6)
        if index_count is not None and index_count > 0
        else None
    )
    invalid_ratio = round(invalid / total, 6) if total > 0 else 0.0

    report.update(
        {
            "total": total,
            "valid": valid,
            "invalid": invalid,
            "duplicate": duplicate_count,
            "new": new_count,
            "updated": updated_count,
            "store_count": len(store_docs),
            "non_consolidated_count": non_consolidated_count,
            "non_consolidated": non_consolidated_count,
            "core_set_total": len(core_set),
            "core_set_present": core_set_present,
            "missing_core_set": missing_core_set,
            "core_set_coverage": core_set_coverage,
            "index_count": index_count,
            "coverage_ratio": coverage_ratio,
            "invalid_ratio": invalid_ratio,
        }
    )

    exit_code = 0
    if parse_error is not None:
        exit_code = 1
    elif total == 0:
        report["errors"].append(f"No documents emitted for source '{src_id}'")
        exit_code = 1
    elif (invalid / total) > threshold:
        report["errors"].append(
            f"Invalid document ratio {invalid / total:.4f} exceeds threshold {threshold:.4f}"
        )
        exit_code = 1

    report["status"] = "ok" if exit_code == 0 else "error"
    store.save_report(report)
    return exit_code, report
