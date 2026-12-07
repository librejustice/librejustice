from __future__ import annotations

import json
import urllib.parse
from collections.abc import Iterable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import FailedRecord, IncompleteInventoryError, InventoryResult
from overlay.ingest.parsers.cvm import cvm_sources
from overlay.ingest.parsers.cvm.cvm_sources import resolve_article_at

REPO_ROOT = Path(__file__).resolve().parents[4]


def _resolve_local_path(raw: str) -> Path:
    if raw.startswith("file:///"):
        return Path(raw[len("file://") :])
    for prefix in ("file://", "fixture://"):
        if raw.startswith(prefix):
            rel = raw[len(prefix) :]
            cand = Path(rel)
            return cand if cand.exists() else REPO_ROOT / rel
    cand = Path(raw)
    if cand.exists():
        return cand
    repo_cand = REPO_ROOT / raw
    if repo_cand.exists():
        return repo_cand
    return cand


def _parse_json_item(
    item: dict[str, Any],
    manifest: dict[str, Any],
    *,
    top_url: str,
    top_fetched: str | None,
) -> dict[str, Any]:
    if "id" in item and "source_id" in item and "articles" in item and "capture" in item:
        return dict(item)

    canonical_item = {k: v for k, v in item.items() if k != "fetched_at"}
    raw_bytes = json.dumps(
        canonical_item,
        sort_keys=True,
        ensure_ascii=False,
        separators=(",", ":"),
    ).encode("utf-8")

    source_url = str(item.get("url") or top_url or manifest.get("url") or cvm_sources.CVM_BASE_URL)
    fetched_at = str(item.get("fetched_at") or top_fetched or "").strip() or None
    raw_html = str(item.get("raw_html") or "")
    extracted_text = str(item.get("extracted_text") or "")
    has_consolid = bool(
        item.get("consolidated_docx_url")
        or item.get("consolidated_pdf_url")
        or item.get("consolidated_doc_url")
    )

    return cvm_sources.build_normalized_document(
        raw_bytes=raw_bytes,
        capture_media_type="application/json",
        capture_role="act_record",
        manifest=manifest,
        source_url=source_url,
        fetched_at=fetched_at,
        synthetic_id=(str(item["synthetic_id"]) if item.get("synthetic_id") else None),
        raw_html=raw_html,
        extracted_text=extracted_text,
        has_consolidated_attachment=has_consolid,
    )


def _extract_json_items(payload: Any) -> tuple[list[dict[str, Any]], str, str | None]:
    if isinstance(payload, dict):
        top_url = str(payload.get("url") or "")
        top_fetched = str(payload.get("fetched_at")) if payload.get("fetched_at") else None
        if "items" in payload:
            items = payload["items"]
            if not isinstance(items, list) or len(items) == 0:
                raise IncompleteInventoryError("CVM JSON inventory has empty 'items' list")
            dict_items = [it for it in items if isinstance(it, dict)]
            if not dict_items:
                raise IncompleteInventoryError("CVM JSON inventory 'items' contains no valid objects")
            return dict_items, top_url, top_fetched
        if "records" in payload:
            records = payload["records"]
            if not isinstance(records, list) or len(records) == 0:
                raise IncompleteInventoryError("CVM JSON inventory has empty 'records' list")
            dict_records = [it for it in records if isinstance(it, dict)]
            if not dict_records:
                raise IncompleteInventoryError("CVM JSON inventory 'records' contains no valid objects")
            return dict_records, top_url, top_fetched
        if any(k in payload for k in ("synthetic_id", "raw_html", "extracted_text")) or (
            "id" in payload and "source_id" in payload
        ):
            return [payload], top_url, top_fetched
        raise IncompleteInventoryError("CVM JSON payload missing 'items' or act fields")

    if isinstance(payload, list):
        if len(payload) == 0:
            raise IncompleteInventoryError("CVM JSON inventory list is empty")
        dict_items = [it for it in payload if isinstance(it, dict)]
        if not dict_items:
            raise IncompleteInventoryError("CVM JSON inventory list contains no valid objects")
        return dict_items, "", None

    raise IncompleteInventoryError(f"Unsupported CVM JSON payload type: {type(payload).__name__}")


def _decode_json_text(text: str) -> Any:
    if not text or not text.strip():
        raise IncompleteInventoryError("CVM JSON input is empty")
    try:
        return json.loads(text)
    except json.JSONDecodeError as exc:
        raise IncompleteInventoryError(f"Malformed or truncated CVM JSON: {exc}") from exc


