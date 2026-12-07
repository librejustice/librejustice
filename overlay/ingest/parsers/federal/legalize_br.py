from __future__ import annotations

import gzip
import hashlib
import os
import re
import tarfile
import tempfile
import unicodedata
import urllib.request
import zlib
from collections.abc import Iterable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import IncompleteInventoryError

REPO_ROOT = Path(__file__).resolve().parents[4]

LEXML_URN_RE = re.compile(
    r"^urn:lex:br([;:][a-z0-9._-]+)+:[0-9]{4}(-[0-9]{2}-[0-9]{2})?;[a-z0-9._-]+$"
)
SYNTHETIC_URN_RE = re.compile(
    r"^urn:jl:[a-z0-9_]+:[a-z0-9._-]+:[0-9]{4}-[0-9]{2}-[0-9]{2};[a-zA-Z0-9._-]+$"
)
DATE_RE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")

DEFAULT_EXCLUDE_RANGOS = frozenset({"PL", "PLP", "PEC", "MPV", "PDC", "PLC", "PDS", "REQ", "PLV"})

_AUTORIDADE_FEDERAL_RE = re.compile(
    r'^\s*autoridade\s*:\s*["\']?Federal["\']?[ \t\r]*$',
    re.MULTILINE,
)

_BILL_PHRASES = (
    "projeto de lei",
    "projeto de decreto",
    "projeto de resolucao",
    "proposta de emenda",
)

_RANGO_TO_DOC_TYPE = {
    "lei": "lei",
    "lei complementar": "lei.complementar",
    "decreto": "decreto",
    "decreto-lei": "decreto.lei",
    "decreto legislativo": "decreto.legislativo",
    "constituição": "constituicao",
    "constituicao": "constituicao",
    "emenda constitucional": "emenda.constitucional",
    "medida provisória": "medida.provisoria",
    "medida provisoria": "medida.provisoria",
    "portaria": "portaria",
    "resolução": "resolucao",
    "resolucao": "resolucao",
}


def now_iso_utc() -> str:
    fixed = os.environ.get("JL_FIXED_NOW", "").strip()
    if fixed:
        return fixed
    return datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def resolve_cache_dir(cache_dir: str | Path | None = None) -> Path:
    if cache_dir is not None:
        target = Path(cache_dir)
    else:
        base = os.environ.get("JL_CACHE_DIR", "").strip() or "/tmp/jl_cache"
        target = Path(base) / "federal"
    target.mkdir(parents=True, exist_ok=True)
    return target


def resolve_local_path(raw: str) -> Path:
    if raw.startswith("file:///"):
        return Path(raw[len("file://") :])
    for prefix in ("file://", "fixture://"):
        if raw.startswith(prefix):
            rel = raw[len(prefix) :]
            candidate = Path(rel)
            return candidate if candidate.exists() else REPO_ROOT / rel
    candidate = Path(raw)
    return candidate if candidate.exists() else REPO_ROOT / raw


def _validate_tar_gz(path: Path) -> None:
    """Verify gzip and tar archive integrity, raising IncompleteInventoryError if corrupt."""
    try:
        with gzip.open(path, "rb") as gz:
            while gz.read(1024 * 1024):
                pass
        with tarfile.open(path, "r:gz") as tf:
            for _ in tf:
                pass
    except (tarfile.TarError, EOFError, zlib.error, gzip.BadGzipFile, OSError) as exc:
        raise IncompleteInventoryError(f"Corrupt or truncated tarball {path}: {exc}") from exc


