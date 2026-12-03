from __future__ import annotations

import gzip
import json
import tarfile
import zlib
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import (
    FailedRecord,
    IncompleteInventoryError,
    InventoryResult,
)
from overlay.ingest.core.store import now_iso_utc

REPO_ROOT = Path(__file__).resolve().parents[4]
DEFAULT_SAMPLE_PATH = REPO_ROOT / "overlay" / "fixtures" / "raw" / "fixture_stub" / "sample.json"


def _resolve_raw_path(raw: str) -> Path:
    if raw.startswith("file:///"):
        return Path(raw[len("file://") :])
    for prefix in ("file://", "fixture://"):
        if raw.startswith(prefix):
            rel = raw[len(prefix) :]
            candidate = Path(rel)
            return candidate if candidate.exists() else REPO_ROOT / rel
    candidate = Path(raw)
    return candidate if candidate.exists() else REPO_ROOT / raw


def _load_tar_payload(path: Path) -> Any:
    json_payloads: list[Any] = []
    try:
        with tarfile.open(path, mode="r:gz") as tf:
            for member in tf.getmembers():
                if not member.isfile():
                    continue
                fh = tf.extractfile(member)
                if fh is None:
                    raise IncompleteInventoryError(
                        f"Missing file content for {member.name} in {path}"
                    )
                raw_bytes = fh.read()
                if member.name.lower().endswith(".json"):
                    json_payloads.append(json.loads(raw_bytes.decode("utf-8")))
    except IncompleteInventoryError:
        raise
    except (
        tarfile.TarError,
        EOFError,
        zlib.error,
        gzip.BadGzipFile,
        UnicodeDecodeError,
        json.JSONDecodeError,
    ) as exc:
        raise IncompleteInventoryError(
            f"Truncated or corrupt archive {path}: {exc}"
        ) from exc

    if not json_payloads:
        raise IncompleteInventoryError(f"No JSON inventory payload found in archive {path}")
    if len(json_payloads) == 1:
        return json_payloads[0]

    combined_records: list[Any] = []
    combined_failures: list[Any] = []
    for sub in json_payloads:
        if isinstance(sub, dict) and "records" in sub:
            combined_records.extend(sub["records"])
            combined_failures.extend(sub.get("failures", []))
        elif isinstance(sub, list):
            combined_records.extend(sub)
        elif isinstance(sub, dict):
            combined_records.append(sub)
    return {"records": combined_records, "failures": combined_failures}


def _load_path_payload(path: Path) -> Any:
    suffixes = "".join(path.suffixes).lower()
    if suffixes.endswith((".tar.gz", ".tgz")):
        return _load_tar_payload(path)
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise IncompleteInventoryError(f"Truncated or invalid JSON in {path}: {exc}") from exc