def _parse_json_text(
    text: str,
    manifest: dict[str, Any],
    *,
    default_url: str = "",
) -> list[dict[str, Any]]:
    payload = _decode_json_text(text)
    items, top_url, top_fetched = _extract_json_items(payload)
    return [
        _parse_json_item(
            item,
            manifest,
            top_url=top_url or default_url,
            top_fetched=top_fetched,
        )
        for item in items
    ]


def _parse_local_file(path: Path, manifest: dict[str, Any]) -> InventoryResult:
    if not path.exists():
        raise FileNotFoundError(f"CVM raw input path not found: {path}")

    if path.is_dir():
        docs: list[dict[str, Any]] = []
        for child in sorted(path.iterdir()):
            if child.is_file() and child.suffix.lower() in {".json", ".html", ".htm", ".docx", ".pdf"}:
                res = _parse_local_file(child, manifest)
                docs.extend(res.documents)
        if not docs:
            raise IncompleteInventoryError(f"CVM directory {path} yielded 0 documents")
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    suffix = path.suffix.lower()
    file_uri = path.resolve().as_uri()
    if suffix == ".json":
        text = path.read_text(encoding="utf-8")
        docs = _parse_json_text(text, manifest, default_url=file_uri)
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    raw_bytes = path.read_bytes()
    if suffix == ".docx":
        extracted_text = cvm_sources.extract_text_from_docx_bytes(raw_bytes)
        doc = cvm_sources.build_normalized_document(
            raw_bytes=raw_bytes,
            capture_media_type="application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            capture_role="consolidated_text" if "consolid" in path.name.lower() else "original_text",
            manifest=manifest,
            source_url=file_uri,
            extracted_text=extracted_text,
            has_consolidated_attachment="consolid" in path.name.lower(),
        )
        return InventoryResult(inventory_count=1, documents=[doc], failures=[])

    if suffix == ".pdf":
        if not cvm_sources.is_complete_pdf(raw_bytes):
            raise IncompleteInventoryError(f"Invalid or truncated CVM PDF file: {path}")
        extracted_text = cvm_sources.extract_text_from_pdf_bytes(raw_bytes)
        doc = cvm_sources.build_normalized_document(
            raw_bytes=raw_bytes,
            capture_media_type="application/pdf",
            capture_role="consolidated_text" if extracted_text and "consolid" in path.name.lower() else "act_record",
            manifest=manifest,
            source_url=file_uri,
            extracted_text=extracted_text,
            has_consolidated_attachment="consolid" in path.name.lower(),
        )
        return InventoryResult(inventory_count=1, documents=[doc], failures=[])

    if suffix in {".html", ".htm"}:
        html_text = raw_bytes.decode("utf-8", errors="replace")
        if not cvm_sources.is_complete_html(html_text):
            raise IncompleteInventoryError(f"Truncated or incomplete CVM HTML file: {path}")
        doc = cvm_sources.build_normalized_document(
            raw_bytes=raw_bytes,
            capture_media_type="text/html",
            capture_role="act_record",
            manifest=manifest,
            source_url=file_uri,
            raw_html=html_text,
        )
        return InventoryResult(inventory_count=1, documents=[doc], failures=[])

    raise ValueError(f"Unsupported file format for CVM parser: {path}")


def _resolve_portal_category_urls(manifest: dict[str, Any]) -> list[str]:
    query = manifest.get("index_count_query")
    if isinstance(query, dict):
        cat_urls = query.get("category_urls")
        if isinstance(cat_urls, list) and cat_urls:
            return [str(u) for u in cat_urls if str(u).strip()]
    disc = manifest.get("discovery_sources")
    if isinstance(disc, list):
        cats = [str(u) for u in disc if cvm_sources.is_category_index_url(str(u))]
        if cats:
            return cats
    return list(cvm_sources.CVM_DEFAULT_CATEGORIES)


