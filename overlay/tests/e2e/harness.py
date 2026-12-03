"""Shared opaque-box helpers, contract validators, and CLI runners for E2E tests."""

from __future__ import annotations

import datetime as dt
import importlib
import io
import json
import os
import re
import subprocess
import sys
import tarfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import jsonschema
import pytest
import yaml

REPO_ROOT = Path(__file__).resolve().parents[3]
OVERLAY_ROOT = REPO_ROOT / "overlay"
CONTRACTS_ROOT = OVERLAY_ROOT / "contracts"
FIXTURES_ROOT = OVERLAY_ROOT / "fixtures"
FIXED_NOW = "2026-12-02T00:00:00Z"

ISO_DATE_RE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
_DILA_LINK_PREFIXES = ("JORFTEXT", "LEGITEXT", "KALI", "BOI-")
_ALLOWED_TRANSLATIONS = frozenset({"officiel", "non_officiel", "automatique"})
_ALLOWED_TEXT_STATUSES = frozenset({"authentic", "official", "translation", "automatic"})
_ALLOWED_LINK_DIRECTIONS = frozenset({"outgoing", "incoming"})

_WORD_RE = re.compile(r"[A-Za-zÀ-ÖØ-öø-ÿ]+")
_SENTENCE_RE = re.compile(r"[.!?]+")
_VOWEL_GROUP_RE = re.compile(r"[aeiouáéíóúâêôãõàü]+")
_NASAL_DIPHTHONGS = frozenset({"ãe", "ão", "õe"})


def import_target(dotted_path: str) -> Any:
    """Lazily import a target module inside a test, failing cleanly if missing."""
    repo_str = str(REPO_ROOT)
    if repo_str not in sys.path:
        sys.path.insert(0, repo_str)
    try:
        return importlib.import_module(dotted_path)
    except (ModuleNotFoundError, ImportError) as exc:
        pytest.fail(f"Target module missing (not yet implemented): {dotted_path}: {exc}")


def run_overlay_cli(
    args: Sequence[str],
    *,
    cwd: Path | None = None,
    env: Mapping[str, str] | None = None,
    module: str | None = "overlay.ingest.core",
) -> subprocess.CompletedProcess[str]:
    """Run an overlay Python CLI module or script offline and return CompletedProcess."""
    if module is not None:
        cmd = [sys.executable, "-m", module, *args]
    else:
        cmd = [sys.executable, *args]

    proc_env = os.environ.copy()
    existing_pp = proc_env.get("PYTHONPATH", "")
    repo_str = str(REPO_ROOT)
    proc_env["PYTHONPATH"] = f"{repo_str}{os.pathsep}{existing_pp}" if existing_pp else repo_str
    proc_env.setdefault("JL_FIXED_NOW", FIXED_NOW)
    proc_env["UV_OFFLINE"] = "1"
    proc_env["PYTHONDONTWRITEBYTECODE"] = "1"
    if env:
        proc_env.update(env)

    return subprocess.run(
        cmd,
        cwd=str(cwd or REPO_ROOT),
        env=proc_env,
        capture_output=True,
        text=True,
        check=False,
    )


def parse_urn_regexes() -> tuple[re.Pattern[str], re.Pattern[str]]:
    """Extract lexml_urn_regex and synthetic_urn_regex from overlay/contracts/interfaces.md."""
    content = (CONTRACTS_ROOT / "interfaces.md").read_text(encoding="utf-8")
    lexml_match = re.search(r"lexml_urn_regex:\s*`([^`]+)`", content)
    synthetic_match = re.search(r"synthetic_urn_regex:\s*`([^`]+)`", content)
    assert lexml_match and synthetic_match, "interfaces.md missing URN regex definitions"
    return re.compile(lexml_match.group(1)), re.compile(synthetic_match.group(1))


def load_schema(filename: str) -> dict[str, Any]:
    """Load a JSON schema from overlay/contracts/."""
    return json.loads((CONTRACTS_ROOT / filename).read_text(encoding="utf-8"))


