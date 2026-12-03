from __future__ import annotations

import json
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import FailedRecord, IncompleteInventoryError, InventoryResult
from overlay.ingest.parsers.sp_estadual import alesp
from overlay.ingest.parsers.sp_estadual.alesp import resolve_article_at


def _parse_raw_bytes(
    raw_bytes: bytes,
    manifest: dict[str, Any],
    *,
    source_url: str | None = None,
    source_path: Path | None = None,
    suffix_hint: str = "",
) -> InventoryResult:
    text = raw_bytes.decode("utf-8", errors="replace")
    stripped = text.lstrip()
    hint = suffix_hint.lower()

    if not stripped:
        raise IncompleteInventoryError("Empty sp_estadual input")

    if hint == ".json" or stripped.startswith(("{", "[")):
        try:
            payload = json.loads(text)
        except json.JSONDecodeError as exc:
            raise IncompleteInventoryError(f"Invalid JSON input for sp_estadual: {exc}") from exc
        docs = alesp.parse_sample_json_payload(payload, manifest, raw_bytes=raw_bytes)
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    if hint in {".html", ".htm"} or stripped.lower().startswith(("<!doctype", "<html")):
        doc = alesp.parse_act_html(
            raw_bytes,
            manifest,
            source_url=source_url,
            source_path=source_path,
            allow_partial_html=False,
            discover_siblings=True,
        )
        return InventoryResult(inventory_count=1, documents=[doc], failures=[])

    if hint == ".xml" or stripped.startswith("<"):
        return alesp.parse_alesp_normas_xml(raw_bytes, manifest, source_url=source_url)

    raise ValueError(f"Unsupported input format for sp_estadual parser: {source_path or hint or 'bytes'}")


def _parse_path_inventory(path: Path, manifest: dict[str, Any]) -> InventoryResult:
    if not path.exists():
        raise FileNotFoundError(f"sp_estadual raw input path not found: {path}")
    raw_bytes = path.read_bytes()
    return _parse_raw_bytes(
        raw_bytes,
        manifest,
        source_path=path,
        suffix_hint=path.suffix,
    )


def _resolve_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> InventoryResult:
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            raise ValueError("sp_estadual manifest missing 'url'")
        if url.startswith(("http://", "https://")):
            raw_bytes = alesp._fetch_cached_or_remote(url, kind="xml", manifest=manifest)
            return _parse_raw_bytes(raw_bytes, manifest, source_url=url, suffix_hint=".xml")
        path = alesp.resolve_local_path(url)
        return _parse_path_inventory(path, manifest)

    if isinstance(raw_input, Path):
        return _parse_path_inventory(raw_input, manifest)

    if isinstance(raw_input, bytes):
        return _parse_raw_bytes(raw_input, manifest)

    if isinstance(raw_input, dict):
        docs = alesp.parse_sample_json_payload(raw_input, manifest)
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if not stripped:
            raise IncompleteInventoryError("Empty sp_estadual input string")
        if stripped.startswith(("{", "[")):
            return _parse_raw_bytes(raw_input.encode("utf-8"), manifest, suffix_hint=".json")
        if stripped.lower().startswith(("<!doctype", "<html")):
            return _parse_raw_bytes(raw_input.encode("utf-8"), manifest, suffix_hint=".html")
        if stripped.startswith("<"):
            return _parse_raw_bytes(raw_input.encode("utf-8"), manifest, suffix_hint=".xml")
        if raw_input.startswith(("http://", "https://")):
            kind = "html" if raw_input.lower().endswith((".html", ".htm")) else "xml"
            raw_bytes = alesp._fetch_cached_or_remote(raw_input, kind=kind, manifest=manifest)
            return _parse_raw_bytes(
                raw_bytes,
                manifest,
                source_url=raw_input,
                suffix_hint=f".{kind}",
            )
        path = alesp.resolve_local_path(raw_input)
        return _parse_path_inventory(path, manifest)

    if isinstance(raw_input, Iterable):
        all_docs: list[dict[str, Any]] = []
        all_failures: list[FailedRecord | dict[str, Any] | str] = []
        total_count = 0
        for item in raw_input:
            res = _resolve_inventory(item, manifest)
            item_docs = list(res.documents)
            item_fails = list(res.failures)
            all_docs.extend(item_docs)
            all_failures.extend(item_fails)
            if isinstance(res.inventory_count, int):
                total_count += res.inventory_count
            else:
                total_count += len(item_docs) + len(item_fails)
        return InventoryResult(
            inventory_count=total_count,
            documents=all_docs,
            failures=all_failures,
        )

    raise TypeError(f"Unsupported raw_input type for sp_estadual parser: {type(raw_input)!r}")


