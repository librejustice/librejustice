from __future__ import annotations

import hashlib
import importlib
import json
import re
import sys
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import jsonschema
import yaml

from overlay.ingest.core.store import JsonlStore, now_iso_utc, resolve_store_dir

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


class IncompleteInventoryError(IngestError):
    """Raised when a source inventory is truncated or missing pages."""


@dataclass(frozen=True)
class FailedRecord:
    """Represents a per-record fetch or parse failure reported by an inventory parser."""

    id: str | None = None
    error: str = ""
    source_url: str | None = None


@dataclass
class InventoryResult:
    """Structured inventory parse output carrying declared count, documents, and failures."""

    inventory_count: int | None
    documents: Iterable[Any]
    failures: Iterable[FailedRecord | dict[str, Any] | str] = ()
    # Size of the publisher index, when independently verified during discovery.
    index_count: int | None = None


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


def _manifest_digest(manifest: dict[str, Any]) -> str:
    canonical = json.dumps(manifest, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


def _classify_valid_doc(doc: dict[str, Any]) -> tuple[str, dict[str, Any]]:
    text_val = doc.get("text")
    has_text = isinstance(text_val, str) and bool(text_val.strip())
    stored_doc = dict(doc)
    if doc.get("availability") == "metadata_only" or not has_text:
        stored_doc["availability"] = "metadata_only"
        return "metadata_only", stored_doc
    return "full_text", stored_doc


def _normalize_failure(item: Any) -> dict[str, Any]:
    if isinstance(item, FailedRecord):
        return {
            "id": item.id,
            "error": item.error,
            "source_url": item.source_url,
        }
    if isinstance(item, dict):
        return {
            "id": item.get("id"),
            "error": str(item.get("error") or "ingest failed"),
            "source_url": item.get("source_url"),
        }
    return {
        "id": None,
        "error": str(item),
        "source_url": None,
    }


def _resolve_inventory_count(
    manifest: dict[str, Any],
    parser_mod: Any,
    resolved_raw: Any,
    explicit_inv_count: int | None,
    bucket_sum: int,
) -> int:
    if isinstance(explicit_inv_count, int) and not isinstance(explicit_inv_count, bool):
        return explicit_inv_count

    count_inv_fn = getattr(parser_mod, "count_inventory", None)
    if callable(count_inv_fn):
        counted = count_inv_fn(resolved_raw, manifest)
        if isinstance(counted, int) and not isinstance(counted, bool):
            return counted

    query = manifest.get("index_count_query")
    if isinstance(query, dict):
        inv_val = query.get("inventory_count")
        if isinstance(inv_val, int) and not isinstance(inv_val, bool):
            return inv_val

    return bucket_sum


def _base_report(
    *,
    source_id: str | None = None,
    licence_status: str | None = None,
    invalid_ratio_threshold: float = 0.0,
) -> dict[str, Any]:
    return {
        "source_id": source_id,
        "status": "error",
        "generated_at": now_iso_utc(),
        "total": 0,
        "valid": 0,
        "invalid": 0,
        "duplicate": 0,
        "new": 0,
        "updated": 0,
        "inventory_count": 0,
        "full_text": 0,
        "metadata_only": 0,
        "failed": 0,
        "failed_records": [],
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


def _iter_inventory_stream(
    doc_iter: Iterable[Any],
    fail_iter: Iterable[Any],
) -> Iterable[tuple[str, Any]]:
    for doc in doc_iter:
        yield ("doc", doc)
    for fail in fail_iter:
        yield ("failure", fail)


def run_ingest(
    *,
    manifest_path: str | Path | None = None,
    source_id: str | None = None,
    store_dir: str | Path | None = None,
    raw_input: Path | str | bytes | Iterable[Any] | None = None,
    batch_size: int | None = 100,
    resume: bool = False,
    on_batch_commit: Callable[[int, dict[str, Any]], None] | None = None,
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

    if batch_size is not None and (isinstance(batch_size, bool) or batch_size < 1):
        report["errors"].append(f"Invalid batch_size {batch_size!r}: must be >= 1")
        return 1, report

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
    manifest_digest = _manifest_digest(manifest)

    valid = 0
    invalid = 0
    new_count = 0
    duplicate_count = 0
    updated_count = 0
    full_text = 0
    metadata_only = 0
    failed = 0
    failed_records: list[dict[str, Any]] = []
    committed_docs: list[dict[str, Any]] = []
    pending_docs: list[dict[str, Any]] = []
    failure_start = error_start = 0
    skip_count = 0
    batch_num = 0

    if resume:
        try:
            checkpoint = store.load_checkpoint()
        except (OSError, ValueError, TypeError, json.JSONDecodeError) as exc:
            report["errors"].append(f"Failed to load checkpoint for source '{src_id}': {exc}")
            store.save_report(report)
            return 1, report

        if checkpoint is not None:
            if (
                checkpoint.get("source_id") != src_id
                or checkpoint.get("manifest_digest") != manifest_digest
            ):
                report["errors"].append(
                    f"Checkpoint mismatch for source '{src_id}': manifest does not match saved checkpoint"
                )
                store.save_report(report)
                return 1, report

            committed_docs = list(checkpoint.get("committed_docs", []))
            for cdoc in committed_docs:
                store.upsert(cdoc)

            # The first incremental commit also carries the legacy snapshot forward.
            if not store.has_checkpoint_batches:
                pending_docs.extend(committed_docs)
            if on_batch_commit is None:
                committed_docs.clear()
            counts = checkpoint.get("counts", {})
            valid = int(counts.get("valid", 0))
            invalid = int(counts.get("invalid", 0))
            new_count = int(counts.get("new", 0))
            duplicate_count = int(counts.get("duplicate", 0))
            updated_count = int(counts.get("updated", 0))
            full_text = int(counts.get("full_text", 0))
            metadata_only = int(counts.get("metadata_only", 0))
            failed = int(counts.get("failed", 0))
            failed_records = list(checkpoint.get("failed_records", []))
            report["errors"].extend(str(e) for e in checkpoint.get("errors", []))
            if store.has_checkpoint_batches:
                failure_start = len(failed_records)
                error_start = len(report["errors"])
            skip_count = int(checkpoint.get("committed_count", 0))
            batch_num = int(checkpoint.get("batch_num", 0))
            del checkpoint

    parse_error: str | None = None
    explicit_inv_count: int | None = None
    index_count: int | None = None
    stream_iter: Any = None

    try:
        parse_inv_fn = getattr(parser_mod, "parse_inventory", None)
        if callable(parse_inv_fn):
            inv_res = parse_inv_fn(resolved_raw, manifest)
            if isinstance(inv_res, InventoryResult):
                index_count = inv_res.index_count
                explicit_inv_count = inv_res.inventory_count
                doc_iter = inv_res.documents
                fail_iter = inv_res.failures
            elif isinstance(inv_res, dict):
                index_count = inv_res.get("index_count")
                explicit_inv_count = inv_res.get("inventory_count")
                doc_iter = inv_res.get("documents", inv_res.get("records", ()))
                fail_iter = inv_res.get("failures", ())
            else:
                raise IngestError(
                    f"parse_inventory returned unsupported type: {type(inv_res).__name__}"
                )
        else:
            doc_iter = parser_mod.parse(resolved_raw, manifest)
            fail_iter = ()
        stream_iter = iter(_iter_inventory_stream(doc_iter, fail_iter))
    except Exception as exc:  # noqa: BLE001 — boundary around external parser plugins
        parse_error = f"Parser '{manifest['parser']}' failed for source '{src_id}': {exc}"
        report["errors"].append(parse_error)

    if parse_error is None and stream_iter is not None:
        stream_idx = -1
        while True:
            try:
                kind, item = next(stream_iter)
            except StopIteration:
                break
            except Exception as exc:  # noqa: BLE001 — boundary around external parser plugins
                parse_error = f"Parser '{manifest['parser']}' failed for source '{src_id}': {exc}"
                report["errors"].append(parse_error)
                break

            stream_idx += 1
            if stream_idx < skip_count:
                continue

            if (
                kind == "failure"
                or isinstance(item, FailedRecord)
                or (isinstance(item, dict) and item.get("_ingest_status") == "failed")
            ):
                norm_fail = _normalize_failure(item)
                invalid += 1
                failed += 1
                failed_records.append(norm_fail)
                report["errors"].append(
                    f"item[{stream_idx}] ({norm_fail['id']!r}): {norm_fail['error']}"
                )
            else:
                err = _validate_document(item, validator, lexml_re, synthetic_re)
                if err is not None:
                    doc_id = item.get("id") if isinstance(item, dict) else None
                    src_url = item.get("source_url") if isinstance(item, dict) else None
                    invalid += 1
                    failed += 1
                    failed_records.append({"id": doc_id, "error": err, "source_url": src_url})
                    report["errors"].append(f"doc[{stream_idx}] ({doc_id!r}): {err}")
                else:
                    valid += 1
                    bucket, stored_doc = _classify_valid_doc(item)
                    if bucket == "metadata_only":
                        metadata_only += 1
                    else:
                        full_text += 1
                    outcome = store.upsert(stored_doc)
                    if outcome == "new":
                        new_count += 1
                    elif outcome == "duplicate":
                        duplicate_count += 1
                    elif outcome == "updated":
                        updated_count += 1
                    if batch_size is not None:
                        pending_docs.append(stored_doc)
                        if on_batch_commit is not None:
                            committed_docs.append(stored_doc)

            processed_count = stream_idx + 1
            if (
                batch_size is not None
                and (processed_count - skip_count) > 0
                and (processed_count - skip_count) % batch_size == 0
            ):
                batch_num += 1
                checkpoint_state: dict[str, Any] = {
                    "source_id": src_id,
                    "manifest_digest": manifest_digest,
                    "batch_num": batch_num,
                    "committed_count": processed_count,
                    "counts": {
                        "valid": valid,
                        "invalid": invalid,
                        "new": new_count,
                        "duplicate": duplicate_count,
                        "updated": updated_count,
                        "full_text": full_text,
                        "metadata_only": metadata_only,
                        "failed": failed,
                    },
                }
                batch = {
                    "committed_docs": pending_docs,
                    "failed_records": failed_records[failure_start:],
                    "errors": report["errors"][error_start:],
                }
                store.append_checkpoint(checkpoint_state, batch)
                pending_docs.clear()
                failure_start = len(failed_records)
                error_start = len(report["errors"])
                if on_batch_commit is not None:
                    checkpoint_state.update(
                        committed_docs=list(committed_docs),
                        failed_records=list(failed_records),
                        errors=list(report["errors"]),
                    )
                    on_batch_commit(batch_num, checkpoint_state)

    total = valid + invalid
    bucket_sum = full_text + metadata_only + failed
    inventory_count = bucket_sum
    if parse_error is None:
        try:
            inventory_count = _resolve_inventory_count(
                manifest, parser_mod, resolved_raw, explicit_inv_count, bucket_sum
            )
        except Exception as exc:  # noqa: BLE001 — boundary around external parser plugins
            parse_error = f"Parser '{manifest['parser']}' failed for source '{src_id}': {exc}"
            report["errors"].append(parse_error)

    exit_code = 0
    if parse_error is not None:
        exit_code = 1
    elif total == 0:
        report["errors"].append(f"No documents emitted for source '{src_id}'")
        exit_code = 1
    if parse_error is None and bucket_sum != inventory_count:
        report["errors"].append(
            f"Bucket sum mismatch for source '{src_id}': "
            f"full_text({full_text}) + metadata_only({metadata_only}) + failed({failed}) "
            f"!= inventory_count({inventory_count})"
        )
        exit_code = 1
    if total > 0 and (invalid / total) > threshold:
        report["errors"].append(
            f"Invalid document ratio {invalid / total:.4f} exceeds threshold {threshold:.4f}"
        )
        exit_code = 1

    if exit_code == 0:
        if store.dirty or (valid > 0 and not store.path.exists()):
            store.save()
        store.clear_checkpoint()
    else:
        store.load()

    store_docs = store.records()
    store_ids = set(store.ids())
    non_consolidated_count = sum(1 for doc in store_docs if not doc.get("consolidated", False))
    missing_core_set = [cid for cid in core_set if cid not in store_ids]
    core_set_present = len(core_set) - len(missing_core_set)
    core_set_coverage = round(core_set_present / len(core_set), 6) if core_set else 1.0
    if not isinstance(index_count, int) or isinstance(index_count, bool) or index_count < 0:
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
            "inventory_count": inventory_count,
            "full_text": full_text,
            "metadata_only": metadata_only,
            "failed": failed,
            "failed_records": failed_records,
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

    report["status"] = "ok" if exit_code == 0 else "error"
    store.save_report(report)
    return exit_code, report