def ensure_tarball(url: str, cache_dir: str | Path | None = None) -> Path:
    """Return path to a local or cached legalize-br tarball."""
    if not url.startswith(("http://", "https://")):
        local_path = resolve_local_path(url)
        if not local_path.exists():
            raise FileNotFoundError(f"Tarball path not found: {local_path}")
        return local_path

    cdir = resolve_cache_dir(cache_dir)
    url_key = hashlib.sha256(url.encode("utf-8")).hexdigest()[:12]
    target = cdir / f"legalize-br-{url_key}.tar.gz"
    refresh = os.environ.get("JL_REFRESH_CACHE", "").strip() == "1"
    if target.exists() and target.stat().st_size > 0 and not refresh:
        try:
            _validate_tar_gz(target)
            return target
        except IncompleteInventoryError:
            target.unlink(missing_ok=True)

    req = urllib.request.Request(url, headers={"User-Agent": "JusticaLivre/1.0"})
    fd, tmp_name = tempfile.mkstemp(prefix=".legalize-br-", suffix=".tar.gz", dir=str(cdir))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as out_fh, urllib.request.urlopen(req, timeout=120) as resp:
            while True:
                chunk = resp.read(65536)
                if not chunk:
                    break
                out_fh.write(chunk)
        _validate_tar_gz(tmp_path)
        os.replace(tmp_path, target)
    except Exception:
        if tmp_path.exists():
            tmp_path.unlink()
        raise
    return target


def parse_frontmatter(raw_text: str) -> tuple[dict[str, Any], str]:
    """Parse legalize-br YAML frontmatter safely even with unquoted colons in titles/ementas."""
    text = raw_text.lstrip("\ufeff")
    if not text.startswith("---"):
        return {}, text

    lines = text.splitlines()
    end_idx: int | None = None
    for idx in range(1, len(lines)):
        if lines[idx].strip() == "---":
            end_idx = idx
            break
    if end_idx is None:
        return {}, text

    fm_lines = lines[1:end_idx]
    body = "\n".join(lines[end_idx + 1 :]).strip()

    data: dict[str, Any] = {}
    extra: dict[str, str] = {}
    in_extra = False

    for line in fm_lines:
        if not line.strip():
            continue
        if line[0] in (" ", "\t"):
            stripped = line.strip()
            if in_extra and ":" in stripped:
                key, val = stripped.split(":", 1)
                extra[key.strip()] = _unquote(val)
            continue
        in_extra = False
        if ":" not in line:
            continue
        key, val = line.split(":", 1)
        key = key.strip()
        cleaned = _unquote(val)
        if key == "extra" and cleaned == "":
            in_extra = True
        else:
            data[key] = cleaned

    if extra:
        data["extra"] = extra
    return data, body


def _unquote(raw: str) -> str:
    val = raw.strip()
    if len(val) >= 2 and ((val[0] == '"' and val[-1] == '"') or (val[0] == "'" and val[-1] == "'")):
        return val[1:-1]
    return val


def _exclude_rangos_from_manifest(manifest: dict[str, Any]) -> set[str]:
    excluded = set(DEFAULT_EXCLUDE_RANGOS)
    query = manifest.get("index_count_query")
    if isinstance(query, dict):
        raw_ex = query.get("exclude_rango")
        if isinstance(raw_ex, list):
            for item in raw_ex:
                if isinstance(item, str) and item.strip():
                    excluded.add(item.strip().upper())
    return excluded


def _strip_accents_lower(text: str) -> str:
    nfkd = unicodedata.normalize("NFKD", text)
    return "".join(ch for ch in nfkd if not unicodedata.combining(ch)).lower()


def is_bill_record(meta: dict[str, Any], exclude_rangos: set[str] | None = None) -> bool:
    excluded = exclude_rangos if exclude_rangos is not None else set(DEFAULT_EXCLUDE_RANGOS)
    ident = str(meta.get("identificador") or "").strip().upper()
    if ident.startswith("CAMARA-"):
        return True

    rango = str(meta.get("rango") or "").strip()
    if not rango:
        return False

    norm_rango = _strip_accents_lower(rango)
    if any(phrase in norm_rango for phrase in _BILL_PHRASES):
        return True

    for part in re.split(r"[,;/]+", rango):
        part_s = part.strip()
        if not part_s:
            continue
        token = re.split(r"[\s\-]+", part_s)[0].upper()
        if token in excluded:
            return True
    return False


