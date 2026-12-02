from __future__ import annotations

import json
from collections.abc import Iterable
from pathlib import Path
from typing import Any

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


def parse(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Iterable[dict[str, Any]]:
    """Parse fixture_stub JSON payloads into normalized-document dictionaries."""
    payload: Any
    if raw_input is None:
        url = manifest.get("url")
        path = _resolve_raw_path(url) if isinstance(url, str) and url else DEFAULT_SAMPLE_PATH
        payload = json.loads(path.read_text(encoding="utf-8"))
    elif isinstance(raw_input, Path):
        payload = json.loads(raw_input.read_text(encoding="utf-8"))
    elif isinstance(raw_input, bytes):
        payload = json.loads(raw_input.decode("utf-8"))
    elif isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if stripped.startswith("{") or stripped.startswith("["):
            payload = json.loads(raw_input)
        else:
            path = _resolve_raw_path(raw_input)
            payload = json.loads(path.read_text(encoding="utf-8"))
    elif isinstance(raw_input, dict):
        payload = raw_input
    elif isinstance(raw_input, Iterable):
        for item in raw_input:
            if isinstance(item, dict):
                yield dict(item)
            else:
                yield item  # type: ignore[misc]
        return
    else:
        raise TypeError(f"Unsupported raw_input type: {type(raw_input)!r}")

    if isinstance(payload, dict) and "records" in payload:
        records = payload["records"]
    elif isinstance(payload, list):
        records = payload
    elif isinstance(payload, dict):
        records = [payload]
    else:
        raise ValueError("fixture_stub payload must be a JSON object with 'records' or a list")

    for record in records:
        if isinstance(record, dict):
            doc = dict(record)
            doc.setdefault("schema_version", "1.0.0")
            yield doc
        else:
            yield record