def _collect_http_act_urls(url: str, manifest: dict[str, Any]) -> tuple[list[str], dict[str, Any] | None]:
    """Return (act_urls, single_act_doc_if_not_index)."""
    if cvm_sources.is_portal_root_url(url):
        all_acts: list[str] = []
        seen: set[str] = set()
        for cat_url in _resolve_portal_category_urls(manifest):
            for act_url in cvm_sources.collect_category_act_urls(cat_url):
                if act_url not in seen:
                    seen.add(act_url)
                    all_acts.append(act_url)
        return all_acts, None

    if cvm_sources.is_category_index_url(url):
        return cvm_sources.collect_category_act_urls(url), None

    # Arbitrary HTTP URL: inspect once to distinguish single act vs custom index page
    path_lower = urllib.parse.urlparse(url).path.lower()
    if path_lower.endswith((".docx", ".pdf")):
        return [url], None

    try:
        raw_bytes = cvm_sources.fetch_bytes_with_retry(url)
    except Exception as exc:
        raise IncompleteInventoryError(f"Failed to fetch CVM URL {url}: {exc}") from exc

    html_text = raw_bytes.decode("utf-8", errors="replace")
    if not cvm_sources.is_complete_html(html_text):
        raise IncompleteInventoryError(f"Truncated or incomplete HTML at {url}")

    acts, next_pages = cvm_sources.extract_index_links(html_text, url)
    _, inline_articles, parsed_html = cvm_sources.extract_articles_from_html(html_text)
    if acts and not parsed_html.h2s and not inline_articles:
        all_acts = list(acts)
        seen = set(all_acts)
        for nxt in next_pages:
            for act_url in cvm_sources.collect_category_act_urls(nxt):
                if act_url not in seen:
                    seen.add(act_url)
                    all_acts.append(act_url)
        return all_acts, None

    doc = cvm_sources.build_normalized_document(
        raw_bytes=raw_bytes,
        capture_media_type="text/html",
        capture_role="act_record",
        manifest=manifest,
        source_url=url,
        raw_html=html_text,
    )
    return [url], doc


def _parse_http_url(url: str, manifest: dict[str, Any]) -> InventoryResult:
    act_urls, single_doc = _collect_http_act_urls(url, manifest)
    if single_doc is not None:
        return InventoryResult(inventory_count=1, documents=[single_doc], failures=[])

    documents: list[dict[str, Any]] = []
    failures: list[FailedRecord] = []
    def fetch_act(act_url: str) -> dict[str, Any] | FailedRecord:
        try:
            return cvm_sources.fetch_and_parse_act_url(act_url, manifest)
        except Exception as exc:
            return FailedRecord(
                id=cvm_sources.derive_act_id_hint(act_url, manifest),
                error=str(exc),
                source_url=act_url,
            )

    with ThreadPoolExecutor(max_workers=4) as pool:
        for result in pool.map(fetch_act, act_urls):
            if isinstance(result, FailedRecord):
                failures.append(result)
            else:
                documents.append(result)

    return InventoryResult(
        inventory_count=len(documents) + len(failures),
        documents=documents,
        failures=failures,
    )


def parse_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> InventoryResult:
    """Parse CVM inventory returning InventoryResult with documents and per-act failures."""
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            raise ValueError("CVM manifest missing 'url'")
        if url.startswith(("http://", "https://")):
            return _parse_http_url(url, manifest)
        return _parse_local_file(_resolve_local_path(url), manifest)

    if isinstance(raw_input, Path):
        return _parse_local_file(raw_input, manifest)

    if isinstance(raw_input, bytes):
        text = raw_input.decode("utf-8", errors="replace")
        stripped = text.lstrip()
        if stripped.lower().startswith(("<!doctype", "<html")):
            if not cvm_sources.is_complete_html(text):
                raise IncompleteInventoryError("Truncated or incomplete CVM HTML bytes")
            doc = cvm_sources.build_normalized_document(
                raw_bytes=raw_input,
                capture_media_type="text/html",
                capture_role="act_record",
                manifest=manifest,
                source_url=str(manifest.get("url") or cvm_sources.CVM_BASE_URL),
                raw_html=text,
            )
            return InventoryResult(inventory_count=1, documents=[doc], failures=[])
        if raw_bytes_is_docx := raw_input.startswith(b"PK\x03\x04"):
            _ = raw_bytes_is_docx
            extracted_text = cvm_sources.extract_text_from_docx_bytes(raw_input)
            doc = cvm_sources.build_normalized_document(
                raw_bytes=raw_input,
                capture_media_type="application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                capture_role="consolidated_text",
                manifest=manifest,
                source_url=str(manifest.get("url") or cvm_sources.CVM_BASE_URL),
                extracted_text=extracted_text,
                has_consolidated_attachment=True,
            )
            return InventoryResult(inventory_count=1, documents=[doc], failures=[])
        if raw_input.lstrip().startswith(b"%PDF-"):
            if not cvm_sources.is_complete_pdf(raw_input):
                raise IncompleteInventoryError("Truncated or incomplete CVM PDF bytes")
            extracted_text = cvm_sources.extract_text_from_pdf_bytes(raw_input)
            doc = cvm_sources.build_normalized_document(
                raw_bytes=raw_input,
                capture_media_type="application/pdf",
                capture_role="act_record",
                manifest=manifest,
                source_url=str(manifest.get("url") or cvm_sources.CVM_BASE_URL),
                extracted_text=extracted_text,
            )
            return InventoryResult(inventory_count=1, documents=[doc], failures=[])
        docs = _parse_json_text(text, manifest)
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    if isinstance(raw_input, dict):
        items, top_url, top_fetched = _extract_json_items(raw_input)
        docs = [
            _parse_json_item(it, manifest, top_url=top_url, top_fetched=top_fetched)
            for it in items
        ]
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if not stripped:
            raise IncompleteInventoryError("CVM raw_input string is empty")
        if stripped.startswith(("{", "[")):
            docs = _parse_json_text(raw_input, manifest)
            return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])
        if stripped.lower().startswith(("<!doctype", "<html")):
            if not cvm_sources.is_complete_html(raw_input):
                raise IncompleteInventoryError("Truncated or incomplete CVM HTML string")
            doc = cvm_sources.build_normalized_document(
                raw_bytes=raw_input.encode("utf-8"),
                capture_media_type="text/html",
                capture_role="act_record",
                manifest=manifest,
                source_url=str(manifest.get("url") or cvm_sources.CVM_BASE_URL),
                raw_html=raw_input,
            )
            return InventoryResult(inventory_count=1, documents=[doc], failures=[])
        if raw_input.startswith(("http://", "https://")):
            return _parse_http_url(raw_input, manifest)
        return _parse_local_file(_resolve_local_path(raw_input), manifest)

    if isinstance(raw_input, Iterable):
        docs = []
        failures: list[FailedRecord] = []
        for entry in raw_input:
            sub = parse_inventory(entry, manifest)
            docs.extend(sub.documents)
            failures.extend(sub.failures)
        if not docs and not failures:
            raise IncompleteInventoryError("CVM iterable raw_input yielded 0 items")
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    raise TypeError(f"Unsupported raw_input type for CVM parser: {type(raw_input)!r}")