def _assert_valid_iso_date(value: Any, field_name: str) -> None:
    if not isinstance(value, str) or not ISO_DATE_RE.fullmatch(value):
        raise AssertionError(f"{field_name} must be strict YYYY-MM-DD, got {value!r}")
    try:
        dt.date.fromisoformat(value)
    except ValueError as exc:
        raise AssertionError(f"{field_name} is not a valid calendar date: {value!r}") from exc


def validate_normalized_doc(doc: dict[str, Any]) -> None:
    """Validate normalized-document JSON Schema plus strict fullmatch URN & date rules."""
    if not isinstance(doc, dict):
        raise AssertionError(f"Normalized document must be dict, got {type(doc).__name__}")
    schema = load_schema("normalized-document.schema.json")
    jsonschema.Draft202012Validator(schema).validate(doc)

    lexml_re, synthetic_re = parse_urn_regexes()
    doc_id = doc.get("id")
    if not isinstance(doc_id, str) or not (
        lexml_re.fullmatch(doc_id) or synthetic_re.fullmatch(doc_id)
    ):
        raise AssertionError(f"Document id failed strict fullmatch URN grammar: {doc_id!r}")

    _assert_valid_iso_date(doc.get("date"), "date")
    if doc.get("publication_date") is not None:
        _assert_valid_iso_date(doc["publication_date"], "publication_date")

    for idx, art in enumerate(doc.get("articles", [])):
        if isinstance(art, dict):
            for v_idx, ver in enumerate(art.get("versions", [])):
                _assert_valid_iso_date(
                    ver.get("effective_from"), f"articles[{idx}].versions[{v_idx}].effective_from"
                )
                if ver.get("effective_to") is not None:
                    _assert_valid_iso_date(
                        ver["effective_to"], f"articles[{idx}].versions[{v_idx}].effective_to"
                    )


