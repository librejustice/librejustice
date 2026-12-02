from __future__ import annotations

import json
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from overlay.ingest.parsers.federal import legalize_br, official_sources


def _should_gap_fill(manifest: dict[str, Any]) -> bool:
    query = manifest.get("index_count_query")
    if isinstance(query, dict) and "official_gap_fill" in query:
        return bool(query["official_gap_fill"])
    return True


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
    if path.suffix.lower() == ".md":
        doc = legalize_br.markdown_to_normalized_doc(path.read_text(encoding="utf-8"), manifest)
        if doc is not None:
            yield doc
        return
    if path.is_dir():
        for md_file in sorted(path.rglob("*.md")):
            doc = legalize_br.markdown_to_normalized_doc(md_file.read_text(encoding="utf-8"), manifest)
            if doc is not None:
                yield doc
        return

    raise ValueError(f"Unsupported file format for federal parser: {path}")


def _parse_tarball(tar_path: Path, manifest: dict[str, Any]) -> Iterable[dict[str, Any]]:
    emitted_ids: set[str] = set()
    if _should_gap_fill(manifest):
        for urn in manifest.get("core_set", []):
            doc = official_sources.fetch_and_parse_urn(str(urn), manifest)
            emitted_ids.add(doc["id"])
            yield doc

    yield from legalize_br.iter_tarball_records(tar_path, manifest, skip_ids=emitted_ids)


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
        doc = legalize_br.markdown_to_normalized_doc(text, manifest)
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


def count_index(manifest: dict[str, Any]) -> int | None:
    """Return the exact non-PL Federal dataset count (bulk archive + gap-filled core_set)."""
    url = str(manifest.get("url") or "").strip()
    if not url:
        return None
    tar_path = legalize_br.ensure_tarball(url)
    ids = legalize_br.collect_tarball_ids(tar_path, manifest)
    if _should_gap_fill(manifest):
        for urn in manifest.get("core_set", []):
            ids.add(str(urn))
    return len(ids)
