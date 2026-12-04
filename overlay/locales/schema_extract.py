"""Dynamic Rust i18n schema extractor and locale validator for LibreJustice.

Parses ``packages/lj-web/src/i18n/{mod.rs,*.rs,fr/*.rs,de/*.rs,nl/*.rs}``
(plus external enum definitions in ``api/client.rs``, ``pages/redact/fault.rs``,
and ``lj-dtos/src/lib.rs`` when present) using pure Python 3.12 stdlib.

Exports canonical ``base_schema.json`` metadata, per-module parity validation,
and Draft 2020-12 JSON Schema generation for CI linting.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Any

__all__ = [
    "REPO_ROOT",
    "DEFAULT_I18N_DIR",
    "DEFAULT_BASE_SCHEMA_PATH",
    "PART_1_MODULES",
    "PART_2_MODULES",
    "PART_3_MODULES",
    "extract_schema",
    "write_base_schema",
    "load_base_schema",
    "validate_module_locale",
    "validate_all_locales",
    "build_module_json_schema",
    "build_locale_json_schema",
]

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_I18N_DIR = REPO_ROOT / "packages" / "lj-web" / "src" / "i18n"
DEFAULT_BASE_SCHEMA_PATH = Path(__file__).resolve().parent / "pt-BR" / "base_schema.json"

PART_1_MODULES = (
    "mod",
    "seat",
    "account",
    "api_guide",
    "dates",
    "decision",
    "directory",
    "entity",
    "feedback",
    "home",
    "hubs",
)
PART_2_MODULES = (
    "legal",
    "mcp_guide",
    "norm",
    "notices",
    "numbers",
    "open_source",
    "profile",
    "provenance",
    "quantum",
    "redact",
)
PART_3_MODULES = (
    "referential",
    "search",
    "shell",
    "sources",
    "tools",
)
LANG_DIRS = ("fr", "de", "nl")

_HTML_TAG_RE = re.compile(r"<[a-zA-Z/!][^>]*>")
_HTML_ENTITY_RE = re.compile(r"&(?:[a-zA-Z][a-zA-Z0-9]{1,31}|#\d+|#x[0-9a-fA-F]+);")
_PRINTF_RE = re.compile(r"(?<![0-9])%(?:\d+\$)?[sdifuxXeEgGcpo]")
_PLACEHOLDER_RE = re.compile(r"\{([A-Za-z0-9_]+)\}")


# ---------------------------------------------------------------------------
# Rust Lexing & Comment / Test-Block Stripping
# ---------------------------------------------------------------------------


def _skip_rust_string(src: str, i: int) -> int:
    """Assuming src[i] == '\"', return index just after closing quote."""
    n = len(src)
    i += 1
    while i < n:
        ch = src[i]
        if ch == "\\":
            i += 2
            continue
        if ch == '"':
            return i + 1
        i += 1
    return n


def _try_skip_raw_string(src: str, i: int) -> int | None:
    """If src[i:] starts a Rust raw string r\"...\" or r#\"...\"#, return end index."""
    n = len(src)
    if i >= n or src[i] != "r":
        return None
    j = i + 1
    hashes = 0
    while j < n and src[j] == "#":
        hashes += 1
        j += 1
    if j >= n or src[j] != '"':
        return None
    j += 1
    closing = '"' + ("#" * hashes)
    pos = src.find(closing, j)
    return (pos + len(closing)) if pos != -1 else n


def _is_char_literal_at(src: str, i: int) -> int | None:
    """If src[i] == \"'\" begins a char literal (not a lifetime), return end index."""
    n = len(src)
    if i + 1 >= n or src[i] != "'":
        return None
    if src[i + 1] == "\\":
        j = i + 2
        while j < n and src[j] != "'":
            if src[j] == "\\" and j + 1 < n:
                j += 2
            else:
                j += 1
        return (j + 1) if j < n else None
    if i + 2 < n and src[i + 2] == "'" and src[i + 1] != "'":
        return i + 3
    return None