def is_federal_enacted(meta: dict[str, Any], exclude_rangos: set[str] | None = None) -> bool:
    if not meta:
        return False
    pais = str(meta.get("pais") or "br").strip().lower()
    if pais and pais != "br":
        return False
    extra = meta.get("extra")
    extra_dict = extra if isinstance(extra, dict) else {}
    autoridade = str(extra_dict.get("autoridade") or meta.get("autoridade") or "").strip()
    if autoridade != "Federal":
        return False
    return not is_bill_record(meta, exclude_rangos=exclude_rangos)


def derive_status(estado: str | None) -> str:
    val = (estado or "").strip().lower()
    if val in {"vigente", "em vigor", "in_force"}:
        return "in_force"
    if "revogad" in val or val == "revoked":
        return "revoked"
    return "unknown"


def _slugify_doc_type(rango: str) -> str:
    cleaned = rango.strip().lower()
    if cleaned in _RANGO_TO_DOC_TYPE:
        return _RANGO_TO_DOC_TYPE[cleaned]
    slug = re.sub(r"[^a-z0-9]+", ".", cleaned).strip(".")
    return slug or "norma"


def normalize_lexml_urn(meta: dict[str, Any]) -> tuple[str, str, str, str]:
    """Return (doc_id, doc_type, date, number) using LexML URN or synthetic fallback."""
    extra = meta.get("extra")
    extra_dict = extra if isinstance(extra, dict) else {}

    candidates = [
        str(extra_dict.get("lexml_urn") or "").strip(),
    ]
    fuente = str(meta.get("fuente") or "").strip()
    if "urn:lex:br" in fuente:
        idx = fuente.find("urn:lex:br")
        candidates.append(fuente[idx:].strip())

    raw_date = str(meta.get("fecha_publicacion") or "").strip()
    fallback_date = raw_date if DATE_RE.fullmatch(raw_date) else "1900-01-01"
    fallback_type = _slugify_doc_type(str(meta.get("rango") or "norma"))
    fallback_num = re.sub(r"[^a-zA-Z0-9._-]", "", str(meta.get("identificador") or "0")) or "0"

    for candidate in candidates:
        if candidate and LEXML_URN_RE.fullmatch(candidate):
            # urn:lex:br:federal:<doc_type>:<date>;<number>
            parts = candidate.split(":")
            tail = parts[-1]
            doc_type = parts[-2] if len(parts) >= 5 else fallback_type
            if ";" in tail:
                urn_date, urn_num = tail.split(";", 1)
                norm_date = urn_date if DATE_RE.fullmatch(urn_date) else fallback_date
                return candidate, doc_type, norm_date, urn_num or fallback_num

    synthetic_id = f"urn:jl:federal:{fallback_type}:{fallback_date};{fallback_num}"
    return synthetic_id, fallback_type, fallback_date, fallback_num


