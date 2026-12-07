"""Lint the complete pt-BR catalog against the upstream schema."""
import json
from pathlib import Path
import sys

from jsonschema import Draft202012Validator

from overlay.locales.schema_extract import (
    build_locale_json_schema, load_base_schema, validate_module_locale,
)

CATALOG = Path(__file__).resolve().parents[1] / "locales" / "pt-BR"


def main() -> int:
    schema = load_base_schema(CATALOG / "base_schema.json")
    catalog = {
        path.stem: json.loads(path.read_text(encoding="utf-8"))
        for path in sorted(CATALOG.glob("*.json"))
        if path.stem not in {"base_schema", "jl"}
    }
    validator = Draft202012Validator(build_locale_json_schema(schema))
    errors = [f"{err.json_path}: {err.message}" for err in validator.iter_errors(catalog)]
    if not errors:
        for module, data in catalog.items():
            errors.extend(validate_module_locale(module, data, schema))
    jl = json.loads((CATALOG / "jl.json").read_text(encoding="utf-8"))
    if not isinstance(jl, dict) or set(jl) != {"jl"} or not isinstance(jl["jl"], dict):
        errors.append("jl.json must contain the jl namespace")
    for error in errors:
        print(error, file=sys.stderr)
    return int(bool(errors))


if __name__ == "__main__":
    raise SystemExit(main())