def parse(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Iterable[dict[str, Any]]:
    """Parse CVM normative acts into normalized-document 1.1.0 dictionaries."""
    inv = parse_inventory(raw_input, manifest)
    yield from inv.documents


def count_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> int | None:
    """Return exact CVM inventory count for resolved raw input, validating completeness."""
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            return None
        if url.startswith(("http://", "https://")):
            act_urls, _ = _collect_http_act_urls(url, manifest)
            return len(act_urls)
        raw_input = _resolve_local_path(url)

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if not stripped:
            raise IncompleteInventoryError("CVM raw_input string is empty")
        if stripped.startswith(("http://", "https://")):
            act_urls, _ = _collect_http_act_urls(raw_input, manifest)
            return len(act_urls)
        if stripped.startswith(("{", "[")):
            items, _, _ = _extract_json_items(_decode_json_text(raw_input))
            return len(items)
        if stripped.lower().startswith(("<!doctype", "<html")):
            if not cvm_sources.is_complete_html(raw_input):
                raise IncompleteInventoryError("Truncated or incomplete CVM HTML string")
            return 1
        raw_input = _resolve_local_path(raw_input)

    if isinstance(raw_input, Path):
        if not raw_input.exists():
            raise FileNotFoundError(f"CVM raw input path not found: {raw_input}")
        if raw_input.suffix.lower() == ".json":
            items, _, _ = _extract_json_items(_decode_json_text(raw_input.read_text(encoding="utf-8")))
            return len(items)
        if raw_input.suffix.lower() in {".html", ".htm"}:
            html_text = raw_input.read_text(encoding="utf-8", errors="replace")
            if not cvm_sources.is_complete_html(html_text):
                raise IncompleteInventoryError(f"Truncated or incomplete CVM HTML file: {raw_input}")
            return 1
        if raw_input.suffix.lower() in {".docx", ".pdf"}:
            return len(list(parse(raw_input, manifest)))

    inv = parse_inventory(raw_input, manifest)
    return inv.inventory_count


def count_index(manifest: dict[str, Any]) -> int | None:
    """Return CVM index count, converting IncompleteInventoryError to ValueError for runner."""
    url = str(manifest.get("url") or "").strip()
    if not url:
        return None
    try:
        return count_inventory(None, manifest)
    except IncompleteInventoryError as exc:
        raise ValueError(str(exc)) from exc


__all__ = [
    "IncompleteInventoryError",
    "count_index",
    "count_inventory",
    "parse",
    "parse_inventory",
    "resolve_article_at",
]
