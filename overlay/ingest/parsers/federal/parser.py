from __future__ import annotations

import json
from collections.abc import Iterable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import FailedRecord, IncompleteInventoryError, InventoryResult
from overlay.ingest.parsers.federal import legalize_br, official_sources
from overlay.ingest.parsers.federal.official_sources import resolve_article_at


def _should_gap_fill(manifest: dict[str, Any]) -> bool:
    query = manifest.get("index_count_query")
    if isinstance(query, dict) and "official_gap_fill" in query:
        return bool(query["official_gap_fill"])
    return True


def _dedup_core_set(manifest: dict[str, Any]) -> list[str]:
    return list(dict.fromkeys(str(urn) for urn in (manifest.get("core_set") or [])))


def _parse_json_payload(payload: Any, manifest: dict[str, Any]) -> Iterable[dict[str, Any]]:
    if isinstance(payload, dict) and "records" in payload and isinstance(payload["records"], list):
        for rec in payload["records"]:
            if isinstance(rec, dict):
                yield rec
        return
    if isinstance(payload, list):
        for rec in payload:
            if isinstance(rec, dict):
                yield rec
        return
    if isinstance(payload, dict):
        if any(
            key in payload
            for key in ("senado_xml", "camara_consolidated_html", "camara_html")
        ):
            yield official_sources.parse_senado_document(payload, manifest)
            return
        if "id" in payload and "source_id" in payload:
            yield payload
            return
    raise ValueError("Unsupported JSON payload structure for federal parser")


def _parse_path(path: Path, manifest: dict[str, Any]) -> Iterable[dict[str, Any]]:
    if not path.exists():
        raise FileNotFoundError(f"Federal raw input path not found: {path}")

    suffixes = "".join(path.suffixes).lower()
    if suffixes.endswith((".tar.gz", ".tgz")):
        yield from _parse_tarball(path, manifest)
        return
    if path.suffix.lower() == ".json":
        payload = json.loads(path.read_text(encoding="utf-8"))
        yield from _parse_json_payload(payload, manifest)
        return
    if path.suffix.lower() in {".html", ".htm"}:
        yield official_sources.parse_camara_html_document(
            path.read_bytes(),
            manifest,
            source_path=path,
        )
        return
    if path.suffix.lower() == ".md":
        raw_bytes = path.read_bytes()
        doc = legalize_br.markdown_to_normalized_doc(
            raw_bytes.decode("utf-8", errors="replace"),
            manifest,
            raw_bytes=raw_bytes,
        )
        if doc is not None:
            yield doc
        return
    if path.is_dir():
        for md_file in sorted(path.rglob("*.md")):
            raw_bytes = md_file.read_bytes()
            doc = legalize_br.markdown_to_normalized_doc(
                raw_bytes.decode("utf-8", errors="replace"),
                manifest,
                raw_bytes=raw_bytes,
            )
            if doc is not None:
                yield doc
        return

    raise ValueError(f"Unsupported file format for federal parser: {path}")


def _discovered_documents(tar_path, manifest, skip_ids):
    discovery = legalize_br.iter_tarball_records(tar_path, manifest, skip_ids=skip_ids)
    query = manifest.get("index_count_query") or {}
    if not _should_gap_fill(manifest) or not query.get("hydrate_discovered"):
        yield from discovery
        return

    def hydrate(record):
        alias_evidence = {}
        try:
            doc = official_sources.fetch_and_parse_urn(record["id"], manifest)
            if (doc["availability"] != "full_text"
                    and doc["source_url"] == official_sources.SENADO_URN_URL.format(urn=record["id"])):
                canonical, lookup = official_sources.resolve_discovery_alias(record)
                if canonical and canonical != record["id"]:
                    doc = official_sources.fetch_and_parse_urn(canonical, manifest)
                    alias_evidence = {"identity_lookup": lookup}
            if doc["availability"] != "full_text" or not doc["articles"]:
                raise ValueError("No official article text in the selected publication")
        except (OSError, ValueError) as exc:
            return {**record, "text_acquisition_error": str(exc)}
        doc["discovery"] = {
            "id": record["id"], "source_url": record["source_url"], "capture": record["capture"],
            **alias_evidence,
        }
        return doc

    # Keep the archive's stable output order and bound requests to the publisher.
    with ThreadPoolExecutor(max_workers=6) as pool:
        yield from pool.map(hydrate, discovery)


def _parse_tarball(tar_path: Path, manifest: dict[str, Any]) -> Iterable[dict[str, Any]]:
    legalize_br._validate_tar_gz(tar_path)
    emitted_ids: set[str] = set()
    if _should_gap_fill(manifest):
        for urn in _dedup_core_set(manifest):
            doc = official_sources.fetch_and_parse_urn(urn, manifest)
            emitted_ids.add(doc["id"])
            yield doc

    yield from _discovered_documents(tar_path, manifest, emitted_ids)


