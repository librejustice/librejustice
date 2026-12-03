from __future__ import annotations

import hashlib
import json
import os
import tempfile
import uuid
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_STORE_DIR = REPO_ROOT / "overlay" / "data" / "store"


def now_iso_utc() -> str:
    """Return current UTC ISO-8601 timestamp, honoring JL_FIXED_NOW when set."""
    fixed = os.environ.get("JL_FIXED_NOW", "").strip()
    if fixed:
        return fixed
    return datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def resolve_store_dir(store_dir: str | Path | None = None) -> Path:
    """Resolve the overlay JSONL store directory."""
    if store_dir is not None:
        return Path(store_dir)
    env_dir = os.environ.get("JL_OVERLAY_STORE_DIR", "").strip()
    if env_dir:
        return Path(env_dir)
    return DEFAULT_STORE_DIR


def content_digest(doc: dict[str, Any]) -> str:
    """Compute a deterministic SHA-256 digest over document content.

    Ignores run/fetch timestamps (top-level ``fetched_at`` and ``capture.retrieved_at``)
    while preserving content fields including ``capture.sha256``, ``media_type``, and ``role``.
    """
    comparable = {k: v for k, v in doc.items() if k != "fetched_at"}
    capture = comparable.get("capture")
    if isinstance(capture, dict):
        comparable["capture"] = {k: v for k, v in capture.items() if k != "retrieved_at"}
    discovery = comparable.get("discovery")
    if isinstance(discovery, dict) and isinstance(discovery.get("capture"), dict):
        comparable["discovery"] = {
            **discovery, "capture": {k: v for k, v in discovery["capture"].items() if k != "retrieved_at"},
        }
    canonical = json.dumps(comparable, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()


class JsonlStore:
    """JSON Lines store keyed by document ID with deduplication and incremental updates."""

    def __init__(self, source_id: str, store_dir: str | Path | None = None) -> None:
        self.source_id = source_id
        self.store_dir = resolve_store_dir(store_dir)
        self.path = self.store_dir / f"{source_id}.jsonl"
        self.reports_dir = self.store_dir / "reports"
        self.checkpoint_dir = self.store_dir / ".checkpoints"
        self.checkpoint_path = self.checkpoint_dir / f"{source_id}.checkpoint.json"
        self._checkpoint_tip: str | None = None
        self._records: dict[str, dict[str, Any]] = {}
        self._digests: dict[str, str] = {}
        self._dirty = False
        self.load()

    def load(self) -> dict[str, dict[str, Any]]:
        self._records.clear()
        self._digests.clear()
        if not self.path.exists():
            return self._records
        with self.path.open(encoding="utf-8") as stream:
            for line_no, raw_line in enumerate(stream, start=1):
                line = raw_line.strip()
                if not line:
                    continue
                record = json.loads(line)
                if not isinstance(record, dict) or "id" not in record:
                    raise ValueError(f"Malformed JSONL record in {self.path}:{line_no}")
                doc_id = str(record["id"])
                self._records[doc_id] = record
                self._digests[doc_id] = content_digest(record)
        return self._records

    @property
    def dirty(self) -> bool:
        return self._dirty

    def upsert(self, doc: dict[str, Any]) -> str:
        """Insert or update a validated normalized document.

        Returns one of: 'new', 'duplicate', or 'updated'.
        """
        doc_id = str(doc["id"])
        digest = content_digest(doc)
        discovery = doc.get("discovery") or {}
        alias = discovery.get("id")
        original = self._records.get(alias)
        replaced_alias = False
        if (original and alias != doc_id and doc.get("availability") == "full_text"
                and original.get("availability") == "metadata_only"
                and (discovery.get("identity_lookup") or {}).get("sha256")
                and discovery.get("source_url") == original.get("source_url")
                and (discovery.get("capture") or {}).get("sha256")
                and discovery["capture"]["sha256"] == (original.get("capture") or {}).get("sha256")):
            del self._records[alias], self._digests[alias]
            self._dirty = replaced_alias = True
        if doc_id not in self._records:
            self._records[doc_id] = dict(doc)
            self._digests[doc_id] = digest
            self._dirty = True
            return "updated" if replaced_alias else "new"
        if self._digests[doc_id] == digest:
            return "updated" if replaced_alias else "duplicate"
        self._records[doc_id] = dict(doc)
        self._digests[doc_id] = digest
        self._dirty = True
        return "updated"

    def records(self) -> list[dict[str, Any]]:
        return list(self._records.values())

    def ids(self) -> list[str]:
        return list(self._records.keys())

    def __len__(self) -> int:
        return len(self._records)

    def save(self) -> Path:
        self.store_dir.mkdir(parents=True, exist_ok=True)
        lines = [
            json.dumps(
                self._records[doc_id],
                sort_keys=True,
                ensure_ascii=False,
                separators=(",", ":"),
            )
            for doc_id in sorted(self._records)
        ]
        payload = ("\n".join(lines) + "\n") if lines else ""
        self._atomic_write(self.path, payload)
        self._dirty = False
        return self.path

    def save_report(self, report: dict[str, Any]) -> Path:
        self.reports_dir.mkdir(parents=True, exist_ok=True)
        report_path = self.reports_dir / f"{self.source_id}.json"
        payload = json.dumps(report, ensure_ascii=False, indent=2) + "\n"
        self._atomic_write(report_path, payload)
        return report_path

    def load_checkpoint(self) -> dict[str, Any] | None:
        if not self.checkpoint_path.exists():
            return None
        data = json.loads(self.checkpoint_path.read_text(encoding="utf-8"))
        if not isinstance(data, dict):
            raise TypeError(f"Malformed checkpoint file {self.checkpoint_path}")
        if "checkpoint_version" not in data:
            self._checkpoint_tip = None
            return data
        if data.pop("checkpoint_version") != 2:
            raise ValueError("Unsupported checkpoint version")

        tip = data.pop("tip", "")
        if not isinstance(tip, str):
            raise ValueError("Missing checkpoint batch reference")
        cursor = tip
        batches = []
        seen = set()
        while cursor is not None:
            if (
                not isinstance(cursor, str)
                or uuid.UUID(hex=cursor).hex != cursor
                or cursor in seen
            ):
                raise ValueError("Invalid checkpoint batch reference")
            seen.add(cursor)
            batch = json.loads(self._batch_path(cursor).read_text(encoding="utf-8"))
            if not isinstance(batch, dict) or "previous" not in batch:
                raise ValueError("Malformed checkpoint batch")
            batches.append(batch)
            cursor = batch["previous"]

        for key in ("committed_docs", "failed_records", "errors"):
            data[key] = []
            for batch in reversed(batches):
                if not isinstance(batch.get(key), list):
                    raise ValueError(f"Malformed checkpoint batch field {key}")
                data[key].extend(batch[key])
        if len(data["committed_docs"]) + len(data["failed_records"]) != data.get("committed_count"):
            raise ValueError("Checkpoint record count mismatch")
        self._checkpoint_tip = tip
        return data

    def _batch_path(self, token: str) -> Path:
        return self.checkpoint_dir / f"{self.source_id}.{token}.batch.json"

    def append_checkpoint(self, state: dict[str, Any], batch: dict[str, Any]) -> None:
        token = uuid.uuid4().hex
        payload = json.dumps(
            dict(batch, previous=self._checkpoint_tip), ensure_ascii=False, separators=(",", ":")
        )
        self._atomic_write(self._batch_path(token), payload)
        self.save_checkpoint(dict(state, checkpoint_version=2, tip=token))
        self._checkpoint_tip = token

    @property
    def has_checkpoint_batches(self) -> bool:
        return self._checkpoint_tip is not None

    def save_checkpoint(self, state: dict[str, Any]) -> Path:
        self.checkpoint_dir.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(state, sort_keys=True, ensure_ascii=False, indent=2) + "\n"
        self._atomic_write(self.checkpoint_path, payload)
        return self.checkpoint_path

    def clear_checkpoint(self) -> None:
        if self.checkpoint_path.exists():
            self.checkpoint_path.unlink()
        self._checkpoint_tip = None
        for batch in self.checkpoint_dir.glob(f"{self.source_id}.*.batch.json"):
            batch.unlink(missing_ok=True)
        if self.checkpoint_dir.exists():
            try:
                self.checkpoint_dir.rmdir()
            except OSError:
                pass

    @staticmethod
    def _atomic_write(target: Path, content: str) -> None:
        target.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp_name = tempfile.mkstemp(prefix=f".{target.name}.", dir=str(target.parent))
        tmp_path = Path(tmp_name)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                fh.write(content)
            os.replace(tmp_path, target)
        except Exception:
            if tmp_path.exists():
                tmp_path.unlink()
            raise