def validate_corpus_doc(doc: dict[str, Any]) -> None:
    """Validate CorpusDoc / LanguageTexts / CorpusArticle / CorpusVersion invariants."""
    if not isinstance(doc, dict):
        raise AssertionError(f"CorpusDoc must be dict, got {type(doc).__name__}")

    for req_str in ("text_uid", "source", "title", "nature"):
        val = doc.get(req_str)
        if not isinstance(val, str) or not val.strip():
            raise AssertionError(f"CorpusDoc.{req_str} must be a non-empty string, got {val!r}")

    if doc.get("jurisdiction") != "BR":
        raise AssertionError(
            f"CorpusDoc.jurisdiction must be 'BR' (never dotted), got {doc.get('jurisdiction')!r}"
        )

    lang = doc.get("language")
    if not isinstance(lang, str) or lang != "pt":
        raise AssertionError(f"CorpusDoc.language must be 'pt', got {lang!r}")

    if doc.get("translation") is not None:
        if doc["translation"] not in _ALLOWED_TRANSLATIONS:
            raise AssertionError(f"CorpusDoc.translation invalid: {doc['translation']!r}")

    for date_field in ("date_texte", "effect_date", "source_asof"):
        if doc.get(date_field) is not None:
            _assert_valid_iso_date(doc[date_field], f"CorpusDoc.{date_field}")

    for bool_field in ("detect_abrogation", "num_prefix_agnostic"):
        if bool_field in doc and not isinstance(doc[bool_field], bool):
            raise AssertionError(f"CorpusDoc.{bool_field} must be bool, got {doc[bool_field]!r}")

    text_uid = doc["text_uid"]
    links = doc.get("links")
    if links is not None:
        if not isinstance(links, list):
            raise AssertionError(f"CorpusDoc.links must be a list, got {type(links).__name__}")
        if text_uid.startswith(_DILA_LINK_PREFIXES) and len(links) > 0:
            raise AssertionError(
                f"CorpusDoc.links must be empty for DILA/BOFiP uid {text_uid!r}"
            )
        for l_idx, link in enumerate(links):
            if not isinstance(link, dict):
                raise AssertionError(f"CorpusDoc.links[{l_idx}] must be dict")
            for k in ("verb", "target_text_uid", "target_label"):
                if not isinstance(link.get(k), str) or not link[k].strip():
                    raise AssertionError(f"CorpusDoc.links[{l_idx}].{k} must be non-empty str")
            if link.get("direction") is not None and link["direction"] not in _ALLOWED_LINK_DIRECTIONS:
                raise AssertionError(
                    f"CorpusDoc.links[{l_idx}].direction invalid: {link['direction']!r}"
                )
            if link.get("date") is not None:
                _assert_valid_iso_date(link["date"], f"CorpusDoc.links[{l_idx}].date")

    articles = doc.get("articles")
    if not isinstance(articles, list):
        raise AssertionError(f"CorpusDoc.articles must be list, got {type(articles).__name__}")

    for idx, art in enumerate(articles):
        if not isinstance(art, dict):
            raise AssertionError(f"CorpusDoc.articles[{idx}] must be dict")
        num = art.get("num")
        if not isinstance(num, str) or not num.strip():
            raise AssertionError(f"CorpusDoc.articles[{idx}].num must be non-empty str")

        has_texte = art.get("texte") is not None
        has_versions = art.get("versions") is not None
        if has_texte == has_versions:
            raise AssertionError(
                f"CorpusDoc.articles[{idx}] ({num}): strict XOR required between 'texte' and 'versions'"
            )

        if has_texte and not isinstance(art["texte"], str):
            raise AssertionError(f"CorpusDoc.articles[{idx}].texte must be str")

        if has_versions:
            versions = art["versions"]
            if not isinstance(versions, list) or len(versions) == 0:
                raise AssertionError(
                    f"CorpusDoc.articles[{idx}].versions must be a non-empty list"
                )
            open_start_count = 0
            for v_idx, ver in enumerate(versions):
                if not isinstance(ver, dict):
                    raise AssertionError(f"CorpusDoc.articles[{idx}].versions[{v_idx}] must be dict")
                status = ver.get("status")
                texte = ver.get("texte")
                if not isinstance(status, str) or not status.strip():
                    raise AssertionError(
                        f"CorpusDoc.articles[{idx}].versions[{v_idx}].status must be non-empty str"
                    )
                if not isinstance(texte, str):
                    raise AssertionError(
                        f"CorpusDoc.articles[{idx}].versions[{v_idx}].texte must be str"
                    )
                if ver.get("date_debut") is None:
                    open_start_count += 1
                else:
                    _assert_valid_iso_date(
                        ver["date_debut"], f"CorpusDoc.articles[{idx}].versions[{v_idx}].date_debut"
                    )
                if ver.get("date_fin") is not None:
                    _assert_valid_iso_date(
                        ver["date_fin"], f"CorpusDoc.articles[{idx}].versions[{v_idx}].date_fin"
                    )
                if ver.get("source_asof") is not None:
                    _assert_valid_iso_date(
                        ver["source_asof"],
                        f"CorpusDoc.articles[{idx}].versions[{v_idx}].source_asof",
                    )
            if open_start_count > 1:
                raise AssertionError(
                    f"CorpusDoc.articles[{idx}] ({num}): at most 1 version may have date_debut=None, got {open_start_count}"
                )

        if art.get("texts") is not None:
            if not isinstance(art["texts"], list):
                raise AssertionError(f"CorpusDoc.articles[{idx}].texts must be list")
            for t_idx, txt_obj in enumerate(art["texts"]):
                if not isinstance(txt_obj, dict):
                    raise AssertionError(f"CorpusDoc.articles[{idx}].texts[{t_idx}] must be dict")
                if not isinstance(txt_obj.get("language"), str) or not txt_obj["language"].strip():
                    raise AssertionError(
                        f"CorpusDoc.articles[{idx}].texts[{t_idx}].language must be non-empty str"
                    )
                if txt_obj.get("text_status") not in _ALLOWED_TEXT_STATUSES:
                    raise AssertionError(
                        f"CorpusDoc.articles[{idx}].texts[{t_idx}].text_status invalid: {txt_obj.get('text_status')!r}"
                    )
                if not isinstance(txt_obj.get("texte"), str):
                    raise AssertionError(
                        f"CorpusDoc.articles[{idx}].texts[{t_idx}].texte must be str"
                    )


