"""Portuguese (pt-BR) locale infrastructure, readability metrics, and parity helpers."""

from __future__ import annotations

import importlib
import json
from pathlib import Path
from typing import Any

from overlay.locales.flesch import (
    count_syllables_pt,
    flesch_metrics,
    flesch_pt,
    split_sentences,
    tokenize_words,
)

LOCALES_DIR = Path(__file__).resolve().parent
PT_BR_DIR = LOCALES_DIR / "pt-BR"

_SCHEMA_EXTRACT_EXPORTS = frozenset(
    {
        "DEFAULT_BASE_SCHEMA_PATH",
        "DEFAULT_I18N_DIR",
        "PART_1_MODULES",
        "PART_2_MODULES",
        "PART_3_MODULES",
        "build_locale_json_schema",
        "build_module_json_schema",
        "extract_schema",
        "load_base_schema",
        "validate_all_locales",
        "validate_module_locale",
        "write_base_schema",
    }
)


def __getattr__(name: str) -> Any:
    if name in _SCHEMA_EXTRACT_EXPORTS:
        mod = importlib.import_module("overlay.locales.schema_extract")
        return getattr(mod, name)
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


def _validate_locale_segment(value: str, label: str, *, allow_json_ext: bool = False) -> str:
    """Validate a single locale directory or module name against path traversal."""
    if not isinstance(value, str) or not value or value != value.strip():
        raise ValueError(f"Invalid {label}: {value!r}")
    if "\x00" in value or "/" in value or "\\" in value or ".." in value:
        raise ValueError(f"Invalid {label} (path separator or traversal): {value!r}")
    stem = value[:-5] if (allow_json_ext and value.endswith(".json")) else value
    if not stem or stem in (".", "..") or "." in stem or stem.startswith("."):
        raise ValueError(f"Invalid {label}: {value!r}")
    return value


def load_locale(module: str, lang: str = "pt-BR") -> dict[str, Any]:
    """Load a locale JSON file (e.g. ``'mod'``, ``'account'``, ``'jl'``) for ``lang``."""
    safe_lang = _validate_locale_segment(lang, "lang", allow_json_ext=False)
    safe_module = _validate_locale_segment(module, "module", allow_json_ext=True)
    filename = safe_module if safe_module.endswith(".json") else f"{safe_module}.json"

    base_dir = LOCALES_DIR.resolve()
    lang_dir = (base_dir / safe_lang).resolve()
    if lang_dir.parent != base_dir or not lang_dir.is_relative_to(base_dir):
        raise ValueError(f"Locale language directory escapes {LOCALES_DIR}: {lang!r}")

    path = (lang_dir / filename).resolve()
    if path.parent != lang_dir or not path.is_relative_to(lang_dir):
        raise ValueError(f"Locale module path escapes {lang_dir}: {module!r}")

    return json.loads(path.read_text(encoding="utf-8"))


def load_jl(lang: str = "pt-BR") -> dict[str, Any]:
    """Load the overlay-specific ``jl.*`` namespace from ``jl.json``."""
    data = load_locale("jl", lang=lang)
    return data["jl"]


__all__ = [
    "LOCALES_DIR",
    "PT_BR_DIR",
    "DEFAULT_I18N_DIR",
    "DEFAULT_BASE_SCHEMA_PATH",
    "PART_1_MODULES",
    "PART_2_MODULES",
    "PART_3_MODULES",
    "count_syllables_pt",
    "split_sentences",
    "tokenize_words",
    "flesch_metrics",
    "flesch_pt",
    "extract_schema",
    "write_base_schema",
    "load_base_schema",
    "validate_module_locale",
    "validate_all_locales",
    "build_module_json_schema",
    "build_locale_json_schema",
    "load_locale",
    "load_jl",
]