def parse(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Iterable[dict[str, Any]]:
    """Parse federal legislation from fixtures, tarballs, or live manifest URLs."""
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            raise ValueError("Federal manifest missing 'url'")
        tar_path = legalize_br.ensure_tarball(url)
        yield from _parse_tarball(tar_path, manifest)
        return

    if isinstance(raw_input, Path):
        yield from _parse_path(raw_input, manifest)
        return

    if isinstance(raw_input, bytes):
        text = raw_input.decode("utf-8", errors="replace")
        stripped = text.lstrip()
        if stripped.startswith(("{", "[")):
            yield from _parse_json_payload(json.loads(text), manifest)
            return
        if stripped.lower().startswith(("<!doctype", "<html")):
            yield official_sources.parse_camara_html_document(raw_input, manifest)
            return
        doc = legalize_br.markdown_to_normalized_doc(text, manifest, raw_bytes=raw_input)
        if doc is not None:
            yield doc
        return

    if isinstance(raw_input, dict):
        yield from _parse_json_payload(raw_input, manifest)
        return

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if stripped.startswith(("{", "[")):
            yield from _parse_json_payload(json.loads(raw_input), manifest)
            return
        if stripped.lower().startswith(("<!doctype", "<html")):
            yield official_sources.parse_camara_html_document(raw_input, manifest)
            return
        if stripped.startswith("---"):
            doc = legalize_br.markdown_to_normalized_doc(raw_input, manifest)
            if doc is not None:
                yield doc
            return
        if raw_input.startswith(("http://", "https://")):
            tar_path = legalize_br.ensure_tarball(raw_input)
            yield from _parse_tarball(tar_path, manifest)
            return
        path = legalize_br.resolve_local_path(raw_input)
        yield from _parse_path(path, manifest)
        return

    if isinstance(raw_input, Iterable):
        for item in raw_input:
            if isinstance(item, dict):
                yield from _parse_json_payload(item, manifest)
            elif isinstance(item, str):
                yield from parse(item, manifest)
            elif isinstance(item, Path):
                yield from _parse_path(item, manifest)
        return

    raise TypeError(f"Unsupported raw_input type for federal parser: {type(raw_input)!r}")


def _resolve_tarball_input(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Path | None:
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            raise ValueError("Federal manifest missing 'url'")
        return legalize_br.ensure_tarball(url)

    if isinstance(raw_input, Path):
        if "".join(raw_input.suffixes).lower().endswith((".tar.gz", ".tgz")):
            if not raw_input.exists():
                raise FileNotFoundError(f"Federal raw input path not found: {raw_input}")
            return raw_input
        return None

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if stripped.startswith(("{", "[", "---")) or stripped.lower().startswith(("<!doctype", "<html")):
            return None
        if raw_input.startswith(("http://", "https://")):
            return legalize_br.ensure_tarball(raw_input)
        path = legalize_br.resolve_local_path(raw_input)
        if "".join(path.suffixes).lower().endswith((".tar.gz", ".tgz")):
            if not path.exists():
                raise FileNotFoundError(f"Federal raw input path not found: {path}")
            return path
        return None

    return None


def parse_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> InventoryResult:
    """Parse federal inventory returning InventoryResult with documents and per-URN failures."""
    tar_path = _resolve_tarball_input(raw_input, manifest)
    if tar_path is None:
        docs = list(parse(raw_input, manifest))
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    legalize_br._validate_tar_gz(tar_path)

    documents: list[dict[str, Any]] = []
    failures: list[FailedRecord] = []
    skip_ids: set[str] = set()

    if _should_gap_fill(manifest):
        for urn in _dedup_core_set(manifest):
            skip_ids.add(urn)
            try:
                doc = official_sources.fetch_and_parse_urn(urn, manifest)
                documents.append(doc)
            except Exception as exc:  # noqa: BLE001 — per-URN official fetch failure belongs in failed bucket
                failures.append(
                    FailedRecord(
                        id=urn,
                        error=str(exc),
                        source_url=official_sources.SENADO_URN_URL.format(urn=urn),
                    )
                )

    documents.extend(_discovered_documents(tar_path, manifest, skip_ids))

    return InventoryResult(
        inventory_count=len(documents) + len(failures),
        documents=documents,
        failures=failures,
    )


def count_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> int | None:
    """Return exact non-PL Federal inventory count for resolved raw input."""
    tar_path = _resolve_tarball_input(raw_input, manifest)
    if tar_path is None:
        return len(list(parse(raw_input, manifest)))
    ids = legalize_br.collect_tarball_ids(tar_path, manifest)
    if _should_gap_fill(manifest):
        for urn in _dedup_core_set(manifest):
            ids.add(urn)
    return len(ids)


def count_index(manifest: dict[str, Any]) -> int | None:
    """Return the exact non-PL Federal dataset count (bulk archive + gap-filled core_set)."""
    url = str(manifest.get("url") or "").strip()
    if not url:
        return None
    try:
        tar_path = legalize_br.ensure_tarball(url)
        ids = legalize_br.collect_tarball_ids(tar_path, manifest)
    except IncompleteInventoryError as exc:
        raise ValueError(str(exc)) from exc
    if _should_gap_fill(manifest):
        for urn in _dedup_core_set(manifest):
            ids.add(urn)
    return len(ids)