def parse(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Iterable[dict[str, Any]]:
    """Parse São Paulo state legislation from ALESP XML/HTML, LexML XML, or sample JSON."""
    res = _resolve_inventory(raw_input, manifest)
    yield from res.documents


def parse_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> InventoryResult:
    """Parse inventory returning InventoryResult(inventory_count, documents, failures)."""
    return _resolve_inventory(raw_input, manifest)


def count_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> int | None:
    """Return exact record count for resolved raw_input (raises IncompleteInventoryError if corrupt/empty)."""
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            return None
        if url.startswith(("http://", "https://")):
            raw_bytes = alesp._fetch_cached_or_remote(url, kind="xml", manifest=manifest)
            return alesp.count_alesp_xml_inventory(raw_bytes)
        path = alesp.resolve_local_path(url)
        return count_inventory(path, manifest)

    if isinstance(raw_input, Path):
        if not raw_input.exists():
            raise FileNotFoundError(f"sp_estadual raw input path not found: {raw_input}")
        raw_bytes = raw_input.read_bytes()
        text = raw_bytes.decode("utf-8", errors="replace").lstrip()
        if not text:
            raise IncompleteInventoryError("Empty sp_estadual input")
        if raw_input.suffix.lower() == ".xml" or (
            raw_input.suffix.lower() not in {".json", ".html", ".htm"} and text.startswith("<")
            and not text.lower().startswith(("<!doctype", "<html"))
        ):
            return alesp.count_alesp_xml_inventory(raw_bytes)
        res = _parse_raw_bytes(raw_bytes, manifest, source_path=raw_input, suffix_hint=raw_input.suffix)
        return res.inventory_count

    if isinstance(raw_input, bytes):
        text = raw_input.decode("utf-8", errors="replace").lstrip()
        if not text:
            raise IncompleteInventoryError("Empty sp_estadual input")
        if text.startswith("<") and not text.lower().startswith(("<!doctype", "<html")):
            return alesp.count_alesp_xml_inventory(raw_input)
        res = _parse_raw_bytes(raw_input, manifest)
        return res.inventory_count

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if not stripped:
            raise IncompleteInventoryError("Empty sp_estadual input")
        if stripped.startswith("<") and not stripped.lower().startswith(("<!doctype", "<html")):
            return alesp.count_alesp_xml_inventory(raw_input.encode("utf-8"))
        if raw_input.startswith(("http://", "https://")):
            kind = "html" if raw_input.lower().endswith((".html", ".htm")) else "xml"
            raw_bytes = alesp._fetch_cached_or_remote(raw_input, kind=kind, manifest=manifest)
            if kind == "xml":
                return alesp.count_alesp_xml_inventory(raw_bytes)
            res = _parse_raw_bytes(raw_bytes, manifest, source_url=raw_input, suffix_hint=".html")
            return res.inventory_count
        if not stripped.startswith(("{", "[")) and not stripped.lower().startswith(("<!doctype", "<html")):
            path = alesp.resolve_local_path(raw_input)
            return count_inventory(path, manifest)

    res = _resolve_inventory(raw_input, manifest)
    return res.inventory_count


def count_index(manifest: dict[str, Any]) -> int | None:
    """Return index record count for manifest['url'] (local file or live XML when fetch_acts=True)."""
    url = str(manifest.get("url") or "").strip()
    if not url:
        return None
    if url.startswith(("http://", "https://")):
        query = manifest.get("index_count_query")
        if isinstance(query, dict):
            if not query.get("fetch_acts"):
                exp = query.get("expected_count")
                if isinstance(exp, int) and not isinstance(exp, bool) and exp > 0:
                    return exp
                return None
        try:
            raw_bytes = alesp._fetch_cached_or_remote(url, kind="xml", manifest=manifest)
            return alesp.count_alesp_xml_inventory(raw_bytes)
        except IncompleteInventoryError as exc:
            raise ValueError(str(exc)) from exc

    path = alesp.resolve_local_path(url)
    try:
        return count_inventory(path, manifest)
    except IncompleteInventoryError as exc:
        raise ValueError(str(exc)) from exc