def markdown_to_normalized_doc(
    raw_text: str,
    manifest: dict[str, Any],
    *,
    fetched_at: str | None = None,
    raw_bytes: bytes | None = None,
) -> dict[str, Any] | None:
    """Convert one legalize-br markdown file into a normalized-document dict, or None if filtered."""
    meta, body = parse_frontmatter(raw_text)
    exclude_rangos = _exclude_rangos_from_manifest(manifest)
    if not is_federal_enacted(meta, exclude_rangos=exclude_rangos):
        return None

    extra = meta.get("extra")
    extra_dict = extra if isinstance(extra, dict) else {}

    doc_id, doc_type, doc_date, number = normalize_lexml_urn(meta)
    title = str(meta.get("titulo") or "").strip() or f"{doc_type} {number}"
    ementa = str(extra_dict.get("ementa") or "").strip()

    clean_body = re.sub(r"^#+\s+.*$", "", body, flags=re.MULTILINE).strip()
    clean_body = re.sub(r"\*\*Ementa:\*\*\s*", "", clean_body).strip()
    text = ementa or clean_body or title

    source_url = (
        str(meta.get("fuente") or "").strip()
        or str(meta.get("url") or "").strip()
        or f"https://www.lexml.gov.br/urn/{doc_id}"
    )
    doc_fetched_at = (
        fetched_at
        or str(meta.get("fetched_at") or "").strip()
        or now_iso_utc()
    )
    capture_bytes = raw_bytes if raw_bytes is not None else raw_text.encode("utf-8")

    return {
        "id": doc_id,
        "source_id": str(manifest.get("source_id") or "federal"),
        "jurisdiction": str(manifest.get("jurisdiction") or "br.federal"),
        "doc_type": doc_type,
        "number": number,
        "date": doc_date,
        "title": title,
        "text": text,
        "articles": [],
        "consolidated": False,
        "availability": "metadata_only",
        "status": derive_status(str(meta.get("estado") or "")),
        "licence": str(
            manifest.get("licence_note")
            or "BSD-3-Clause (danalec/legalize-br metadata) / Public Domain (Lei 9.610/1998 Art. 8o IV)"
        ),
        "source_url": source_url,
        "fetched_at": doc_fetched_at,
        "capture": {
            "sha256": hashlib.sha256(capture_bytes).hexdigest(),
            "media_type": "text/markdown",
            "role": "act_record",
            "retrieved_at": doc_fetched_at,
        },
        "schema_version": "1.1.0",
    }


def iter_tarball_records(
    tar_path: Path,
    manifest: dict[str, Any],
    *,
    skip_ids: set[str] | None = None,
) -> Iterable[dict[str, Any]]:
    """Stream normalized non-PL Federal documents from a legalize-br .tar.gz archive."""
    _validate_tar_gz(tar_path)
    skipped = skip_ids or set()
    try:
        with tarfile.open(tar_path, "r:gz") as tf:
            for member in tf:
                if not member.isfile() or not member.name.endswith(".md"):
                    continue
                if "/br/" not in f"/{member.name}":
                    continue
                fh = tf.extractfile(member)
                if fh is None:
                    continue
                raw_bytes = fh.read()
                raw_text = raw_bytes.decode("utf-8", errors="replace")
                if not _AUTORIDADE_FEDERAL_RE.search(raw_text):
                    continue
                doc = markdown_to_normalized_doc(raw_text, manifest, raw_bytes=raw_bytes)
                if doc is None:
                    continue
                if doc["id"] in skipped:
                    continue
                yield doc
    except (tarfile.TarError, EOFError, zlib.error, gzip.BadGzipFile, OSError) as exc:
        raise IncompleteInventoryError(f"Corrupt or truncated tarball {tar_path}: {exc}") from exc


def collect_tarball_ids(tar_path: Path, manifest: dict[str, Any]) -> set[str]:
    """Return unique non-PL Federal document IDs present in a legalize-br tarball."""
    _validate_tar_gz(tar_path)
    exclude_rangos = _exclude_rangos_from_manifest(manifest)
    ids: set[str] = set()
    try:
        with tarfile.open(tar_path, "r:gz") as tf:
            for member in tf:
                if not member.isfile() or not member.name.endswith(".md"):
                    continue
                if "/br/" not in f"/{member.name}":
                    continue
                fh = tf.extractfile(member)
                if fh is None:
                    continue
                raw_text = fh.read().decode("utf-8", errors="replace")
                if not _AUTORIDADE_FEDERAL_RE.search(raw_text):
                    continue
                meta, _ = parse_frontmatter(raw_text)
                if not is_federal_enacted(meta, exclude_rangos=exclude_rangos):
                    continue
                doc_id, _, _, _ = normalize_lexml_urn(meta)
                ids.add(doc_id)
    except (tarfile.TarError, EOFError, zlib.error, gzip.BadGzipFile, OSError) as exc:
        raise IncompleteInventoryError(f"Corrupt or truncated tarball {tar_path}: {exc}") from exc
    return ids