def _strip_comments(src: str) -> str:
    """Remove // and /* ... */ comments outside string/char literals."""
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        raw_end = _try_skip_raw_string(src, i)
        if raw_end is not None and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
            out.append(src[i:raw_end])
            i = raw_end
            continue
        ch = src[i]
        if ch == '"':
            end = _skip_rust_string(src, i)
            out.append(src[i:end])
            i = end
            continue
        if ch == "'":
            char_end = _is_char_literal_at(src, i)
            if char_end is not None:
                out.append(src[i:char_end])
                i = char_end
                continue
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            nl = src.find("\n", i + 2)
            if nl == -1:
                break
            out.append("\n")
            i = nl + 1
            continue
        if ch == "/" and i + 1 < n and src[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if src[j : j + 2] == "/*":
                    depth += 1
                    j += 2
                elif src[j : j + 2] == "*/":
                    depth -= 1
                    j += 2
                else:
                    if src[j] == "\n":
                        out.append("\n")
                    j += 1
            i = j
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def _find_matching(src: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    """Return index of matching close_ch for open_ch at open_idx."""
    n = len(src)
    depth = 0
    i = open_idx
    while i < n:
        ch = src[i]
        if ch == '"':
            i = _skip_rust_string(src, i)
            continue
        if ch == "'":
            char_end = _is_char_literal_at(src, i)
            if char_end is not None:
                i = char_end
                continue
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    raise ValueError(f"Unmatched {open_ch!r} at index {open_idx}")


def _strip_cfg_test_blocks(src: str) -> str:
    """Remove #[cfg(test)] mod ... { ... } blocks from comment-stripped Rust."""
    cleaned = _strip_comments(src)
    pattern = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
    parts: list[str] = []
    pos = 0
    while True:
        m = pattern.search(cleaned, pos)
        if not m:
            parts.append(cleaned[pos:])
            break
        parts.append(cleaned[pos : m.start()])
        brace = cleaned.find("{", m.end())
        semi = cleaned.find(";", m.end())
        if brace == -1 or (semi != -1 and semi < brace):
            pos = (semi + 1) if semi != -1 else m.end()
        else:
            end_brace = _find_matching(cleaned, brace, "{", "}")
            pos = end_brace + 1
    return "".join(parts)


def _split_top_level(text: str, sep: str = ",", respect_closures: bool = False) -> list[str]:
    """Split text on `sep` only at depth 0 across (), [], {}, <>."""
    items: list[str] = []
    start = 0
    depth_paren = 0
    depth_brack = 0
    depth_brace = 0
    depth_angle = 0
    in_closure_params = False
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            i = _skip_rust_string(text, i)
            continue
        if ch == "'":
            char_end = _is_char_literal_at(text, i)
            if char_end is not None:
                i = char_end
                continue
        if respect_closures and ch == "|" and depth_paren == 0 and depth_brack == 0 and depth_brace == 0:
            if in_closure_params:
                in_closure_params = False
                i += 1
                continue
            elif text[i : i + 2] != "||":
                # Check if preceded by ':' + optional whitespace
                prev = text[start:i].rstrip()
                if prev.endswith(":"):
                    in_closure_params = True
                    i += 1
                    continue
        if ch == "(":
            depth_paren += 1
        elif ch == ")":
            depth_paren = max(0, depth_paren - 1)
        elif ch == "[":
            depth_brack += 1
        elif ch == "]":
            depth_brack = max(0, depth_brack - 1)
        elif ch == "{":
            depth_brace += 1
        elif ch == "}":
            depth_brace = max(0, depth_brace - 1)
        elif ch == "<":
            depth_angle += 1
        elif ch == ">":
            # Avoid treating '=>' or '->' as closing angle bracket
            if i > 0 and text[i - 1] in ("=", "-"):
                pass
            else:
                depth_angle = max(0, depth_angle - 1)
        elif (
            ch == sep
            and not in_closure_params
            and depth_paren == 0
            and depth_brack == 0
            and depth_brace == 0
            and depth_angle == 0
        ):
            piece = text[start:i].strip()
            if piece:
                items.append(piece)
            start = i + 1
        i += 1
    tail = text[start:].strip()
    if tail:
        items.append(tail)
    return items


def _unescape_rust_string(raw: str) -> str:
    """Convert raw Rust string literal body (without outer quotes) to Python str."""
    # Remove Rust line continuation backslash + newline + leading horizontal whitespace
    raw = re.sub(r"\\\r?\n[ \t]*", "", raw)
    out: list[str] = []
    i = 0
    n = len(raw)
    while i < n:
        if raw[i] != "\\":
            out.append(raw[i])
            i += 1
            continue
        i += 1
        if i >= n:
            break
        esc = raw[i]
        i += 1
        if esc == "n":
            out.append("\n")
        elif esc == "r":
            out.append("\r")
        elif esc == "t":
            out.append("\t")
        elif esc == "\\":
            out.append("\\")
        elif esc == '"':
            out.append('"')
        elif esc == "'":
            out.append("'")
        elif esc == "0":
            out.append("\0")
        elif esc == "x" and i + 2 <= n:
            out.append(chr(int(raw[i : i + 2], 16)))
            i += 2
        elif esc == "u" and i < n and raw[i] == "{":
            end = raw.find("}", i + 1)
            if end != -1:
                out.append(chr(int(raw[i + 1 : end], 16)))
                i = end + 1
        else:
            out.append(esc)
    return "".join(out)


# ---------------------------------------------------------------------------
# Enum & Struct Schema Parsing
# ---------------------------------------------------------------------------


def _parse_enum_variants(src: str, enum_name: str) -> dict[str, str]:
    """Parse `pub enum <enum_name> { Variant(...), ... }` -> {variant: body}."""
    cleaned = _strip_cfg_test_blocks(src)
    m = re.search(rf"\bpub\s+enum\s+{re.escape(enum_name)}\s*\{{", cleaned)
    if not m:
        return {}
    open_idx = m.end() - 1
    close_idx = _find_matching(cleaned, open_idx, "{", "}")
    body = cleaned[open_idx + 1 : close_idx]
    variants: dict[str, str] = {}
    for item in _split_top_level(body, ","):
        # strip attributes like #[serde(...)]
        item_no_attr = re.sub(r"#\[[^\]]*\]", "", item).strip()
        vm = re.match(r"^([A-Za-z_][A-Za-z0-9_]*)(.*)$", item_no_attr, re.DOTALL)
        if vm:
            variants[vm.group(1)] = vm.group(2).strip()
    return variants


def _extract_enums(i18n_dir: Path) -> dict[str, Any]:
    enums: dict[str, Any] = {}

    mod_src = (i18n_dir / "mod.rs").read_text(encoding="utf-8")
    run_variants = _parse_enum_variants(mod_src, "Run")
    run_spec: dict[str, list[str]] = {}
    for vname in run_variants:
        if vname in ("Text", "Strong", "Em", "Code"):
            run_spec[vname] = ["text"]
        elif vname in ("Link", "Local", "Download"):
            run_spec[vname] = ["label", "href"]
        elif vname == "File":
            # Rust tuple Run::File(0, 1) maps index 0 -> path, index 1 -> label
            run_spec[vname] = ["label", "path"]
        else:
            run_spec[vname] = ["value"]
    enums["Run"] = {
        "variants": run_spec,
        "rust_tuple_mapping": {
            "Text": ["text"],
            "Strong": ["text"],
            "Em": ["text"],
            "Code": ["text"],
            "Link": ["href", "label"],
            "Local": ["href", "label"],
            "File": ["path", "label"],
            "Download": ["href", "label"],
        },
    }

    legal_src = (i18n_dir / "legal.rs").read_text(encoding="utf-8")
    block_variants = _parse_enum_variants(legal_src, "Block")
    block_spec: dict[str, str] = {}
    for vname, payload in block_variants.items():
        if "&'static [&'static [Run]]" in payload:
            block_spec[vname] = "run_slice_list"
        else:
            block_spec[vname] = "run_slice"
    enums["Block"] = block_spec

    # External enums from sibling Rust files when present
    src_root = i18n_dir.parent
    client_rs = src_root / "api" / "client.rs"
    if client_rs.exists():
        enums["Missing"] = list(_parse_enum_variants(client_rs.read_text(encoding="utf-8"), "Missing").keys())

    fault_rs = src_root / "pages" / "redact" / "fault.rs"
    if fault_rs.exists():
        fault_variants = _parse_enum_variants(fault_rs.read_text(encoding="utf-8"), "Fault")
        enums["Fault"] = {k: v for k, v in fault_variants.items()}

    dtos_rs = src_root.parent.parent / "lj-dtos" / "src" / "lib.rs"
    if dtos_rs.exists():
        dtos_src = dtos_rs.read_text(encoding="utf-8")
        for ename in ("SeatContainer", "SeatChamber", "SeatJoined"):
            vars_map = _parse_enum_variants(dtos_src, ename)
            if vars_map:
                enums[ename] = vars_map

    return enums


def _parse_structs_in_file(src: str, module_name: str) -> dict[str, dict[str, Any]]:
    cleaned = _strip_cfg_test_blocks(src)
    structs: dict[str, dict[str, Any]] = {}
    # Match `pub struct Name {` (tuple structs `pub struct Foo(Bar);` do not match)
    pattern = re.compile(r"\bpub\s+struct\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{")
    for m in pattern.finditer(cleaned):
        name = m.group(1)
        open_idx = m.end() - 1
        close_idx = _find_matching(cleaned, open_idx, "{", "}")
        body = cleaned[open_idx + 1 : close_idx]
        fields: dict[str, dict[str, Any]] = {}
        for item in _split_top_level(body, ","):
            item_clean = re.sub(r"#\[[^\]]*\]", "", item).strip()
            fm = re.match(r"^pub\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.+)$", item_clean, re.DOTALL)
            if not fm:
                continue
            fname = fm.group(1)
            rtype = re.sub(r"\s+", " ", fm.group(2)).strip()
            fields[fname] = _classify_rust_type(rtype)
        structs[name] = {
            "module": module_name,
            "pub_field_count": len(fields),
            "fields": fields,
        }
    return structs


def _classify_rust_type(rtype: str) -> dict[str, Any]:
    """Produce initial field schema entry from Rust field type string."""
    t = re.sub(r"\s+", " ", rtype).strip()
    if t in ("&'static str", "String"):
        return {"rust_type": t, "kind": "str"}
    if t == "char":
        return {"rust_type": t, "kind": "char"}
    m_arr = re.match(r"^\[&'static str;\s*(\d+)\]$", t)
    if m_arr:
        return {"rust_type": t, "kind": "str_array", "length": int(m_arr.group(1))}
    if t == "&'static [&'static str]":
        return {"rust_type": t, "kind": "str_array", "length": None}
    if t == "&'static [(&'static str, &'static str)]":
        return {"rust_type": t, "kind": "tuple2_list"}
    if t == "&'static [Run]":
        return {"rust_type": t, "kind": "run_slice"}
    if t == "&'static [&'static [Run]]":
        return {"rust_type": t, "kind": "run_slice_list"}
    if t == "&'static [Block]":
        return {"rust_type": t, "kind": "block_slice"}
    m_slice = re.match(r"^&'static \[([A-Z][A-Za-z0-9_]*)\]$", t)
    if m_slice:
        return {"rust_type": t, "kind": "struct_slice", "struct": m_slice.group(1)}
    if re.match(r"^[A-Z][A-Za-z0-9_]*$", t):
        return {"rust_type": t, "kind": "struct", "struct": t}
    if t.startswith("fn("):
        m_fn = re.match(r"^fn\((.*)\)\s*->\s*(.+)$", t)
        if m_fn:
            arg_types = _split_top_level(m_fn.group(1), ",") if m_fn.group(1).strip() else []
            ret_type = m_fn.group(2).strip()
            return {
                "rust_type": t,
                "kind": "fn",
                "param_types": arg_types,
                "return_type": ret_type,
            }
    return {"rust_type": t, "kind": "unknown"}


# ---------------------------------------------------------------------------
# Language Implementation Parsing (fr/, de/, nl/)
# ---------------------------------------------------------------------------


def _parse_top_level_fns_and_consts(src: str) -> tuple[dict[str, tuple[list[str], str]], dict[str, str]]:
    """Return (fns, consts) parsed from comment-stripped Rust implementation file."""
    cleaned = _strip_cfg_test_blocks(src)
    fns: dict[str, tuple[list[str], str]] = {}
    consts: dict[str, str] = {}

    fn_pat = re.compile(
        r"\b(?:pub(?:\s*\([^)]*\))?\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\("
    )
    for m in fn_pat.finditer(cleaned):
        fname = m.group(1)
        paren_open = m.end() - 1
        paren_close = _find_matching(cleaned, paren_open, "(", ")")
        params_raw = cleaned[paren_open + 1 : paren_close].strip()
        params: list[str] = []
        if params_raw:
            for p in _split_top_level(params_raw, ","):
                pname = re.sub(r"^mut\s+", "", p.split(":", 1)[0].strip()).strip()
                params.append(pname)
        # Find the opening '{' of the function body (after optional `-> ReturnType`)
        brace_open = cleaned.find("{", paren_close + 1)
        if brace_open == -1:
            continue
        close_idx = _find_matching(cleaned, brace_open, "{", "}")
        fns[fname] = (params, cleaned[brace_open + 1 : close_idx].strip())

    const_pat = re.compile(
        r"\b(?:pub(?:\s*\([^)]*\))?\s+)?(?:const|static)\s+([A-Z_][A-Z0-9_]*)\s*:\s*[^=]+=\s*"
    )
    for m in const_pat.finditer(cleaned):
        cname = m.group(1)
        # Find terminating semicolon at depth 0
        i = m.end()
        n = len(cleaned)
        dp = db = dc = 0
        while i < n:
            ch = cleaned[i]
            if ch == '"':
                i = _skip_rust_string(cleaned, i)
                continue
            if ch == "'":
                ce = _is_char_literal_at(cleaned, i)
                if ce is not None:
                    i = ce
                    continue
            if ch == "(":
                dp += 1
            elif ch == ")":
                dp = max(0, dp - 1)
            elif ch == "[":
                db += 1
            elif ch == "]":
                db = max(0, db - 1)
            elif ch == "{":
                dc += 1
            elif ch == "}":
                dc = max(0, dc - 1)
            elif ch == ";" and dp == 0 and db == 0 and dc == 0:
                consts[cname] = cleaned[m.end() : i].strip()
                break
            i += 1

    return fns, consts


def _parse_struct_literal_fields(expr: str) -> dict[str, str] | None:
    """Given `StructName { field, field: val, ... }`, return {field: rhs_expr}."""
    brace = expr.find("{")
    if brace == -1:
        return None
    end_brace = _find_matching(expr, brace, "{", "}")
    body = expr[brace + 1 : end_brace]
    out: dict[str, str] = {}
    for entry in _split_top_level(body, ",", respect_closures=True):
        # Split on first ':' at depth 0
        colon_idx = _find_top_level_char(entry, ":")
        if colon_idx is None:
            ident = entry.strip()
            if re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", ident):
                out[ident] = ident
        else:
            key = entry[:colon_idx].strip()
            val = entry[colon_idx + 1 :].strip()
            out[key] = val
    return out


def _find_top_level_char(text: str, target: str) -> int | None:
    dp = db = dc = 0
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        if ch == '"':
            i = _skip_rust_string(text, i)
            continue
        if ch == "'":
            ce = _is_char_literal_at(text, i)
            if ce is not None:
                i = ce
                continue
        if ch == "(":
            dp += 1
        elif ch == ")":
            dp = max(0, dp - 1)
        elif ch == "[":
            db += 1
        elif ch == "]":
            db = max(0, db - 1)
        elif ch == "{":
            dc += 1
        elif ch == "}":
            dc = max(0, dc - 1)
        elif ch == target and dp == 0 and db == 0 and dc == 0:
            return i
        i += 1
    return None


def _parse_closure(expr: str) -> tuple[list[str], str] | None:
    """Parse `|a, b| body` into ([a, b], body)."""
    s = expr.strip()
    if not s.startswith("|"):
        return None
    end_bar = s.find("|", 1)
    if end_bar == -1:
        return None
    params_raw = s[1:end_bar].strip()
    params = (
        [re.sub(r"^mut\s+", "", p.strip()).strip() for p in _split_top_level(params_raw, ",")]
        if params_raw
        else []
    )
    body = s[end_bar + 1 :].strip()
    if body.startswith("{") and body.endswith("}"):
        try:
            if _find_matching(body, 0, "{", "}") == len(body) - 1:
                body = body[1:-1].strip()
        except ValueError:
            pass
    return params, body


def _extract_string_literals(text: str) -> list[str]:
    """Return all decoded Rust string literals inside `text`."""
    res: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        if text[i] == '"':
            end = _skip_rust_string(text, i)
            res.append(_unescape_rust_string(text[i + 1 : end - 1]))
            i = end
            continue
        if text[i] == "'":
            ce = _is_char_literal_at(text, i)
            if ce is not None:
                i = ce
                continue
        i += 1
    return res


def _split_match_arms(match_body: str) -> list[tuple[str, str]]:
    """Parse `lhs => rhs` arms inside a `match ... { ... }` block without needing trailing commas after `}`."""
    arms: list[tuple[str, str]] = []
    i = 0
    n = len(match_body)
    while i < n:
        while i < n and match_body[i] in " \t\r\n,":
            i += 1
        if i >= n:
            break
        # Scan LHS until top-level '=>'
        lhs_start = i
        dp = db = dc = 0
        arrow_pos = -1
        while i < n:
            ch = match_body[i]
            if ch == '"':
                i = _skip_rust_string(match_body, i)
                continue
            if ch == "'":
                ce = _is_char_literal_at(match_body, i)
                if ce is not None:
                    i = ce
                    continue
            if ch == "(":
                dp += 1
            elif ch == ")":
                dp = max(0, dp - 1)
            elif ch == "[":
                db += 1
            elif ch == "]":
                db = max(0, db - 1)
            elif ch == "{":
                dc += 1
            elif ch == "}":
                dc = max(0, dc - 1)
            elif match_body[i : i + 2] == "=>" and dp == 0 and db == 0 and dc == 0:
                arrow_pos = i
                break
            i += 1
        if arrow_pos == -1:
            break
        lhs = match_body[lhs_start:arrow_pos].strip()
        i = arrow_pos + 2
        while i < n and match_body[i] in " \t\r\n":
            i += 1
        if i >= n:
            break
        rhs_start = i
        if match_body[i] == "{":
            end_brace = _find_matching(match_body, i, "{", "}")
            rhs = match_body[rhs_start : end_brace + 1].strip()
            i = end_brace + 1
            if i < n and match_body[i] == ",":
                i += 1
        else:
            dp = db = dc = 0
            while i < n:
                ch = match_body[i]
                if ch == '"':
                    i = _skip_rust_string(match_body, i)
                    continue
                if ch == "'":
                    ce = _is_char_literal_at(match_body, i)
                    if ce is not None:
                        i = ce
                        continue
                if ch == "(":
                    dp += 1
                elif ch == ")":
                    dp = max(0, dp - 1)
                elif ch == "[":
                    db += 1
                elif ch == "]":
                    db = max(0, db - 1)
                elif ch == "{":
                    dc += 1
                elif ch == "}":
                    dc = max(0, dc - 1)
                elif ch == "," and dp == 0 and db == 0 and dc == 0:
                    break
                i += 1
            rhs = match_body[rhs_start:i].strip()
            if i < n and match_body[i] == ",":
                i += 1
        arms.append((lhs, rhs))
    return arms


def _find_match_arms_in_body(body: str, target_ident: str | None = None) -> list[tuple[str, str]] | None:
    """Find the primary `match <expr> { ... }` in `body` and return its arms."""
    pat = re.compile(r"\bmatch\s+([^{]+)\{")
    for m in pat.finditer(body):
        scrutinee = m.group(1).strip()
        if target_ident and scrutinee != target_ident and target_ident not in scrutinee:
            continue
        open_idx = m.end() - 1
        close_idx = _find_matching(body, open_idx, "{", "}")
        return _split_match_arms(body[open_idx + 1 : close_idx])
    return None


def _extract_array_len(expr: str) -> int | None:
    s = expr.strip()
    if s.startswith("&"):
        s = s[1:].strip()
    if not s.startswith("["):
        return None
    try:
        end = _find_matching(s, 0, "[", "]")
    except ValueError:
        return None
    inner = s[1:end].strip()
    if not inner:
        return 0
    return len(_split_top_level(inner, ","))


# ---------------------------------------------------------------------------
# Merging Schema + fr/de/nl Implementations
# ---------------------------------------------------------------------------


def _default_param_name(rust_type: str, idx: int) -> str:
    t = rust_type.strip()
    if t == "&str":
        return "value" if idx == 0 else f"arg{idx}"
    if t in ("i64", "usize", "u32", "i32", "i16"):
        return "n" if idx == 0 else f"arg{idx}"
    if t == "f64":
        return "value" if idx == 0 else f"arg{idx}"
    if t == "char":
        return "c" if idx == 0 else f"arg{idx}"
    return f"arg{idx}"


def _analyze_field_impls(
    dotted_path: str,
    field_schema: dict[str, Any],
    impls_by_lang: dict[str, dict[str, Any]],
    enums: dict[str, Any],
) -> None:
    """Enrich a schema field entry using parsed fr/de/nl implementations."""
    kind = field_schema["kind"]

    if kind == "str_array" and field_schema.get("length") is None:
        lengths = [
            _extract_array_len(info["expr"])
            for info in impls_by_lang.values()
            if info.get("expr")
        ]
        lengths = [x for x in lengths if x is not None]
        if lengths and len(set(lengths)) == 1:
            field_schema["sample_length"] = lengths[0]
        return

    if kind == "tuple2_list":
        lengths = [
            _extract_array_len(info["expr"])
            for info in impls_by_lang.values()
            if info.get("expr")
        ]
        lengths = [x for x in lengths if x is not None]
        if lengths and len(set(lengths)) == 1:
            field_schema["length"] = lengths[0]
        return

    if kind != "fn":
        return

    param_types: list[str] = field_schema.pop("param_types", [])
    ret_type: str = field_schema.pop("return_type", "")

    # Pick canonical non-wildcard parameter names (prefer fr -> de -> nl -> fallback)
    chosen_params: list[str] = []
    for idx, ptype in enumerate(param_types):
        pname = None
        for lang in LANG_DIRS:
            info = impls_by_lang.get(lang)
            if not info:
                continue
            lparams = info.get("params") or []
            if idx < len(lparams) and lparams[idx] and lparams[idx] != "_":
                pname = lparams[idx].lstrip("&")
                break
        if not pname:
            pname = _default_param_name(ptype, idx)
        chosen_params.append(pname)

    # Disambiguate duplicate param names if any
    seen_p: set[str] = set()
    params_meta: list[dict[str, str]] = []
    for idx, (pname, ptype) in enumerate(zip(chosen_params, param_types)):
        final = pname
        if final in seen_p:
            final = f"{pname}{idx}"
        seen_p.add(final)
        params_meta.append({"name": final, "rust_type": ptype})

    field_schema["params"] = params_meta
    field_schema["return_type"] = ret_type

    # Special cases & match-table detection
    # 1. External enum matchers
    if param_types == ["Missing"]:
        field_schema["kind"] = "match"
        field_schema["returns_option"] = False
        field_schema["has_default"] = False
        field_schema["enum_type"] = "Missing"
        field_schema["match_keys"] = list(enums.get("Missing", []))
        return

    if param_types == ["&Fault"]:
        field_schema["kind"] = "match"
        field_schema["returns_option"] = False
        field_schema["has_default"] = False
        field_schema["enum_type"] = "Fault"
        fault_map = enums.get("Fault", {})
        field_schema["match_keys"] = list(fault_map.keys())
        # Extract payload param names from fr/de/nl match arms
        variant_params: dict[str, list[str]] = {}
        for lang in LANG_DIRS:
            body = (impls_by_lang.get(lang) or {}).get("body", "")
            arms = _find_match_arms_in_body(body)
            if not arms:
                continue
            for lhs, _ in arms:
                vm = re.match(r"Fault::([A-Za-z_][A-Za-z0-9_]*)\(([^)]*)\)", lhs)
                if vm and vm.group(1) not in variant_params:
                    args = [a.strip() for a in vm.group(2).split(",") if a.strip()]
                    variant_params[vm.group(1)] = args
        if variant_params:
            field_schema["variant_params"] = variant_params
        return

    if param_types == ["SeatContainer"]:
        field_schema["kind"] = "match"
        field_schema["returns_option"] = False
        field_schema["has_default"] = False
        field_schema["enum_type"] = "SeatContainer"
        field_schema["match_keys"] = ["Pole", "Section", "Tribunal", "TribunalFonctionPublique"]
        field_schema["variant_params"] = {"Pole": ["n"], "Section": ["n"]}
        return

    if param_types == ["SeatChamber", "Option<&str>"]:
        field_schema["kind"] = "match"
        field_schema["returns_option"] = False
        field_schema["has_default"] = False
        field_schema["enum_type"] = "SeatChamber"
        field_schema["match_keys"] = [
            "Number",
            "Number_matters",
            "Letter",
            "Letter_matters",
            "Composed",
        ]
        field_schema["variant_params"] = {
            "Number": ["n"],
            "Number_matters": ["n", "matters"],
            "Letter": ["l"],
            "Letter_matters": ["l", "matters"],
            "Composed": ["a", "b"],
        }
        return

    if param_types == ["&SeatJoined"]:
        field_schema["kind"] = "match"
        field_schema["returns_option"] = False
        field_schema["has_default"] = False
        field_schema["enum_type"] = "SeatJoined"
        field_schema["match_keys"] = ["SubSections_1", "SubSections_other", "Chambers"]
        field_schema["variant_params"] = {
            "SubSections_1": ["numbers"],
            "SubSections_other": ["numbers"],
            "Chambers": ["numbers"],
        }
        return

    if dotted_path == "ReferentialUi.seat":
        field_schema["kind"] = "delegates"
        field_schema["delegates_to"] = "seat.json"
        return

    # 2. String/int lookup-table match functions
    is_str_or_int_lookup = (
        (
            param_types == ["&str"]
            and ret_type
            in (
                "Option<&'static str>",
                "&'static str",
                "&str",
                "&'static [&'static str]",
                "HeadCopy",
                "(&'static str, &'static str)",
            )
        )
        or (param_types == ["i16"] and ret_type == "&'static str")
    )
    if is_str_or_int_lookup:
        field_schema["kind"] = "match"
        field_schema["returns_option"] = ret_type.startswith("Option<")
        field_schema["has_default"] = True
        if ret_type == "&'static [&'static str]":
            field_schema["value_kind"] = "str_array"
        elif ret_type == "HeadCopy":
            field_schema["returns_struct"] = "HeadCopy"
        elif ret_type == "(&'static str, &'static str)":
            field_schema["value_kind"] = "tuple2"

        keys: set[str] = set()
        for lang in LANG_DIRS:
            info = impls_by_lang.get(lang)
            if not info:
                continue
            body = info.get("body", "")
            lparams = info.get("params") or []
            target = lparams[0].lstrip("&") if lparams and lparams[0] != "_" else None
            arms = _find_match_arms_in_body(body, target)
            if not arms:
                continue
            for lhs, _ in arms:
                if lhs.startswith("_"):
                    continue
                # Extract string literals or integer literals from LHS (supports OR-patterns `a | b`)
                str_lits = _extract_string_literals(lhs)
                if str_lits:
                    keys.update(str_lits)
                elif param_types == ["i16"]:
                    for part in lhs.split("|"):
                        tok = part.strip()
                        if re.fullmatch(r"-?\d+", tok):
                            keys.add(tok)
        field_schema["match_keys"] = sorted(keys)
        return

    # 3. `shell.located` has fr match vs de/nl direct template
    if dotted_path == "ShellUi.located":
        field_schema["kind"] = "fn"
        field_schema["allowed_placeholders"] = ["code", "name"]
        field_schema["required_placeholders"] = ["name"]
        return

    # 4. Special fixed-lookup numeric function `quantum.rate_group`
    if dotted_path == "QuantumUi.rate_group":
        field_schema["kind"] = "fn_arms"
        field_schema["arms"] = [str(i) for i in range(7)]
        field_schema["allowed_placeholders_by_arm"] = {str(i): [] for i in range(7)}
        field_schema["required_placeholders_by_arm"] = {str(i): [] for i in range(7)}
        return

    # 5. General `fn(...) -> String`: detect `fn_arms` vs single `fn` template
    _classify_fn_or_fn_arms(dotted_path, field_schema, impls_by_lang, params_meta)


def _is_ident_formatted_in_expr(expr: str, ident: str) -> bool:
    """Return True if `ident` is formatted or returned directly in a Rust expr."""
    stripped = expr.strip()
    if stripped == ident:
        return True
    for lit in _extract_string_literals(expr):
        if re.search(rf"\{{{re.escape(ident)}(?:[:}}])", lit):
            return True
    if re.search(rf"\bgroup_thousands\s*\([^,]+,\s*(?:i64::from\(\s*)?{re.escape(ident)}\b", expr):
        return True
    # Direct argument in format!("...", arg1, arg2) excluding `if cond { ... } else { ... }`
    for fm in re.finditer(r"\bformat!\s*\(", expr):
        open_p = fm.end() - 1
        try:
            close_p = _find_matching(expr, open_p, "(", ")")
        except ValueError:
            continue
        args = _split_top_level(expr[open_p + 1 : close_p], ",")
        for arg in args[1:]:
            a = arg.strip()
            if a == ident or re.fullmatch(rf"(?:&|\*|\bgroup_thousands\s*\([^)]*,\s*)?{re.escape(ident)}\)?", a):
                return True
    return False


def _is_param_formatted_in_other_arm(body: str, pname: str) -> bool:
    """Return True if parameter `pname` is formatted in the 'other' branch of `body`."""
    stripped = body.strip()
    # Check top-level `if pname == 1 { ... } else { ... }` or `if pname > 1 { ... } else { ... }`
    m_else = re.match(rf"^if\s+{re.escape(pname)}\s*(?:==|!=|>|<)\s*1\s*\{{", stripped)
    if m_else:
        open_b = m_else.end() - 1
        try:
            close_b = _find_matching(stripped, open_b, "{", "}")
            rest = stripped[close_b + 1 :].lstrip()
            if rest.startswith("else"):
                eb = rest.find("{")
                if eb != -1:
                    ec = _find_matching(rest, eb, "{", "}")
                    other_rhs = rest[eb + 1 : ec]
                    if re.match(rf"^if\s+{re.escape(pname)}\s*==\s*1\b", stripped):
                        return _is_ident_formatted_in_expr(other_rhs, pname)
                    return _is_ident_formatted_in_expr(stripped[open_b + 1 : close_b], pname)
        except ValueError:
            pass

    # Check `match pname { ... }` when it is the final/primary expression
    pat = re.compile(r"\bmatch\s+([^{]+)\{")
    for m in pat.finditer(body):
        scrutinee = m.group(1).strip()
        if scrutinee != pname and pname not in scrutinee:
            continue
        open_idx = m.end() - 1
        close_idx = _find_matching(body, open_idx, "{", "}")
        trailing = body[close_idx + 1 :].strip()
        if trailing and not trailing.startswith(";"):
            # `match` is followed by more code; check the trailing expression too
            if _is_ident_formatted_in_expr(trailing, pname):
                return True
        if body[: m.start()].rstrip().endswith("="):
            # Assigned to a `let` binding; check subsequent statements after `;`
            semi = trailing.find(";")
            if semi != -1 and _is_ident_formatted_in_expr(trailing[semi + 1 :], pname):
                return True
        arms = _split_match_arms(body[open_idx + 1 : close_idx])
        for lhs, rhs in reversed(arms):
            lhs_s = lhs.strip()
            if lhs_s in ("0", "1"):
                continue
            if _is_ident_formatted_in_expr(rhs, pname):
                return True
            if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", lhs_s) and lhs_s != "_":
                if _is_ident_formatted_in_expr(rhs, lhs_s):
                    return True
            return False
    return _is_ident_formatted_in_expr(body, pname)


def _extract_option_arm_exprs(body: str, opt_name: str) -> tuple[str | None, str | None]:
    """Return (some_expr, none_expr) extracted from an Option-matching Rust body."""
    m_let = re.search(rf"\blet\s+Some\([^)]*\)\s*=\s*{re.escape(opt_name)}\s+else\s*\{{", body)
    if m_let:
        open_b = m_let.end() - 1
        try:
            close_b = _find_matching(body, open_b, "{", "}")
            none_rhs = body[open_b + 1 : close_b].strip()
            some_rhs = body[close_b + 1 :].lstrip(";").strip()
            return some_rhs, none_rhs
        except ValueError:
            pass
    arms = _find_match_arms_in_body(body)
    if arms:
        some_rhs = None
        none_rhs = None
        for lhs, rhs in arms:
            if "Some(" in lhs and some_rhs is None:
                some_rhs = rhs
            elif lhs.strip() == "None" and none_rhs is None:
                none_rhs = rhs
        if some_rhs is not None or none_rhs is not None:
            return some_rhs, none_rhs
    return None, None


def _classify_fn_or_fn_arms(
    dotted_path: str,
    field_schema: dict[str, Any],
    impls_by_lang: dict[str, dict[str, Any]],
    params_meta: list[dict[str, str]],
) -> None:
    """Detect plural/Option/branching `fn_arms` vs plain `fn` template."""
    param_names = [p["name"] for p in params_meta]
    param_types = [p["rust_type"] for p in params_meta]
    bodies = [(impls_by_lang.get(lang) or {}).get("body", "") for lang in LANG_DIRS]
    nonempty_bodies = [b for b in bodies if b]
    combined = "\n".join(bodies)

    # Check specific multi-branch Rust functions cleanly via AST/pattern inspection
    if param_types == ["&[&str]"]:
        # e.g. Ui.list
        field_schema["kind"] = "fn_arms"
        field_schema["arms"] = ["0", "1", "other"]
        field_schema["allowed_placeholders_by_arm"] = {
            "0": [],
            "1": ["only"],
            "other": ["head", "last"],
        }
        field_schema["required_placeholders_by_arm"] = {
            "0": [],
            "1": ["only"],
            "other": ["head", "last"],
        }
        return

    if param_types == ["&[String]"]:
        # e.g. RedactUi.still_readable
        field_schema["kind"] = "fn"
        field_schema["allowed_placeholders"] = list(param_names)
        field_schema["required_placeholders"] = list(param_names)
        return

    # Option<...> parameter
    opt_indices = [i for i, t in enumerate(param_types) if t.startswith("Option<")]
    if opt_indices:
        field_schema["kind"] = "fn_arms"
        opt_idx = opt_indices[0]
        opt_type = param_types[opt_idx]
        opt_name = param_names[opt_idx]
        other_names = [n for idx, n in enumerate(param_names) if idx != opt_idx]

        # Extract inner bindings from `Some(...)` across fr/de/nl
        inner_names: list[str] = []
        if opt_type == "Option<(i32, i32)>":
            inner_names = ["min", "max"]
        elif opt_type == "Option<&str>":
            inner_names = [opt_name]
        elif opt_type == "Option<i64>":
            inner_names = [opt_name]
        elif opt_type == "Option<i32>":
            inner_names = [opt_name, "y"]

        has_count_arms = bool(re.search(r"Some\(\s*n\s*@\s*\(\s*0\s*\|\s*1\s*\)|Some\(\s*1\s*\)", combined))
        if has_count_arms:
            arms = ["none", "1", "other"]
            by_arm = {
                "none": list(other_names),
                "1": list(other_names) + list(inner_names),
                "other": list(other_names) + list(inner_names),
            }
            field_schema["arms"] = arms
            field_schema["optional_arms"] = ["0", "0_or_1"]
            field_schema["allowed_placeholders_by_arm"] = by_arm
            field_schema["required_placeholders_by_arm"] = {
                "none": list(other_names),
                "1": list(other_names),
                "other": list(other_names) + list(inner_names),
                "0": list(other_names),
                "0_or_1": list(other_names) + list(inner_names),
            }
        else:
            arms = ["some", "none"]
            optional_arms = ["fr"] if dotted_path == "ShellUi.site_description" else []
            by_arm = {
                "some": list(other_names) + list(inner_names),
                "none": list(other_names),
            }
            some_exprs: list[str] = []
            none_exprs: list[str] = []
            for b in nonempty_bodies:
                sr, nr = _extract_option_arm_exprs(b, opt_name)
                if sr is not None:
                    some_exprs.append(sr)
                if nr is not None:
                    none_exprs.append(nr)

            req_none = [
                n for n in other_names
                if none_exprs and all(_is_ident_formatted_in_expr(nr, n) for nr in none_exprs)
            ]
            req_some = [
                n for n in other_names
                if some_exprs and all(_is_ident_formatted_in_expr(sr, n) for sr in some_exprs)
            ]
            req_any_some: list[list[str]] = []

            if some_exprs and any("super::law_adjective(" in sr for sr in some_exprs):
                if "adjective" not in by_arm["some"]:
                    by_arm["some"].append("adjective")
                req_any_some.append([opt_name, "adjective"])
            elif opt_type == "Option<i32>" and inner_names:
                if some_exprs and all(
                    any(_is_ident_formatted_in_expr(sr, cand) for cand in inner_names)
                    for sr in some_exprs
                ):
                    req_any_some.append(list(inner_names))
            else:
                for iname in inner_names:
                    if some_exprs and all(_is_ident_formatted_in_expr(sr, iname) for sr in some_exprs):
                        req_some.append(iname)

            if optional_arms:
                by_arm["fr"] = []
                field_schema["optional_arms"] = optional_arms
            field_schema["arms"] = arms
            field_schema["allowed_placeholders_by_arm"] = by_arm
            req_by_arm: dict[str, list[str]] = {"some": req_some, "none": req_none}
            if optional_arms:
                req_by_arm["fr"] = []
            field_schema["required_placeholders_by_arm"] = req_by_arm
            if req_any_some:
                field_schema["required_any_placeholders_by_arm"] = {"some": req_any_some}
        return

    # `if page > 1` pattern
    if re.search(r"\bif\s+page\s*>\s*1\b", combined):
        field_schema["kind"] = "fn_arms"
        field_schema["arms"] = ["page_gt_1", "default"]
        no_page = [n for n in param_names if n != "page"]
        field_schema["allowed_placeholders_by_arm"] = {
            "page_gt_1": list(param_names),
            "default": no_page,
        }
        field_schema["required_placeholders_by_arm"] = {
            "page_gt_1": list(param_names),
            "default": list(no_page),
        }
        return

    # 2-count `(in_force, repealed)` in NormUi.section_count
    if len(param_types) == 2 and all(t == "usize" for t in param_types) and "match (" in combined:
        if "in_force" in param_names:
            field_schema["kind"] = "fn_arms"
            field_schema["arms"] = ["1_0", "other_0", "other_1", "other_other"]
            field_schema["allowed_placeholders_by_arm"] = {
                "1_0": [],
                "other_0": ["n", "in_force"],
                "other_1": ["n", "in_force"],
                "other_other": ["n", "m", "in_force", "repealed"],
            }
            field_schema["required_placeholders_by_arm"] = {
                "1_0": [],
                "other_0": [],
                "other_1": [],
                "other_other": [],
            }
            field_schema["required_any_placeholders_by_arm"] = {
                "other_0": [["n", "in_force"]],
                "other_1": [["n", "in_force"]],
                "other_other": [["n", "in_force"], ["m", "repealed"]],
            }
            return

    # `(total, total - placed)` in QuantumUi.coverage
    if dotted_path == "QuantumUi.coverage":
        field_schema["kind"] = "fn_arms"
        field_schema["arms"] = ["0", "all_placed", "other"]
        field_schema["allowed_placeholders_by_arm"] = {
            "0": [],
            "all_placed": ["total", "t"],
            "other": ["total", "t", "placed", "missing", "pct", "named"],
        }
        field_schema["required_placeholders_by_arm"] = {
            "0": [],
            "all_placed": [],
            "other": ["placed", "missing", "pct", "named"],
        }
        field_schema["required_any_placeholders_by_arm"] = {
            "all_placed": [["total", "t"]],
            "other": [["total", "t"]],
        }
        return

    # `QuantumUi.age_group`: band 0, 8, b
    if dotted_path == "QuantumUi.age_group":
        field_schema["kind"] = "fn_arms"
        field_schema["arms"] = ["0", "8", "other"]
        field_schema["allowed_placeholders_by_arm"] = {
            "0": [],
            "8": [],
            "other": ["band", "b", "min_age", "max_age"],
        }
        field_schema["required_placeholders_by_arm"] = {
            "0": [],
            "8": [],
            "other": [],
        }
        return

    # Numeric pluralization: detect `0 =>`, `1 =>`, `n > 1`, `n == 1`, `plural(`
    # Only apply to functions taking an integer count parameter (not f64).
    int_types = {"i64", "usize", "u32", "i32", "i16"}
    has_int_param = any(t in int_types for t in param_types)
    has_zero_arm = has_int_param and bool(re.search(r"(?:^|\n|\s)0\s*=>", combined))
    has_one_arm = has_int_param and bool(
        re.search(r"(?:^|\n|\s)1\s*=>|\bif\s+\w+\s*(?:==\s*1|>\s*1)|\bplural\(", combined)
    )
    if has_zero_arm or has_one_arm:
        field_schema["kind"] = "fn_arms"
        arms = ["0", "1", "other"] if has_zero_arm else ["1", "other"]
        field_schema["arms"] = arms
        field_schema["allowed_placeholders_by_arm"] = {arm: list(param_names) for arm in arms}
        non_int_params = [
            pname for pname, ptype in zip(param_names, param_types) if ptype not in int_types
        ]
        other_req = [
            pname
            for pname, ptype in zip(param_names, param_types)
            if ptype not in int_types
            or (
                nonempty_bodies
                and all(_is_param_formatted_in_other_arm(b, pname) for b in nonempty_bodies)
            )
        ]
        req_by_arm: dict[str, list[str]] = {}
        for arm in arms:
            if arm == "0":
                req_by_arm[arm] = []
            elif arm == "1":
                req_by_arm[arm] = list(non_int_params)
            else:
                req_by_arm[arm] = list(other_req)
        field_schema["required_placeholders_by_arm"] = req_by_arm
        return

    # Plain template `fn`
    field_schema["kind"] = "fn"
    allowed = list(param_names)
    required = list(param_names)

    # Special calendar template aliases for `dates.short_date` / `dates.long_date`
    if dotted_path in ("DatesUi.short_date", "DatesUi.long_date"):
        allowed = ["year", "month", "month_short", "month_name", "day", "day_ordinal"]
        required = ["year", "day"]
    elif dotted_path == "EntityUi.acronym":
        allowed = ["acronym"]
        required = ["acronym"]
    elif dotted_path == "SeatWords.mid":
        # May be a pass-through template "{label}" (with optional lower_first transform)
        allowed = list(param_names)
        required = list(param_names)

    field_schema["allowed_placeholders"] = allowed
    field_schema["required_placeholders"] = required


def _collect_lang_impls(i18n_dir: Path, structs: dict[str, dict[str, Any]]) -> dict[str, dict[str, dict[str, Any]]]:
    """Return {lang: {dotted_field_path: {'params': [...], 'body': ..., 'expr': ...}}}."""
    out: dict[str, dict[str, dict[str, Any]]] = {}
    for lang in LANG_DIRS:
        lang_dir = i18n_dir / lang
        if not lang_dir.exists():
            continue
        mod_src = (lang_dir / "mod.rs").read_text(encoding="utf-8")
        mod_fns, mod_consts = _parse_top_level_fns_and_consts(mod_src)
        lang_map: dict[str, dict[str, Any]] = {}

        # Ui static literal in <lang>/mod.rs
        ui_const_name = lang.upper()
        if ui_const_name in mod_consts:
            _walk_const_struct(
                "Ui",
                mod_consts[ui_const_name],
                structs,
                mod_fns,
                mod_consts,
                mod_fns,
                lang_map,
            )

        # Sub-modules
        for rs_file in sorted(lang_dir.glob("*.rs")):
            mod_name = rs_file.stem
            if mod_name == "mod":
                continue
            src = rs_file.read_text(encoding="utf-8")
            fns, consts = _parse_top_level_fns_and_consts(src)

            # Find matching root struct for this module
            root_struct = None
            for sname, sinfo in structs.items():
                if sinfo["module"] == mod_name and sname.endswith("Ui"):
                    root_struct = sname
                    break
            if root_struct:
                const_expr = consts.get(mod_name.upper())
                if const_expr is None and consts:
                    # Pick first pub const matching struct
                    for cname, cexpr in consts.items():
                        if cexpr.lstrip().startswith(root_struct):
                            const_expr = cexpr
                            break
                if const_expr:
                    _walk_const_struct(
                        root_struct,
                        const_expr,
                        structs,
                        fns,
                        consts,
                        mod_fns,
                        lang_map,
                    )

            # Special case: SeatWords const SEAT inside <lang>/referential.rs
            if mod_name == "referential" and "SEAT" in consts:
                _walk_const_struct(
                    "SeatWords",
                    consts["SEAT"],
                    structs,
                    fns,
                    consts,
                    mod_fns,
                    lang_map,
                )

        out[lang] = lang_map
    return out


def _walk_const_struct(
    struct_name: str,
    expr: str,
    structs: dict[str, dict[str, Any]],
    fns: dict[str, tuple[list[str], str]],
    consts: dict[str, str],
    mod_fns: dict[str, tuple[list[str], str]],
    out: dict[str, dict[str, Any]],
    prefix: str = "",
) -> None:
    sinfo = structs.get(struct_name)
    if not sinfo:
        return
    resolved_expr = consts.get(expr.strip(), expr)
    lit_fields = _parse_struct_literal_fields(resolved_expr)
    if not lit_fields:
        return

    path_prefix = prefix or struct_name
    for fname, fschema in sinfo["fields"].items():
        if fname not in lit_fields:
            continue
        rhs = lit_fields[fname].strip()
        dotted = f"{path_prefix}.{fname}"
        fkind = fschema["kind"]

        if fkind == "struct":
            sub_struct = fschema["struct"]
            if sub_struct in structs:
                _walk_const_struct(
                    sub_struct,
                    rhs,
                    structs,
                    fns,
                    consts,
                    mod_fns,
                    out,
                    prefix=dotted,
                )
            continue

        if fkind == "fn":
            closure = _parse_closure(rhs)
            if closure is not None:
                params, body = closure
                out[dotted] = {"params": params, "body": body, "expr": rhs}
            elif rhs.startswith("super::"):
                fn_name = rhs.split("::", 1)[1].strip()
                if fn_name in mod_fns:
                    params, body = mod_fns[fn_name]
                    out[dotted] = {"params": params, "body": body, "expr": rhs}
            elif rhs in fns:
                params, body = fns[rhs]
                out[dotted] = {"params": params, "body": body, "expr": rhs}
            else:
                out[dotted] = {"params": [], "body": rhs, "expr": rhs}
        else:
            out[dotted] = {"expr": rhs}


# ---------------------------------------------------------------------------
# Public Schema Extraction & Persistence API
# ---------------------------------------------------------------------------


def extract_schema(i18n_dir: Path | None = None) -> dict[str, Any]:
    """Dynamically parse Rust i18n source files and return the canonical schema dict."""
    root = Path(i18n_dir) if i18n_dir is not None else DEFAULT_I18N_DIR
    if not root.is_dir():
        raise FileNotFoundError(f"Rust i18n directory not found: {root}")

    enums = _extract_enums(root)

    all_structs: dict[str, dict[str, Any]] = {}
    modules: dict[str, dict[str, Any]] = {}
    zero_field_modules: list[str] = []

    top_rs = sorted(p for p in root.glob("*.rs"))
    for rs_path in top_rs:
        mod_name = rs_path.stem
        src = rs_path.read_text(encoding="utf-8")
        parsed = _parse_structs_in_file(src, mod_name)
        if not parsed:
            zero_field_modules.append(mod_name)
            continue

        all_structs.update(parsed)
        total_fields = sum(s["pub_field_count"] for s in parsed.values())
        part = (
            1
            if mod_name in PART_1_MODULES
            else 2
            if mod_name in PART_2_MODULES
            else 3
            if mod_name in PART_3_MODULES
            else None
        )
        if mod_name == "mod":
            ui_submodules = [
                fname
                for fname, finfo in parsed["Ui"]["fields"].items()
                if finfo["kind"] == "struct"
            ]
            modules["mod"] = {
                "json_file": "mod.json",
                "rust_file": "mod.rs",
                "part": part,
                "structs": list(parsed.keys()),
                "pub_field_count": total_fields,
                "top_level_keys": {
                    "held_in": {"struct": "HeldIn"},
                    "ui": {"struct": "Ui", "submodule_refs": ui_submodules},
                },
            }
        else:
            root_struct = next(
                (sname for sname in parsed if sname.endswith("Ui") or sname == "SeatWords"),
                list(parsed.keys())[0],
            )
            mod_entry: dict[str, Any] = {
                "json_file": f"{mod_name}.json",
                "rust_file": f"{mod_name}.rs",
                "part": part,
                "root_struct": root_struct,
                "structs": list(parsed.keys()),
                "pub_field_count": total_fields,
            }
            if mod_name == "seat":
                mod_entry["notes"] = "Referenced by ReferentialUi::seat via seat::compose(&SEAT, parts)."
            modules[mod_name] = mod_entry

    # Parse fr/, de/, nl/ implementations and enrich fn / match / array fields
    lang_impls = _collect_lang_impls(root, all_structs)
    enriched_structs: set[str] = set()

    def _enrich_struct(struct_name: str, prefix: str = "") -> None:
        if struct_name in enriched_structs:
            return
        enriched_structs.add(struct_name)
        sinfo = all_structs[struct_name]
        path_prefix = prefix or struct_name
        for fname, fschema in sinfo["fields"].items():
            dotted = f"{path_prefix}.{fname}"
            if fschema["kind"] == "struct" and fschema["struct"] in all_structs:
                sub = fschema["struct"]
                _enrich_struct(sub, prefix=dotted if sub == "AxisCopy" else "")
                continue

            # Gather implementations across fr/de/nl; check both dotted and Struct.field
            impls_for_field = {}
            for lang, lmap in lang_impls.items():
                if dotted in lmap:
                    impls_for_field[lang] = lmap[dotted]
                elif f"{struct_name}.{fname}" in lmap:
                    impls_for_field[lang] = lmap[f"{struct_name}.{fname}"]

            _analyze_field_impls(
                f"{struct_name}.{fname}",
                fschema,
                impls_for_field,
                enums,
            )

        # `AxisCopy.group` is instantiated 4 ways in QuantumUi (age, rate, cotation, year)
        if struct_name == "AxisCopy":
            grp = sinfo["fields"]["group"]
            grp["kind"] = "fn_or_fn_arms"
            grp["params"] = [{"name": "key", "rust_type": "i32"}]
            grp["allowed_placeholders"] = ["key", "band", "b", "min_age", "max_age", "half", "year"]
            grp["arms_variants"] = {
                "age": ["0", "8", "other"],
                "rate": [str(i) for i in range(7)],
                "cotation": None,
                "year": None,
            }
            sinfo["fields"]["tick"]["params"] = [{"name": "t", "rust_type": "f64"}]
            sinfo["fields"]["tick"]["allowed_placeholders"] = ["t"]
            sinfo["fields"]["tick"]["required_placeholders"] = ["t"]

    for sname in list(all_structs.keys()):
        if sname in ("Ui", "HeldIn", "SeatWords") or sname.endswith("Ui"):
            _enrich_struct(sname)
    for sname in list(all_structs.keys()):
        _enrich_struct(sname)

    part_counts = {
        "1": sum(m["pub_field_count"] for m in modules.values() if m["part"] == 1),
        "2": sum(m["pub_field_count"] for m in modules.values() if m["part"] == 2),
        "3": sum(m["pub_field_count"] for m in modules.values() if m["part"] == 3),
    }
    total_pub_fields = sum(s["pub_field_count"] for s in all_structs.values())

    return {
        "schema_version": "1.0.0",
        "source_tree": "packages/lj-web/src/i18n",
        "summary": {
            "top_level_files": len(top_rs),
            "modules_with_fields": len(modules),
            "zero_field_modules": zero_field_modules,
            "total_structs": len(all_structs),
            "total_pub_fields": total_pub_fields,
            "part_counts": part_counts,
        },
        "enums": enums,
        "modules": modules,
        "structs": all_structs,
    }


def write_base_schema(
    output_path: Path | None = None,
    i18n_dir: Path | None = None,
) -> dict[str, Any]:
    """Extract schema from Rust sources and write deterministic ``base_schema.json``."""
    schema = extract_schema(i18n_dir=i18n_dir)
    out_path = Path(output_path) if output_path is not None else DEFAULT_BASE_SCHEMA_PATH
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(
        json.dumps(schema, indent=2, ensure_ascii=False, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return schema


def load_base_schema(path: Path | None = None) -> dict[str, Any]:
    """Load ``base_schema.json`` from disk."""
    target = Path(path) if path is not None else DEFAULT_BASE_SCHEMA_PATH
    return json.loads(target.read_text(encoding="utf-8"))


# ---------------------------------------------------------------------------
# Draft 2020-12 JSON Schema Builder
# ---------------------------------------------------------------------------


def _json_schema_for_field(fschema: dict[str, Any], defs: dict[str, Any], structs: dict[str, Any]) -> dict[str, Any]:
    kind = fschema["kind"]
    if kind == "str":
        return {"type": "string"}
    if kind == "char":
        return {"type": "string", "minLength": 1, "maxLength": 1}
    if kind == "str_array":
        length = fschema.get("length")
        node: dict[str, Any] = {"type": "array", "items": {"type": "string"}}
        if length is not None:
            node["minItems"] = length
            node["maxItems"] = length
        return node
    if kind == "tuple2_list":
        node = {
            "type": "array",
            "items": {
                "type": "array",
                "prefixItems": [{"type": "string"}, {"type": "string"}],
                "minItems": 2,
                "maxItems": 2,
            },
        }
        if fschema.get("length") is not None:
            node["minItems"] = fschema["length"]
            node["maxItems"] = fschema["length"]
        return node
    if kind == "run_slice":
        return {"type": "array", "items": {"$ref": "#/$defs/Run"}}
    if kind == "run_slice_list":
        return {
            "type": "array",
            "items": {"type": "array", "items": {"$ref": "#/$defs/Run"}},
        }
    if kind == "block_slice":
        return {"type": "array", "items": {"$ref": "#/$defs/Block"}}
    if kind == "struct":
        sname = fschema["struct"]
        return {"$ref": f"#/$defs/{sname}"}
    if kind == "struct_slice":
        sname = fschema["struct"]
        return {"type": "array", "items": {"$ref": f"#/$defs/{sname}"}}
    if kind == "delegates":
        return {
            "type": "object",
            "required": ["$ref"],
            "properties": {"$ref": {"type": "string"}},
            "additionalProperties": False,
        }
    if kind == "fn":
        return {
            "type": "object",
            "required": ["kind", "params", "template"],
            "properties": {
                "kind": {"const": "fn"},
                "params": {"type": "array", "items": {"type": "string"}},
                "template": {"type": "string"},
                "transform": {"type": "string"},
            },
            "additionalProperties": False,
        }
    if kind == "fn_or_fn_arms":
        return {
            "oneOf": [
                {
                    "type": "object",
                    "required": ["kind", "params", "template"],
                    "properties": {
                        "kind": {"const": "fn"},
                        "params": {"type": "array", "items": {"type": "string"}},
                        "template": {"type": "string"},
                    },
                    "additionalProperties": False,
                },
                {
                    "type": "object",
                    "required": ["kind", "params", "arms"],
                    "properties": {
                        "kind": {"const": "fn_arms"},
                        "params": {"type": "array", "items": {"type": "string"}},
                        "arms": {
                            "type": "object",
                            "additionalProperties": {"type": "string"},
                        },
                    },
                    "additionalProperties": False,
                },
            ]
        }

    if kind == "fn_arms":
        arms = fschema.get("arms", [])
        optional_arms = fschema.get("optional_arms", [])
        arm_props = {a: {"type": "string"} for a in list(arms) + list(optional_arms)}
        return {
            "type": "object",
            "required": ["kind", "params", "arms"],
            "properties": {
                "kind": {"const": "fn_arms"},
                "params": {"type": "array", "items": {"type": "string"}},
                "arms": {
                    "type": "object",
                    "required": arms,
                    "properties": arm_props,
                    "additionalProperties": False,
                },
            },
            "additionalProperties": False,
        }
    if kind == "match":
        keys = fschema.get("match_keys", [])
        value_kind = fschema.get("value_kind")
        returns_struct = fschema.get("returns_struct")
        if value_kind == "str_array":
            val_schema: dict[str, Any] = {"type": "array", "items": {"type": "string"}}
        elif value_kind == "tuple2":
            val_schema = {
                "type": "array",
                "prefixItems": [{"type": "string"}, {"type": "string"}],
                "minItems": 2,
                "maxItems": 2,
            }
        elif returns_struct:
            val_schema = {"$ref": f"#/$defs/{returns_struct}"}
        else:
            val_schema = {"type": "string"}

        arm_props = {k: val_schema for k in keys}
        default_schema: dict[str, Any] = (
            {"anyOf": [val_schema, {"type": "null"}]}
            if fschema.get("returns_option") or not fschema.get("has_default", True)
            else val_schema
        )
        return {
            "type": "object",
            "required": ["kind", "params", "returns_option", "arms", "default"],
            "properties": {
                "kind": {"const": "match"},
                "params": {"type": "array", "items": {"type": "string"}},
                "returns_option": {"const": bool(fschema.get("returns_option"))},
                "arms": {
                    "type": "object",
                    "required": keys,
                    "properties": arm_props,
                    "additionalProperties": False,
                },
                "default": default_schema,
            },
            "additionalProperties": False,
        }
    return {}


def _build_shared_defs(schema: dict[str, Any]) -> dict[str, Any]:
    structs = schema["structs"]
    defs: dict[str, Any] = {
        "Run": {
            "oneOf": [
                {
                    "type": "object",
                    "required": ["type", "text"],
                    "properties": {
                        "type": {"enum": ["Text", "Strong", "Em", "Code"]},
                        "text": {"type": "string"},
                    },
                    "additionalProperties": False,
                },
                {
                    "type": "object",
                    "required": ["type", "label", "href"],
                    "properties": {
                        "type": {"enum": ["Link", "Local", "Download"]},
                        "label": {"type": "string"},
                        "href": {"type": "string"},
                    },
                    "additionalProperties": False,
                },
                {
                    "type": "object",
                    "required": ["type", "label", "path"],
                    "properties": {
                        "type": {"const": "File"},
                        "label": {"type": "string"},
                        "path": {"type": "string"},
                    },
                    "additionalProperties": False,
                },
            ]
        },
        "Block": {
            "oneOf": [
                {
                    "type": "object",
                    "required": ["type", "runs"],
                    "properties": {
                        "type": {"const": "Para"},
                        "runs": {"type": "array", "items": {"$ref": "#/$defs/Run"}},
                    },
                    "additionalProperties": False,
                },
                {
                    "type": "object",
                    "required": ["type", "items"],
                    "properties": {
                        "type": {"enum": ["List", "Address"]},
                        "items": {
                            "type": "array",
                            "items": {"type": "array", "items": {"$ref": "#/$defs/Run"}},
                        },
                    },
                    "additionalProperties": False,
                },
            ]
        },
    }

    for sname, sinfo in structs.items():
        if sname == "Ui":
            continue
        props = {
            fname: _json_schema_for_field(fschema, defs, structs)
            for fname, fschema in sinfo["fields"].items()
        }
        defs[sname] = {
            "type": "object",
            "required": list(sinfo["fields"].keys()),
            "properties": props,
            "additionalProperties": False,
        }

    # Special top-level Ui definition for mod.json where submodules are $ref objects
    ui_fields = structs["Ui"]["fields"]
    ui_props: dict[str, Any] = {}
    for fname, fschema in ui_fields.items():
        if fschema["kind"] == "struct":
            ui_props[fname] = {
                "type": "object",
                "required": ["$ref"],
                "properties": {"$ref": {"const": f"{fname}.json"}},
                "additionalProperties": False,
            }
        else:
            ui_props[fname] = _json_schema_for_field(fschema, defs, structs)
    defs["Ui"] = {
        "type": "object",
        "required": list(ui_fields.keys()),
        "properties": ui_props,
        "additionalProperties": False,
    }
    return defs


def build_module_json_schema(module: str, schema: dict[str, Any]) -> dict[str, Any]:
    """Build a Draft 2020-12 JSON Schema for a single module JSON file."""
    if module not in schema["modules"]:
        raise KeyError(f"Unknown i18n module: {module}")
    defs = _build_shared_defs(schema)
    if module == "mod":
        return {
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "LibreJustice Locale Module: mod.json",
            "$defs": defs,
            "type": "object",
            "required": ["held_in", "ui"],
            "properties": {
                "held_in": {"$ref": "#/$defs/HeldIn"},
                "ui": {"$ref": "#/$defs/Ui"},
            },
            "additionalProperties": False,
        }
    root_struct = schema["modules"][module]["root_struct"]
    return {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": f"LibreJustice Locale Module: {module}.json",
        "$defs": defs,
        "$ref": f"#/$defs/{root_struct}",
    }


def build_locale_json_schema(schema: dict[str, Any]) -> dict[str, Any]:
    """Build a Draft 2020-12 JSON Schema covering all 26 Rust-derived locale modules."""
    defs = _build_shared_defs(schema)
    module_schemas = {}
    for mod_name, minfo in schema["modules"].items():
        if mod_name == "mod":
            module_schemas["mod"] = {
                "type": "object",
                "required": ["held_in", "ui"],
                "properties": {
                    "held_in": {"$ref": "#/$defs/HeldIn"},
                    "ui": {"$ref": "#/$defs/Ui"},
                },
                "additionalProperties": False,
            }
        else:
            module_schemas[mod_name] = {"$ref": f"#/$defs/{minfo['root_struct']}"}

    return {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "LibreJustice Locale Catalog Schema (26 Rust i18n modules)",
        "$defs": defs,
        "type": "object",
        "required": sorted(module_schemas.keys()),
        "properties": module_schemas,
        "additionalProperties": False,
    }


# ---------------------------------------------------------------------------
# Semantic & Hygiene Validation
# ---------------------------------------------------------------------------


def _check_string_hygiene(text: str, path: str, errors: list[str]) -> None:
    if _HTML_TAG_RE.search(text):
        errors.append(f"{path}: HTML tag detected in {text!r}")
    if _HTML_ENTITY_RE.search(text):
        errors.append(f"{path}: HTML entity detected in {text!r}")
    if _PRINTF_RE.search(text):
        errors.append(f"{path}: printf placeholder (%s/%d/...) detected in {text!r}")


def _validate_run(run: Any, path: str, errors: list[str]) -> None:
    if not isinstance(run, dict):
        errors.append(f"{path}: Run must be an object, got {type(run).__name__}")
        return
    rtype = run.get("type")
    if rtype in ("Text", "Strong", "Em", "Code"):
        if set(run.keys()) != {"type", "text"} or not isinstance(run.get("text"), str):
            errors.append(f"{path}: Run::{rtype} must have exact keys {{type, text}} with string text")
        else:
            _check_string_hygiene(run["text"], f"{path}.text", errors)
    elif rtype in ("Link", "Local", "Download"):
        if (
            set(run.keys()) != {"type", "label", "href"}
            or not isinstance(run.get("label"), str)
            or not isinstance(run.get("href"), str)
        ):
            errors.append(f"{path}: Run::{rtype} must have exact keys {{type, label, href}}")
        else:
            _check_string_hygiene(run["label"], f"{path}.label", errors)
            _check_string_hygiene(run["href"], f"{path}.href", errors)
    elif rtype == "File":
        if (
            set(run.keys()) != {"type", "label", "path"}
            or not isinstance(run.get("label"), str)
            or not isinstance(run.get("path"), str)
        ):
            errors.append(f"{path}: Run::File must have exact keys {{type, label, path}}")
        else:
            _check_string_hygiene(run["label"], f"{path}.label", errors)
            _check_string_hygiene(run["path"], f"{path}.path", errors)
    else:
        errors.append(f"{path}: unknown Run type {rtype!r}")


def _validate_template_placeholders(
    template: str,
    allowed: set[str],
    required: set[str],
    path: str,
    errors: list[str],
    required_any: list[set[str]] | None = None,
) -> None:
    _check_string_hygiene(template, path, errors)
    found = set(_PLACEHOLDER_RE.findall(template))
    unknown = found - allowed
    if unknown:
        errors.append(f"{path}: unknown placeholder(s) {sorted(unknown)}; allowed={sorted(allowed)}")
    missing = required - found
    if missing:
        errors.append(f"{path}: missing required placeholder(s) {sorted(missing)}")
    for group in required_any or ():
        if not (found & group):
            errors.append(
                f"{path}: missing required placeholder (one of {sorted(group)})"
            )


def _validate_field(
    val: Any,
    fschema: dict[str, Any],
    structs: dict[str, Any],
    path: str,
    errors: list[str],
) -> None:
    kind = fschema["kind"]
    if kind == "str":
        if not isinstance(val, str):
            errors.append(f"{path}: expected str, got {type(val).__name__}")
        else:
            _check_string_hygiene(val, path, errors)
        return

    if kind == "char":
        if not isinstance(val, str) or len(val) != 1:
            errors.append(f"{path}: expected 1-char string, got {val!r}")
        else:
            _check_string_hygiene(val, path, errors)
        return

    if kind == "str_array":
        if not isinstance(val, list) or not all(isinstance(x, str) for x in val):
            errors.append(f"{path}: expected list[str]")
            return
        expected_len = fschema.get("length")
        if expected_len is not None and len(val) != expected_len:
            errors.append(f"{path}: expected {expected_len} items, got {len(val)}")
        for idx, item in enumerate(val):
            _check_string_hygiene(item, f"{path}[{idx}]", errors)
        return

    if kind == "tuple2_list":
        if not isinstance(val, list):
            errors.append(f"{path}: expected list of 2-item pairs")
            return
        expected_len = fschema.get("length")
        if expected_len is not None and len(val) != expected_len:
            errors.append(f"{path}: expected {expected_len} pairs, got {len(val)}")
        for idx, pair in enumerate(val):
            if not (
                isinstance(pair, list)
                and len(pair) == 2
                and isinstance(pair[0], str)
                and isinstance(pair[1], str)
            ):
                errors.append(f"{path}[{idx}]: expected [str, str] pair")
            else:
                _check_string_hygiene(pair[0], f"{path}[{idx}][0]", errors)
                _check_string_hygiene(pair[1], f"{path}[{idx}][1]", errors)
        return

    if kind == "run_slice":
        if not isinstance(val, list):
            errors.append(f"{path}: expected list[Run]")
            return
        for idx, run in enumerate(val):
            _validate_run(run, f"{path}[{idx}]", errors)
        return

    if kind == "run_slice_list":
        if not isinstance(val, list):
            errors.append(f"{path}: expected list[list[Run]]")
            return
        for idx, sub in enumerate(val):
            if not isinstance(sub, list):
                errors.append(f"{path}[{idx}]: expected list[Run]")
                continue
            for jdx, run in enumerate(sub):
                _validate_run(run, f"{path}[{idx}][{jdx}]", errors)
        return

    if kind == "block_slice":
        if not isinstance(val, list):
            errors.append(f"{path}: expected list[Block]")
            return
        for idx, blk in enumerate(val):
            if not isinstance(blk, dict):
                errors.append(f"{path}[{idx}]: Block must be object")
                continue
            btype = blk.get("type")
            if btype == "Para":
                runs = blk.get("runs")
                if not isinstance(runs, list):
                    errors.append(f"{path}[{idx}].runs: expected list[Run]")
                else:
                    for jdx, run in enumerate(runs):
                        _validate_run(run, f"{path}[{idx}].runs[{jdx}]", errors)
            elif btype in ("List", "Address"):
                items = blk.get("items")
                if not isinstance(items, list):
                    errors.append(f"{path}[{idx}].items: expected list[list[Run]]")
                else:
                    for jdx, sub in enumerate(items):
                        if not isinstance(sub, list):
                            errors.append(f"{path}[{idx}].items[{jdx}]: expected list[Run]")
                        else:
                            for kdx, run in enumerate(sub):
                                _validate_run(run, f"{path}[{idx}].items[{jdx}][{kdx}]", errors)
            else:
                errors.append(f"{path}[{idx}]: unknown Block type {btype!r}")
        return

    if kind == "struct":
        sname = fschema["struct"]
        _validate_struct(val, sname, structs, path, errors)
        return

    if kind == "struct_slice":
        if not isinstance(val, list):
            errors.append(f"{path}: expected list[{fschema['struct']}]")
            return
        for idx, item in enumerate(val):
            _validate_struct(item, fschema["struct"], structs, f"{path}[{idx}]", errors)
        return

    if kind == "delegates":
        if not isinstance(val, dict) or set(val.keys()) != {"$ref"} or not isinstance(val.get("$ref"), str):
            errors.append(f"{path}: expected {{\"$ref\": \"...\"}}")
        return

    expected_params = [p["name"] for p in fschema.get("params", [])]

    if kind == "fn":
        if not isinstance(val, dict) or val.get("kind") != "fn":
            errors.append(f"{path}: expected fn object")
            return
        allowed_keys = {"kind", "params", "template", "transform"}
        extra_keys = set(val.keys()) - allowed_keys
        if extra_keys:
            errors.append(f"{path}: unexpected keys {sorted(extra_keys)}")
        if val.get("params") != expected_params:
            errors.append(f"{path}.params: expected {expected_params}, got {val.get('params')}")
        tmpl = val.get("template")
        if not isinstance(tmpl, str):
            errors.append(f"{path}.template: expected str")
            return
        allowed_ph = set(fschema.get("allowed_placeholders", expected_params))
        required_ph = set(fschema.get("required_placeholders", []))
        _validate_template_placeholders(tmpl, allowed_ph, required_ph, f"{path}.template", errors)
        return

    if kind == "fn_or_fn_arms":
        if not isinstance(val, dict) or val.get("kind") not in ("fn", "fn_arms"):
            errors.append(f"{path}: expected fn or fn_arms object")
            return
        params_val = val.get("params")
        if not isinstance(params_val, list) or not all(isinstance(p, str) for p in params_val):
            errors.append(f"{path}.params: expected list[str]")
        if val["kind"] == "fn":
            extra_keys = set(val.keys()) - {"kind", "params", "template"}
            if extra_keys:
                errors.append(f"{path}: unexpected keys {sorted(extra_keys)}")
            tmpl = val.get("template")
            if not isinstance(tmpl, str):
                errors.append(f"{path}.template: expected str")
                return
            _validate_template_placeholders(
                tmpl,
                set(fschema.get("allowed_placeholders", expected_params)),
                set(),
                f"{path}.template",
                errors,
            )
        else:
            extra_keys = set(val.keys()) - {"kind", "params", "arms"}
            if extra_keys:
                errors.append(f"{path}: unexpected keys {sorted(extra_keys)}")
            arms = val.get("arms")
            if not isinstance(arms, dict) or not arms:
                errors.append(f"{path}.arms: expected non-empty object")
                return
            for arm_name, tmpl in arms.items():
                if not isinstance(tmpl, str):
                    errors.append(f"{path}.arms.{arm_name}: expected str")
                else:
                    _validate_template_placeholders(
                        tmpl,
                        set(fschema.get("allowed_placeholders", expected_params)),
                        set(),
                        f"{path}.arms.{arm_name}",
                        errors,
                    )
        return

    if kind == "fn_arms":
        if not isinstance(val, dict) or val.get("kind") != "fn_arms":
            errors.append(f"{path}: expected fn_arms object")
            return
        extra_keys = set(val.keys()) - {"kind", "params", "arms"}
        if extra_keys:
            errors.append(f"{path}: unexpected keys {sorted(extra_keys)}")
        if val.get("params") != expected_params:
            errors.append(f"{path}.params: expected {expected_params}, got {val.get('params')}")
        arms = val.get("arms")
        if not isinstance(arms, dict):
            errors.append(f"{path}.arms: expected object")
            return
        req_arms = set(fschema.get("arms", []))
        opt_arms = set(fschema.get("optional_arms", []))
        missing_arms = req_arms - set(arms.keys())
        extra_arms = set(arms.keys()) - (req_arms | opt_arms)
        if missing_arms:
            errors.append(f"{path}.arms: missing arm(s) {sorted(missing_arms)}")
        if extra_arms:
            errors.append(f"{path}.arms: extra arm(s) {sorted(extra_arms)}")
        by_arm = fschema.get("allowed_placeholders_by_arm", {})
        req_by_arm = fschema.get("required_placeholders_by_arm", {})
        req_any_by_arm = fschema.get("required_any_placeholders_by_arm", {})
        for arm_name, tmpl in arms.items():
            if not isinstance(tmpl, str):
                errors.append(f"{path}.arms.{arm_name}: expected str")
                continue
            allowed_ph = set(by_arm.get(arm_name, expected_params))
            required_ph = set(req_by_arm.get(arm_name, []))
            required_any_ph = [set(g) for g in req_any_by_arm.get(arm_name, [])]
            _validate_template_placeholders(
                tmpl,
                allowed_ph,
                required_ph,
                f"{path}.arms.{arm_name}",
                errors,
                required_any=required_any_ph,
            )
        return

    if kind == "match":
        if not isinstance(val, dict) or val.get("kind") != "match":
            errors.append(f"{path}: expected match object")
            return
        extra_keys = set(val.keys()) - {"kind", "params", "returns_option", "arms", "default"}
        if extra_keys:
            errors.append(f"{path}: unexpected keys {sorted(extra_keys)}")
        if val.get("params") != expected_params:
            errors.append(f"{path}.params: expected {expected_params}, got {val.get('params')}")
        exp_opt = bool(fschema.get("returns_option"))
        if val.get("returns_option") is not exp_opt:
            errors.append(
                f"{path}.returns_option: expected {exp_opt}, got {val.get('returns_option')}"
            )
        arms = val.get("arms")
        if not isinstance(arms, dict):
            errors.append(f"{path}.arms: expected object")
            return
        expected_keys = set(fschema.get("match_keys", []))
        actual_keys = set(arms.keys())
        missing = expected_keys - actual_keys
        extra = actual_keys - expected_keys
        if missing:
            errors.append(f"{path}.arms: missing match key(s) {sorted(missing)}")
        if extra:
            errors.append(f"{path}.arms: extra match key(s) {sorted(extra)}")

        value_kind = fschema.get("value_kind")
        returns_struct = fschema.get("returns_struct")
        variant_params = fschema.get("variant_params", {})

        def _validate_arm_val(v: Any, vpath: str, arm_key: str | None = None) -> None:
            if value_kind == "str_array":
                if not isinstance(v, list) or not all(isinstance(x, str) for x in v):
                    errors.append(f"{vpath}: expected list[str]")
                else:
                    for idx, item in enumerate(v):
                        _check_string_hygiene(item, f"{vpath}[{idx}]", errors)
            elif value_kind == "tuple2":
                if not (
                    isinstance(v, list)
                    and len(v) == 2
                    and isinstance(v[0], str)
                    and isinstance(v[1], str)
                ):
                    errors.append(f"{vpath}: expected [str, str]")
                else:
                    _check_string_hygiene(v[0], f"{vpath}[0]", errors)
                    _check_string_hygiene(v[1], f"{vpath}[1]", errors)
            elif returns_struct:
                _validate_struct(v, returns_struct, structs, vpath, errors)
            else:
                if not isinstance(v, str):
                    errors.append(f"{vpath}: expected str")
                else:
                    _check_string_hygiene(v, vpath, errors)
                    if arm_key and arm_key in variant_params:
                        allowed_ph = set(variant_params[arm_key])
                        required_ph = set(variant_params[arm_key])
                        if fschema.get("enum_type") == "SeatChamber" and arm_key == "Composed":
                            allowed_ph.add("matters")
                        _validate_template_placeholders(
                            v, allowed_ph, required_ph, vpath, errors
                        )
                    elif fschema.get("enum_type") in ("SeatContainer", "SeatChamber", "SeatJoined", "Fault"):
                        _validate_template_placeholders(v, set(), set(), vpath, errors)

        for k, v in arms.items():
            _validate_arm_val(v, f"{path}.arms[{k!r}]", arm_key=k)

        if "default" not in val:
            errors.append(f"{path}: missing required key 'default'")
        else:
            default_val = val["default"]
            if exp_opt or not fschema.get("has_default", True):
                if default_val is not None:
                    _validate_arm_val(default_val, f"{path}.default")
            else:
                if default_val is None:
                    errors.append(f"{path}.default: non-optional match requires a default value")
                else:
                    _validate_arm_val(default_val, f"{path}.default")
        return

    errors.append(f"{path}: unhandled field kind {kind!r}")


def _validate_struct(
    data: Any,
    struct_name: str,
    structs: dict[str, Any],
    path: str,
    errors: list[str],
) -> None:
    if not isinstance(data, dict):
        errors.append(f"{path}: expected object for {struct_name}, got {type(data).__name__}")
        return
    sinfo = structs[struct_name]
    expected_fields = sinfo["fields"]
    missing = set(expected_fields.keys()) - set(data.keys())
    extra = set(data.keys()) - set(expected_fields.keys())
    if missing:
        errors.append(f"{path}: missing field(s) {sorted(missing)}")
    if extra:
        errors.append(f"{path}: extra field(s) {sorted(extra)}")
    for fname, fschema in expected_fields.items():
        if fname in data:
            _validate_field(data[fname], fschema, structs, f"{path}.{fname}", errors)


def validate_module_locale(
    module: str,
    data: dict[str, Any],
    schema: dict[str, Any] | None = None,
) -> list[str]:
    """Validate a single locale module JSON object against ``schema``."""
    sch = schema if schema is not None else load_base_schema()
    if module not in sch["modules"]:
        return [f"{module}: unknown module"]
    errors: list[str] = []
    structs = sch["structs"]

    if module == "mod":
        if not isinstance(data, dict):
            return ["mod: expected object"]
        expected_top = {"held_in", "ui"}
        missing = expected_top - set(data.keys())
        extra = set(data.keys()) - expected_top
        if missing:
            errors.append(f"mod: missing top-level key(s) {sorted(missing)}")
        if extra:
            errors.append(f"mod: extra top-level key(s) {sorted(extra)}")
        if "held_in" in data:
            _validate_struct(data["held_in"], "HeldIn", structs, "mod.held_in", errors)
        if "ui" in data:
            ui_data = data["ui"]
            if not isinstance(ui_data, dict):
                errors.append("mod.ui: expected object")
            else:
                ui_fields = structs["Ui"]["fields"]
                ui_missing = set(ui_fields.keys()) - set(ui_data.keys())
                ui_extra = set(ui_data.keys()) - set(ui_fields.keys())
                if ui_missing:
                    errors.append(f"mod.ui: missing key(s) {sorted(ui_missing)}")
                if ui_extra:
                    errors.append(f"mod.ui: extra key(s) {sorted(ui_extra)}")
                for fname, fschema in ui_fields.items():
                    if fname not in ui_data:
                        continue
                    if fschema["kind"] == "struct":
                        expected_ref = f"{fname}.json"
                        val = ui_data[fname]
                        if not isinstance(val, dict) or val != {"$ref": expected_ref}:
                            errors.append(
                                f"mod.ui.{fname}: expected {{\"$ref\": {expected_ref!r}}}, got {val!r}"
                            )
                    else:
                        _validate_field(
                            ui_data[fname], fschema, structs, f"mod.ui.{fname}", errors
                        )
        return errors

    root_struct = sch["modules"][module]["root_struct"]
    _validate_struct(data, root_struct, structs, module, errors)
    return errors


def validate_all_locales(
    locales_dir: Path,
    schema: dict[str, Any] | None = None,
) -> list[str]:
    """Validate all 26 Rust-derived locale JSON files in ``locales_dir``."""
    sch = schema if schema is not None else load_base_schema()
    errors: list[str] = []
    ldir = Path(locales_dir)
    for mod_name, minfo in sorted(sch["modules"].items()):
        jpath = ldir / minfo["json_file"]
        if not jpath.exists():
            errors.append(f"{mod_name}: missing locale file {jpath}")
            continue
        try:
            data = json.loads(jpath.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            errors.append(f"{mod_name}: invalid JSON in {jpath}: {exc}")
            continue
        errors.extend(validate_module_locale(mod_name, data, sch))
    return errors


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Extract and verify the 1,260-field Rust i18n schema."
    )
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument(
        "--write",
        action="store_true",
        help="Extract schema from Rust sources and write pt-BR/base_schema.json.",
    )
    group.add_argument(
        "--check",
        action="store_true",
        help="Verify Rust sources match pt-BR/base_schema.json and field counts hold.",
    )
    parser.add_argument(
        "--i18n-dir",
        type=Path,
        default=DEFAULT_I18N_DIR,
        help="Path to packages/lj-web/src/i18n.",
    )
    parser.add_argument(
        "--schema-path",
        type=Path,
        default=DEFAULT_BASE_SCHEMA_PATH,
        help="Path to base_schema.json.",
    )
    args = parser.parse_args(argv)

    if args.write:
        schema = write_base_schema(output_path=args.schema_path, i18n_dir=args.i18n_dir)
        s = schema["summary"]
        print(
            f"Wrote {args.schema_path}: {s['total_structs']} structs, "
            f"{s['total_pub_fields']} pub fields (parts={s['part_counts']})."
        )
        return 0

    extracted = extract_schema(i18n_dir=args.i18n_dir)
    s = extracted["summary"]
    if s["total_structs"] != 34 or s["total_pub_fields"] != 1260:
        print(
            f"ERROR: expected 34 structs / 1260 pub fields, got {s['total_structs']} / {s['total_pub_fields']}",
            file=sys.stderr,
        )
        return 1
    if not args.schema_path.exists():
        print(f"ERROR: missing {args.schema_path}", file=sys.stderr)
        return 1
    on_disk = load_base_schema(args.schema_path)
    if json.dumps(extracted, sort_keys=True) != json.dumps(on_disk, sort_keys=True):
        print(
            f"ERROR: {args.schema_path} is out of date vs {args.i18n_dir}; run with --write.",
            file=sys.stderr,
        )
        return 1
    print(
        f"OK: {args.schema_path} matches {args.i18n_dir} "
        f"({s['total_structs']} structs, {s['total_pub_fields']} pub fields, parts={s['part_counts']})."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
