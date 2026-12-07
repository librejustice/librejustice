from __future__ import annotations

import json
import re
import string
from pathlib import Path
from typing import Any

PROMPTS_DIR: Path = Path(__file__).resolve().parent
MANIFEST_PATH: Path = PROMPTS_DIR / "manifest.json"

_IDENT_RE = re.compile(r"^[a-zA-Z_][a-zA-Z0-9_]*$")
_TOKEN_RE = re.compile(r"\{\{|\}\}|\{([a-zA-Z_][a-zA-Z0-9_]*)\}")


class PromptError(Exception):
    """Base exception for pt-BR prompt loading and rendering errors."""


class PromptNotFoundError(PromptError, KeyError):
    """Raised when a prompt identifier does not exist or cannot be resolved."""


class PromptManifestError(PromptError, ValueError):
    """Raised when manifest.json is missing, malformed, or invalid."""


class PromptRenderError(PromptError, ValueError):
    """Raised when template placeholders or render variables are invalid."""


def load_manifest(path: Path | None = None) -> dict[str, Any]:
    """Load and validate the prompts manifest.json metadata."""
    target = MANIFEST_PATH if path is None else Path(path)
    try:
        raw = target.read_text(encoding="utf-8")
    except OSError as exc:
        raise PromptManifestError(f"Cannot read prompt manifest {target}: {exc}") from exc

    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise PromptManifestError(f"Malformed JSON in prompt manifest {target}: {exc}") from exc

    if not isinstance(data, dict):
        raise PromptManifestError("Prompt manifest root must be a JSON object.")

    for required_top in ("schema_version", "language", "prompts"):
        if required_top not in data:
            raise PromptManifestError(f"Prompt manifest missing required key: {required_top!r}")

    prompts = data["prompts"]
    if not isinstance(prompts, dict) or not prompts:
        raise PromptManifestError("Prompt manifest 'prompts' must be a non-empty object.")

    for prompt_id, entry in prompts.items():
        if not isinstance(prompt_id, str) or not isinstance(entry, dict):
            raise PromptManifestError(f"Invalid prompt manifest entry for {prompt_id!r}.")
        file_name = entry.get("file")
        placeholders = entry.get("required_placeholders")
        if not isinstance(file_name, str) or not file_name:
            raise PromptManifestError(f"Prompt {prompt_id!r} missing valid 'file'.")
        if not isinstance(placeholders, list) or not all(
            isinstance(item, str) and _IDENT_RE.fullmatch(item) for item in placeholders
        ):
            raise PromptManifestError(
                f"Prompt {prompt_id!r} 'required_placeholders' must be a list of identifiers."
            )

    return data


def _resolve_prompt_id(name: str, manifest: dict[str, Any]) -> str:
    if not isinstance(name, str) or not name or "/" in name or "\\" in name or ".." in name:
        raise PromptNotFoundError(f"Unknown prompt identifier: {name!r}")

    prompts: dict[str, Any] = manifest["prompts"]
    if name in prompts:
        return name
    if name.endswith(".txt"):
        base_id = name[:-4]
        if base_id in prompts:
            return base_id
    raise PromptNotFoundError(f"Unknown prompt identifier: {name!r}")


def list_prompts() -> tuple[str, ...]:
    """Return all registered prompt identifiers from manifest.json."""
    manifest = load_manifest()
    return tuple(manifest["prompts"].keys())


def get_prompt_meta(name: str) -> dict[str, Any]:
    """Return manifest metadata for a registered prompt identifier."""
    manifest = load_manifest()
    prompt_id = _resolve_prompt_id(name, manifest)
    entry = manifest["prompts"][prompt_id]
    return dict(entry)


def load_prompt(name: str) -> str:
    """Load a registered UTF-8 prompt template by ID (or '<id>.txt')."""
    manifest = load_manifest()
    prompt_id = _resolve_prompt_id(name, manifest)
    rel_file = manifest["prompts"][prompt_id]["file"]

    base_dir = PROMPTS_DIR.resolve()
    target = (base_dir / rel_file).resolve()
    if not target.is_relative_to(base_dir) or not target.is_file():
        raise PromptNotFoundError(f"Prompt template file not found for {prompt_id!r}: {rel_file}")

    return target.read_text(encoding="utf-8")


def extract_placeholders(template: str) -> set[str]:
    """Extract and validate simple {identifier} placeholders from a template."""
    if not isinstance(template, str):
        raise PromptRenderError("Template must be a string.")

    placeholders: set[str] = set()
    formatter = string.Formatter()
    try:
        parsed = list(formatter.parse(template))
    except ValueError as exc:
        raise PromptRenderError(f"Invalid brace syntax in prompt template: {exc}") from exc

    for _literal_text, field_name, format_spec, conversion in parsed:
        if field_name is None:
            continue
        if conversion is not None:
            raise PromptRenderError(
                f"Conversion flags are not allowed in prompt placeholder {field_name!r}."
            )
        if format_spec not in (None, ""):
            raise PromptRenderError(
                f"Format specifiers are not allowed in prompt placeholder {field_name!r}."
            )
        if not _IDENT_RE.fullmatch(field_name):
            raise PromptRenderError(
                f"Invalid prompt placeholder {field_name!r}; must be a simple identifier."
            )
        placeholders.add(field_name)

    leftover = _TOKEN_RE.sub("", template)
    if "{" in leftover or "}" in leftover:
        raise PromptRenderError("Invalid or malformed placeholder syntax in prompt template.")

    return placeholders


def render_template(
    template: str,
    variables: dict[str, Any],
    *,
    required_placeholders: list[str] | set[str] | None = None,
    strict: bool = False,
) -> str:
    """Render a template safely in a single pass with strict placeholder validation."""
    if not isinstance(variables, dict):
        raise PromptRenderError("Template variables must be provided as a dict.")

    template_placeholders = extract_placeholders(template)
    if required_placeholders is not None:
        required = set(required_placeholders)
        undeclared = sorted(template_placeholders - required)
        if undeclared:
            raise PromptRenderError(
                f"Template contains undeclared placeholders: {undeclared}"
            )
    else:
        required = set(template_placeholders)

    expected = required | template_placeholders
    missing = sorted(
        key for key in expected if key not in variables or variables[key] is None
    )
    if missing:
        raise PromptRenderError(f"Missing required prompt placeholders: {missing}")

    if strict:
        extra = sorted(set(variables.keys()) - expected)
        if extra:
            raise PromptRenderError(f"Unexpected extra prompt placeholders: {extra}")

    def _replace(match: re.Match[str]) -> str:
        token = match.group(0)
        if token == "{{":
            return "{"
        if token == "}}":
            return "}"
        key = match.group(1)
        return str(variables[key])

    return _TOKEN_RE.sub(_replace, template)


def render_prompt(name: str, /, *, strict: bool = False, **kwargs: Any) -> str:
    """Load and render a registered prompt template by ID."""
    meta = get_prompt_meta(name)
    template = load_prompt(name)
    return render_template(
        template,
        kwargs,
        required_placeholders=meta["required_placeholders"],
        strict=strict,
    )


__all__ = [
    "MANIFEST_PATH",
    "PROMPTS_DIR",
    "PromptError",
    "PromptManifestError",
    "PromptNotFoundError",
    "PromptRenderError",
    "extract_placeholders",
    "get_prompt_meta",
    "list_prompts",
    "load_manifest",
    "load_prompt",
    "render_prompt",
    "render_template",
]