def _count_pt_syllables(word: str) -> int:
    w = word.lower()
    # Silent 'u' in qu/gu before e/i digraphs (keeping 'ü' or 'u' before a/o)
    w = re.sub(r"([qg])u(?=[eéiíê])", r"\1", w)
    groups = _VOWEL_GROUP_RE.findall(w)
    if not groups:
        return 1
    syllables = 0
    for grp in groups:
        syllables += 1
        for i in range(len(grp) - 1):
            pair = grp[i : i + 2]
            if pair in _NASAL_DIPHTHONGS:
                continue
            v1, v2 = grp[i], grp[i + 1]
            # Stressed high vowel (sa-ú-de, pa-ís) or two non-semivowel vowels (po-e-ta) split into hiatus
            if v2 in "íú" or (v1 in "aeoáéíóúâêôà" and v2 in "aeoáéóâêôà"):
                syllables += 1
    return max(1, syllables)


def flesch_pt(text: str) -> float:
    """Compute Portuguese-adapted Flesch Reading Ease index (Martins et al. 1996)."""
    words = _WORD_RE.findall(text)
    if not words:
        return 0.0
    sentences = max(1, len(_SENTENCE_RE.findall(text)))
    syllables = sum(_count_pt_syllables(w) for w in words)
    return 248.835 - 1.015 * (len(words) / sentences) - 84.6 * (syllables / len(words))


def load_sentinels() -> dict[str, Any]:
    """Load overlay/fixtures/sentinels.yaml."""
    return yaml.safe_load((FIXTURES_ROOT / "sentinels.yaml").read_text(encoding="utf-8"))


def load_dated_lookups() -> dict[str, Any]:
    """Load overlay/fixtures/dated_lookups.yaml."""
    return yaml.safe_load((FIXTURES_ROOT / "dated_lookups.yaml").read_text(encoding="utf-8"))


def load_captures() -> dict[str, Any]:
    """Load overlay/fixtures/captures.yaml."""
    return yaml.safe_load((FIXTURES_ROOT / "captures.yaml").read_text(encoding="utf-8"))


def raw_fixture_path(rel_path: str) -> Path:
    """Resolve a raw fixture path under overlay/fixtures/raw/ or repo-relative capture_file."""
    candidate = REPO_ROOT / rel_path
    if candidate.exists():
        return candidate
    return FIXTURES_ROOT / "raw" / rel_path


def read_jsonl_store(store_dir: Path, source_id: str) -> list[dict[str, Any]]:
    """Read and parse records from <store_dir>/<source_id>.jsonl."""
    path = store_dir / f"{source_id}.jsonl"
    assert path.is_file(), f"Missing JSONL store at {path}"
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def read_report_file(store_dir: Path, source_id: str) -> dict[str, Any]:
    """Read and parse <store_dir>/reports/<source_id>.json."""
    path = store_dir / "reports" / f"{source_id}.json"
    assert path.is_file(), f"Missing report file at {path}"
    return json.loads(path.read_text(encoding="utf-8"))


def assert_three_bucket_invariants(report: dict[str, Any]) -> None:
    """Assert 3-bucket accounting and total == valid + invalid invariants on a run report."""
    assert report["full_text"] + report["metadata_only"] + report["failed"] == report["inventory_count"]
    assert report["total"] == report["valid"] + report["invalid"]


def make_tar_gz(dest_dir: Path, files: Mapping[str, str], name: str = "archive.tar.gz") -> Path:
    """Create a deterministic .tar.gz archive under dest_dir from relative path -> UTF-8 text."""
    archive_path = dest_dir / name
    with tarfile.open(archive_path, "w:gz") as tf:
        for rel_path, content in files.items():
            raw = content.encode("utf-8")
            info = tarfile.TarInfo(name=rel_path)
            info.size = len(raw)
            tf.addfile(info, io.BytesIO(raw))
    return archive_path


def write_manifest_yaml(
    dest_dir: Path, manifest: dict[str, Any], filename: str = "manifest.yaml"
) -> Path:
    """Write a manifest dict as YAML under dest_dir and return its path."""
    path = dest_dir / filename
    path.write_text(yaml.safe_dump(manifest, sort_keys=False, allow_unicode=True), encoding="utf-8")
    return path