def _load_payload(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> tuple[Any, bool]:
    """Return (payload, is_streaming_iterable)."""
    if raw_input is None:
        url = manifest.get("url")
        path = _resolve_raw_path(url) if isinstance(url, str) and url else DEFAULT_SAMPLE_PATH
        return _load_path_payload(path), False
    if isinstance(raw_input, Path):
        return _load_path_payload(raw_input), False
    if isinstance(raw_input, bytes):
        try:
            return json.loads(raw_input.decode("utf-8")), False
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            raise IncompleteInventoryError(f"Truncated or invalid JSON bytes: {exc}") from exc
    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if stripped.startswith(("{", "[")):
            try:
                return json.loads(raw_input), False
            except json.JSONDecodeError as exc:
                raise IncompleteInventoryError(f"Truncated or invalid JSON string: {exc}") from exc
        path = _resolve_raw_path(raw_input)
        return _load_path_payload(path), False
    if isinstance(raw_input, dict):
        return raw_input, False
    if isinstance(raw_input, Iterable):
        return raw_input, True
    raise TypeError(f"Unsupported raw_input type: {type(raw_input)!r}")


def _validate_and_extract_payload(payload: Any) -> tuple[int | None, list[Any], list[Any]]:
    if isinstance(payload, dict):
        if payload.get("truncated") is True:
            raise IncompleteInventoryError("Inventory payload marked as truncated")

        expected_pages = (
            payload.get("total_pages")
            if payload.get("total_pages") is not None
            else payload.get("expected_pages")
        )
        if "pages" in payload:
            pages = payload["pages"]
            if not isinstance(pages, list):
                raise IncompleteInventoryError("Invalid 'pages' structure in inventory payload")
            if expected_pages is not None and len(pages) < int(expected_pages):
                raise IncompleteInventoryError(
                    f"Missing results page: received {len(pages)} of {expected_pages} pages"
                )
            seen_page_nums: set[int] = set()
            all_records: list[Any] = []
            all_failures: list[Any] = list(payload.get("failures", []))
            for page in pages:
                if page is None:
                    raise IncompleteInventoryError("Incomplete results page (null) in inventory")
                if isinstance(page, dict):
                    if page.get("truncated") is True or page.get("error"):
                        raise IncompleteInventoryError(
                            f"Incomplete or errored results page in inventory: {page.get('error') or 'truncated'}"
                        )
                    if isinstance(page.get("page"), int):
                        seen_page_nums.add(page["page"])
                    all_records.extend(page.get("records", []))
                    all_failures.extend(page.get("failures", []))
                elif isinstance(page, list):
                    all_records.extend(page)
                else:
                    raise IncompleteInventoryError("Invalid page entry in inventory payload")
            if expected_pages is not None and seen_page_nums:
                missing_nums = set(range(1, int(expected_pages) + 1)) - seen_page_nums
                if missing_nums:
                    raise IncompleteInventoryError(
                        f"Missing results page(s): {sorted(missing_nums)}"
                    )
            if pages and isinstance(pages[-1], dict) and (
                pages[-1].get("has_next") is True or pages[-1].get("next_page")
            ):
                raise IncompleteInventoryError(
                    "Incomplete paginated inventory: trailing next_page/has_next marker"
                )
            explicit_count = payload.get("inventory_count")
            return explicit_count, all_records, all_failures

        if expected_pages is not None and int(expected_pages) > 1:
            raise IncompleteInventoryError(
                f"Missing results page: received 1 of {expected_pages} pages"
            )
        if payload.get("has_next") is True or payload.get("next_page"):
            raise IncompleteInventoryError(
                "Incomplete paginated inventory: missing subsequent results page"
            )

        if "records" in payload:
            return (
                payload.get("inventory_count"),
                list(payload["records"]),
                list(payload.get("failures", [])),
            )
        return payload.get("inventory_count"), [payload], list(payload.get("failures", []))

    if isinstance(payload, list):
        return None, list(payload), []

    raise ValueError("fixture_stub payload must be a JSON object with 'records' or a list")


def _normalize_record(record: Any) -> tuple[bool, Any]:
    """Return (is_failure, normalized_item)."""
    if isinstance(record, dict) and record.get("_ingest_status") == "failed":
        return True, FailedRecord(
            id=record.get("id"),
            error=str(record.get("error") or "fetch failed"),
            source_url=record.get("source_url"),
        )
    if isinstance(record, dict):
        doc = dict(record)
        doc.setdefault("schema_version", "1.0.0")
        doc.setdefault("fetched_at", now_iso_utc())
        return False, doc
    return False, record


def parse_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> InventoryResult:
    """Parse fixture_stub inventory into structured documents, failures, and count."""
    payload, is_streaming = _load_payload(raw_input, manifest)
    if is_streaming:
        docs: list[Any] = []
        failures: list[Any] = []
        for item in payload:
            is_fail, norm = _normalize_record(item)
            if is_fail:
                failures.append(norm)
            else:
                docs.append(norm)
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    explicit_count, raw_records, raw_failures = _validate_and_extract_payload(payload)
    docs = []
    failures = list(raw_failures)
    for rec in raw_records:
        is_fail, norm = _normalize_record(rec)
        if is_fail:
            failures.append(norm)
        else:
            docs.append(norm)

    inv_count = int(explicit_count) if explicit_count is not None else len(docs) + len(failures)
    return InventoryResult(inventory_count=inv_count, documents=docs, failures=failures)


def count_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> int | None:
    """Return the declared or actual inventory count for fixture_stub."""
    return parse_inventory(raw_input, manifest).inventory_count


def parse(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Iterable[dict[str, Any]]:
    """Parse fixture_stub JSON payloads into normalized-document dictionaries."""
    inv = parse_inventory(raw_input, manifest)
    yield from inv.documents
