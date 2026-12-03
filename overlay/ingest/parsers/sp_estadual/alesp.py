from __future__ import annotations

import hashlib
import html as html_lib
import http.client
import json
import os
import re
import tempfile
import time
import unicodedata
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from collections import Counter
from dataclasses import dataclass, field
from datetime import date, timedelta
from html.parser import HTMLParser
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import (
    FailedRecord,
    IncompleteInventoryError,
    InventoryResult,
    now_iso_utc,
)

REPO_ROOT = Path(__file__).resolve().parents[4]

DATE_RE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
LEXML_URN_RE = re.compile(
    r"^urn:lex:br([;:][a-z0-9._-]+)+:[0-9]{4}(-[0-9]{2}-[0-9]{2})?;[a-z0-9._-]+$"
)
SYNTHETIC_URN_RE = re.compile(
    r"^urn:jl:[a-z0-9_]+:[a-z0-9._-]+:[0-9]{4}-[0-9]{2}-[0-9]{2};[a-zA-Z0-9._-]+$"
)

ALESP_CE_URN = "urn:lex:br;sao.paulo:estadual:constituicao:1989-10-05;seq-alesp-155101"
ALESP_REPO_ACT_URL = (
    "https://www.al.sp.gov.br/repositorio/legislacao/"
    "{doc_type}/{year}/{doc_type}-{number}-{dd}.{mm}.{yyyy}.html"
)
ALESP_NORMA_URL = "https://www.al.sp.gov.br/norma/{id_norma}"
LEXML_RESOLVER_URL = "https://www.lexml.gov.br/urn/{urn}"

DEFAULT_ID_TIPO_MAP: dict[str, str] = {
    "1": "decreto.lei.complementar",
    "2": "lei.complementar",
    "3": "decreto",
    "9": "lei",
    "12": "decisao.da.mesa",
    "14": "resolucao",
    "19": "resolucao.da.alesp",
    "21": "ato.da.mesa",
    "22": "ato.do.presidente",
    "23": "decisao.do.presidente",
    "25": "decreto.lei",
    "28": "decreto.legislativo",
    "55": "emenda.constitucional",
    "59": "constituicao",
}

_BILL_DOC_TYPES = frozenset(
    {"pl", "plc", "plp", "pec", "pdl", "pr", "projeto.de.lei", "projeto_de_lei"}
)

_MONTHS_PT: dict[str, int] = {
    "janeiro": 1,
    "fevereiro": 2,
    "marco": 3,
    "abril": 4,
    "maio": 5,
    "junho": 6,
    "julho": 7,
    "agosto": 8,
    "setembro": 9,
    "outubro": 10,
    "novembro": 11,
    "dezembro": 12,
}

_ART_START_RE = re.compile(
    r"^(?:Artigo|Art\.?)\s*"
    r"(?P<num>\d+(?:\.\d{3})*)"
    r"(?P<ord>\.?[ºo°])?"
    r"(?P<suffix>(?:-[A-Za-z]+)*)"
    r"(?P<rest>.*)$",
    re.IGNORECASE,
)

_HEADING_RE = re.compile(
    r"^(PRE[ÂA]MBULO|LIVRO|T[ÍI]TULO|CAP[ÍI]TULO|SE[ÇC][ÃA]O|SUBSE[ÇC][ÃA]O|PARTE|"
    r"DISPOSI[ÇC][ÕO]ES\s+(?:GERAIS|FINAIS|TRANSIT[ÓO]RIAS|PRELIMINARES)|"
    r"ATO\s+DAS\s+DISPOSI[ÇC][ÕO]ES)\b",
    re.IGNORECASE,
)

_RETIFICACAO_RE = re.compile(r"^retifica[çc][ãa]o\b", re.IGNORECASE)
_CLOSING_RE = re.compile(
    r"^(?:Pal[áa]cio\s+dos\s+Bandeirantes|Publicada\s+na\s+Assessoria\s+T[ée]cnico-Legislativa|"
    r"Assembleia\s+Legislativa\s+do\s+Estado\s+de\s+S[ãa]o\s+Paulo,\s+aos)\b",
    re.IGNORECASE,
)

_STRIKE_TAGS = frozenset({"s", "strike", "del"})
_EM_TAGS = frozenset({"em", "i"})
_BLOCK_TAGS = frozenset({"p", "div", "dir", "li", "h1", "h2", "h3", "h4", "h5", "h6", "tr"})
_SKIP_TAGS = frozenset({"script", "style", "noscript", "nav", "header", "footer"})

_TITLE_ACT_RE = re.compile(
    r"(?P<kind>CONSTITUI[ÇC][ÃA]O\s+ESTADUAL|EMENDA\s+CONSTITUCIONAL|"
    r"LEI\s+COMPLEMENTAR|DECRETO-LEI|DECRETO\s+LEGISLATIVO|DECRETO|LEI|RESOLU[ÇC][ÃA]O)"
    r"(?:\s+(?:ESTADUAL|N[.ºo°]*)\s*(?P<num>\d+(?:\.\d+)*))?"
    r",?\s+DE\s+(?P<day>\d{1,2})[ºo°]?\s+DE\s+(?P<month>[A-Za-zÀ-ÖØ-öø-ÿ]+)\s+DE\s+(?P<year>\d{4})",
    re.IGNORECASE,
)

_AMENDING_CITE_RE = re.compile(
    r"(?P<kind>Emenda\s+Constitucional|Lei\s+Complementar|Decreto-Lei|Decreto|Lei|Resolu[çc][ãa]o)"
    r"\s+n[.ºo°]*\s*(?P<num>\d+(?:\.\d+)*)"
    r"(?:,\s*de\s+(?P<day>\d{1,2})/(?P<month>\d{2})/(?P<year>\d{4}))?",
    re.IGNORECASE,
)


def _strip_accents_lower(text: str) -> str:
    nfkd = unicodedata.normalize("NFKD", text)
    return "".join(ch for ch in nfkd if not unicodedata.combining(ch)).lower()


def _strip_accents_upper(text: str) -> str:
    return _strip_accents_lower(text).upper()


def _is_valid_iso_date(value: str | None) -> bool:
    if not isinstance(value, str) or not DATE_RE.fullmatch(value):
        return False
    try:
        date.fromisoformat(value)
        return True
    except ValueError:
        return False


def _parse_br_date(raw: str | None) -> str | None:
    if not raw:
        return None
    s = raw.strip()
    if _is_valid_iso_date(s):
        return s
    m = re.search(r"(\d{2})[/-](\d{2})[/-](\d{4})", s)
    if m:
        iso = f"{m.group(3)}-{m.group(2)}-{m.group(1)}"
        return iso if _is_valid_iso_date(iso) else None
    m2 = re.search(r"(\d{2})[/-](\d{2})[/-](\d{2})\b", s)
    if m2:
        yr = int(m2.group(3))
        full_yr = 1900 + yr if yr >= 50 else 2000 + yr
        iso = f"{full_yr:04d}-{m2.group(2)}-{m2.group(1)}"
        return iso if _is_valid_iso_date(iso) else None
    return None


def _parse_xml_date(raw: str | None) -> str | None:
    if not raw:
        return None
    s = raw.strip()
    if _is_valid_iso_date(s):
        return s
    m = re.fullmatch(r"(\d{1,2})[/-](\d{1,2})[/-](\d{4})", s)
    if m:
        iso = f"{int(m.group(3)):04d}-{int(m.group(2)):02d}-{int(m.group(1)):02d}"
        return iso if _is_valid_iso_date(iso) else None
    return None


_INLINE_EM_EDITORIAL_RE = re.compile(
    r"^(?:[-–—\s]*\(?)?(?:"
    r"(?:[\"'“].+?[\"'”]\s+(?:com\s+)?)?"
    r"(?:reda[çc][ãa]o\s+dad[ao]|"
    r"acrescentad[ao]|"
    r"inclu[íi]d[ao]|"
    r"revogad[ao]|"
    r"alterad[ao]|"
    r"com\s+reda[çc][ãa]o\s+dad[ao]|"
    r"nr\b|"
    r"vide\b|"
    r"declarad[ao]\s+inconstitucional|"
    r"com\s+efic[áa]cia\s+suspensa)"
    r"|(?:artigo|art\.?|§|par[áa]grafo|inciso|al[íi]nea)\b.*\b"
    r"(?:reda[çc][ãa]o\s+dad[ao]|acrescentad[ao]|inclu[íi]d[ao]|revogad[ao]|alterad[ao]))",
    re.IGNORECASE,
)


def _kind_to_doc_type(kind_raw: str) -> str:
    norm = re.sub(r"\s+", " ", _strip_accents_lower(kind_raw)).strip()
    if "constituicao" in norm:
        return "constituicao"
    if "emenda constitucional" in norm:
        return "emenda.constitucional"
    if "lei complementar" in norm:
        return "lei.complementar"
    if "decreto-lei" in norm or "decreto lei" in norm:
        return "decreto.lei"
    if "decreto legislativo" in norm:
        return "decreto.legislativo"
    if "decreto" in norm:
        return "decreto"
    if "resolucao" in norm:
        return "resolucao"
    if "lei" in norm:
        return "lei"
    return "norma"


def _build_urn(
    *,
    doc_type: str,
    date_str: str,
    number: str,
    id_norma: str | None = None,
) -> str:
    if doc_type == "constituicao" and date_str == "1989-10-05":
        return ALESP_CE_URN
    if id_norma == "155101":
        return ALESP_CE_URN

    clean_dt = re.sub(r"[^a-z0-9._-]", "", doc_type.lower()) or "norma"
    clean_num = re.sub(r"[^a-z0-9._-]", "", number.replace(".", "").lower())
    if not clean_num:
        clean_num = f"seq-alesp-{id_norma}" if id_norma else "0"
    candidate = f"urn:lex:br;sao.paulo:estadual:{clean_dt}:{date_str};{clean_num}"
    if LEXML_URN_RE.fullmatch(candidate):
        return candidate
    fallback_num = re.sub(r"[^a-zA-Z0-9._-]", "", number) or "0"
    return f"urn:jl:sp_estadual:{clean_dt}:{date_str};{fallback_num}"


def resolve_local_path(raw: str) -> Path:
    text = raw.strip()
    if text.startswith("file:///"):
        return Path(text[len("file://") :])
    for prefix in ("file://", "fixture://"):
        if text.startswith(prefix):
            text = text[len(prefix) :]
            break
    candidate = Path(text)
    if candidate.exists():
        return candidate
    repo_candidate = REPO_ROOT / text
    if repo_candidate.exists():
        return repo_candidate
    return candidate


def _get_cache_dir(manifest: dict[str, Any] | None = None) -> Path | None:
    env_dir = os.environ.get("JL_CACHE_DIR", "").strip()
    if not env_dir:
        return None
    src_id = str((manifest or {}).get("source_id") or "sp_estadual")
    return Path(env_dir) / src_id


def _atomic_write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.name}.", dir=str(path.parent))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as fh:
            fh.write(data)
        os.replace(tmp_path, path)
    except Exception:
        if tmp_path.exists():
            tmp_path.unlink()
        raise


def fetch_bytes_with_retry(url: str, *, retries: int = 3, timeout: int = 25) -> bytes:
    last_err: Exception | None = None
    for attempt in range(retries):
        try:
            req = urllib.request.Request(
                url,
                headers={
                    "User-Agent": "Mozilla/5.0 (compatible; JusticaLivre/1.0)",
                    "Accept": "*/*",
                },
            )
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return resp.read()
        except urllib.error.HTTPError as exc:
            last_err = exc
            if exc.code in (400, 401, 403, 404, 410):
                raise
        except (http.client.IncompleteRead, OSError, urllib.error.URLError) as exc:
            last_err = exc
        if attempt + 1 < retries:
            time.sleep(0.3 * (attempt + 1))
    assert last_err is not None
    raise last_err


def _is_complete_html(text: str) -> bool:
    return bool(text.strip()) and bool(re.search(r"</(?:html|body)\s*>", text, re.IGNORECASE))


def _fetch_cached_or_remote(
    url: str,
    *,
    kind: str,
    manifest: dict[str, Any] | None = None,
) -> bytes:
    cdir = _get_cache_dir(manifest)
    cache_file: Path | None = None
    if cdir is not None:
        key = hashlib.sha256(url.encode("utf-8")).hexdigest()[:16]
        ext = ".xml" if kind == "xml" else ".html"
        cache_file = cdir / f"{kind}_{key}{ext}"
        if cache_file.exists() and cache_file.stat().st_size > 0:
            cached = cache_file.read_bytes()
            if kind == "xml":
                try:
                    ET.fromstring(cached)
                    return cached
                except ET.ParseError:
                    cache_file.unlink(missing_ok=True)
            else:
                if _is_complete_html(cached.decode("utf-8", errors="replace")):
                    return cached
                cache_file.unlink(missing_ok=True)

    data = fetch_bytes_with_retry(url)
    if cache_file is not None and data:
        if kind == "xml":
            try:
                ET.fromstring(data)
                _atomic_write_bytes(cache_file, data)
            except ET.ParseError:
                pass
        elif _is_complete_html(data.decode("utf-8", errors="replace")):
            _atomic_write_bytes(cache_file, data)
    return data


# ---------------------------------------------------------------------------
# HTML Parsing for ALESP & Fazenda SP
# ---------------------------------------------------------------------------


@dataclass
class _HtmlBlock:
    tag: str
    operative_text: str
    struck_text: str
    em_text: str
    has_non_em_operative: bool
    annotations: list[tuple[str, str]] = field(default_factory=list)
    has_anotacao_attr: bool = False
    inline_editorial_notes: list[str] = field(default_factory=list)

    @property
    def all_struck(self) -> bool:
        return not self.operative_text and bool(self.struck_text)

    @property
    def is_editorial(self) -> bool:
        if not self.operative_text:
            return False
        if not self.has_non_em_operative and bool(self.em_text):
            return True
        return False


class _AlespHTMLParser(HTMLParser):
    """Structured HTML parser preserving <s>/<em> semantics and SharePoint fields."""

    def __init__(self, *, scope_id: str | None = None) -> None:
        super().__init__(convert_charrefs=True)
        self.blocks: list[_HtmlBlock] = []
        self.og_title: str | None = None
        self.og_url: str | None = None
        self.page_title: str | None = None
        self.meta_fields: dict[str, str] = {}
        self.raw_links: list[tuple[str, str]] = []
        self.has_compilacao_link: bool = False
        self.has_anotacao_attr: bool = False
        self.has_ultima_atualizacao: bool = False
        self.has_strike_tags: bool = False

        self._scope_id = scope_id
        self._scope_depth: int | None = None
        self._in_title = False
        self._title_buf: list[str] = []

        self._capture_meta_id: str | None = None
        self._capture_meta_depth: int = 0
        self._capture_meta_buf: list[str] = []

        self._skip_stack: list[str] = []
        self._strike_depth = 0
        self._em_depth = 0
        self._cur_tag: str | None = None
        self._op_buf: list[str] = []
        self._op_segments: list[tuple[bool, str]] = []
        self._struck_buf: list[str] = []
        self._em_buf: list[str] = []
        self._has_non_em_op = False
        self._cur_annotations: list[tuple[str, str]] = []
        self._cur_has_anotacao = False

    def _in_scope(self) -> bool:
        return self._scope_id is None or self._scope_depth is not None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        t = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        elem_id = attr_map.get("id", "")

        if self._scope_id is not None:
            if self._scope_depth is not None:
                self._scope_depth += 1
            elif elem_id == self._scope_id:
                self._scope_depth = 1

        if t == "meta":
            prop = attr_map.get("property", "").lower()
            if prop == "og:title" and attr_map.get("content"):
                self.og_title = html_lib.unescape(attr_map["content"]).strip()
            elif prop == "og:url" and attr_map.get("content"):
                self.og_url = html_lib.unescape(attr_map["content"]).strip()
            return

        if t == "title" and self.page_title is None:
            self._in_title = True
            self._title_buf.clear()
            return

        if elem_id in {
            "txtNome",
            "ddlTipo",
            "txtNumDoe",
            "txtDataAto",
            "txtDataPublicacao",
            "txtEmenta",
        }:
            self._capture_meta_id = elem_id
            self._capture_meta_depth = 1
            self._capture_meta_buf.clear()
        elif self._capture_meta_id is not None:
            self._capture_meta_depth += 1

        if t in _SKIP_TAGS:
            self._skip_stack.append(t)
            return
        if self._skip_stack:
            return

        if t == "a":
            href = attr_map.get("href", "")
            anot_id = attr_map.get("data-idanotacao", "")
            if href:
                self.raw_links.append((href, anot_id))
                if "compilacao-" in href.lower():
                    self.has_compilacao_link = True
            if anot_id:
                self.has_anotacao_attr = True
                if self._in_scope():
                    self._cur_has_anotacao = True
                    self._cur_annotations.append((anot_id, href))

        if not self._in_scope():
            return

        if t in _STRIKE_TAGS:
            self._strike_depth += 1
            self.has_strike_tags = True
            return
        if t in _EM_TAGS:
            self._em_depth += 1
            return

        if t in _BLOCK_TAGS:
            self._flush()
            self._cur_tag = t
        elif t == "br":
            if self._strike_depth > 0:
                self._struck_buf.append("\uE000")
            else:
                self._op_buf.append("\uE000")
                self._op_segments.append((self._em_depth > 0, "\uE000"))
                if self._em_depth > 0:
                    self._em_buf.append("\uE000")

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()

        if t == "title" and self._in_title:
            self._in_title = False
            txt = re.sub(r"\s+", " ", html_lib.unescape("".join(self._title_buf))).strip()
            if txt and self.page_title is None:
                self.page_title = txt
            self._title_buf.clear()

        if self._capture_meta_id is not None:
            self._capture_meta_depth -= 1
            if self._capture_meta_depth <= 0:
                val = re.sub(
                    r"\s+", " ", html_lib.unescape("".join(self._capture_meta_buf))
                ).strip()
                self.meta_fields[self._capture_meta_id] = val
                self._capture_meta_id = None
                self._capture_meta_buf.clear()

        if self._skip_stack:
            if self._skip_stack[-1] == t:
                self._skip_stack.pop()
            elif t in self._skip_stack:
                idx = len(self._skip_stack) - 1 - self._skip_stack[::-1].index(t)
                del self._skip_stack[idx:]
        elif self._in_scope():
            if t in _STRIKE_TAGS:
                if self._strike_depth > 0:
                    self._strike_depth -= 1
            elif t in _EM_TAGS:
                if self._em_depth > 0:
                    self._em_depth -= 1
            elif t in _BLOCK_TAGS:
                self._flush()

        if self._scope_id is not None and self._scope_depth is not None:
            self._scope_depth -= 1
            if self._scope_depth <= 0:
                self._flush()
                self._scope_depth = None

    def handle_data(self, data: str) -> None:
        if self._in_title:
            self._title_buf.append(data)
        if self._capture_meta_id is not None:
            self._capture_meta_buf.append(data)
        if self._skip_stack or not self._in_scope():
            return
        if self._strike_depth > 0:
            self._struck_buf.append(data)
        else:
            self._op_buf.append(data)
            self._op_segments.append((self._em_depth > 0, data))
            if self._em_depth > 0:
                self._em_buf.append(data)
            elif data.strip():
                self._has_non_em_op = True

    def _clean_text(self, raw: str, *, preserve_newlines: bool = False) -> str:
        text = html_lib.unescape(raw).replace("\xa0", " ")
        # Literal newlines/tabs in HTML source are whitespace; only <br> (\uE000) breaks lines.
        text = re.sub(r"[\r\n\t]+", " ", text)
        if preserve_newlines:
            text = text.replace("\uE000", "\n")
            lines = [re.sub(r" {2,}", " ", ln).strip() for ln in text.splitlines()]
            return "\n".join(ln for ln in lines if ln).strip()
        text = text.replace("\uE000", " ")
        return re.sub(r"\s+", " ", text).strip()

    def _flush(self) -> None:
        if (
            not self._op_buf
            and not self._struck_buf
            and not self._em_buf
            and not self._cur_annotations
        ):
            self._cur_tag = None
            return

        preserve_nl = self._cur_tag in {"h4", "p"}
        inline_notes: list[str] = []
        if self._has_non_em_op and self._em_buf:
            kept_parts: list[str] = []
            idx = 0
            segs = self._op_segments
            while idx < len(segs):
                is_em, chunk = segs[idx]
                if not is_em:
                    kept_parts.append(chunk)
                    idx += 1
                    continue
                em_parts = [chunk]
                while idx + 1 < len(segs) and segs[idx + 1][0]:
                    idx += 1
                    em_parts.append(segs[idx][1])
                raw_em = "".join(em_parts)
                span_clean = self._clean_text(raw_em)
                if span_clean and _INLINE_EM_EDITORIAL_RE.match(span_clean):
                    note_clean = re.sub(r"^\s*[-–—]\s*", "", span_clean).strip()
                    if note_clean:
                        inline_notes.append(note_clean)
                else:
                    kept_parts.append(raw_em)
                idx += 1
            op_text = self._clean_text("".join(kept_parts), preserve_newlines=preserve_nl)
        else:
            op_text = self._clean_text("".join(self._op_buf), preserve_newlines=preserve_nl)
        struck_text = self._clean_text("".join(self._struck_buf))
        em_text = self._clean_text("".join(self._em_buf))

        if "última atualização:" in op_text.lower() or "ultima atualizacao:" in _strip_accents_lower(op_text):
            self.has_ultima_atualizacao = True

        if op_text or struck_text:
            paragraphs = [op_text]
            if (
                self._cur_tag == "p"
                and "\n" in op_text
                and not (struck_text or em_text or self._cur_annotations or inline_notes)
            ):
                # Some ALESP pages wrap the whole act in one paragraph.
                # Keep ordinary line wraps together, including quoted amendments.
                paragraphs = []
                for line in op_text.splitlines():
                    if not paragraphs or _match_article_start(line) or _CLOSING_RE.match(line):
                        paragraphs.append(line)
                    else:
                        paragraphs[-1] += "\n" + line

            for paragraph in paragraphs:
                self.blocks.append(
                    _HtmlBlock(
                        tag=self._cur_tag or "p",
                        operative_text=paragraph,
                        struck_text=struck_text,
                        em_text=em_text,
                        has_non_em_operative=self._has_non_em_op,
                        annotations=list(self._cur_annotations),
                        has_anotacao_attr=self._cur_has_anotacao,
                        inline_editorial_notes=inline_notes,
                    )
                )

        self._cur_tag = None
        self._op_buf.clear()
        self._op_segments.clear()
        self._struck_buf.clear()
        self._em_buf.clear()
        self._has_non_em_op = False
        self._cur_annotations.clear()
        self._cur_has_anotacao = False

    def finish(self) -> list[_HtmlBlock]:
        self._flush()
        return self.blocks


def _match_article_start(para: str, *, allow_quoted: bool = False) -> str | None:
    candidate = para.lstrip()
    if allow_quoted and candidate.startswith(('"', "“")):
        candidate = candidate.lstrip('"“').lstrip()

    m = _ART_START_RE.match(candidate)
    if not m:
        return None

    ord_mark = m.group("ord")
    rest = m.group("rest") or ""

    if rest.startswith("."):
        if re.match(r"^\.\d", rest):
            return None
    elif rest == "" or rest[0].isspace():
        after = rest.lstrip()
        if after:
            after_no_dash = re.sub(r"^[-–—]\s*", "", after)
            if after_no_dash and not (
                after_no_dash[0].isupper() or after_no_dash[0] in '(["“'
            ):
                return None
        elif not ord_mark:
            return None
    else:
        return None

    raw_num = m.group("num").replace(".", "")
    suffix = (m.group("suffix") or "").upper()
    return f"{raw_num}{suffix}"


def _classify_heading(para: str) -> tuple[int, str] | None:
    single = re.sub(r"\s+", " ", para).strip()
    if len(single) > 220 or not _HEADING_RE.match(single):
        return None
    upper = _strip_accents_upper(single)
    if upper.startswith("PREAMBULO"):
        return (0, "PREAMBULO")
    if upper.startswith("ATO DAS DISPOSICOES"):
        return (0, "ATO_DAS_DISPOSICOES")
    if upper.startswith("PARTE"):
        return (1, "PARTE")
    if upper.startswith("LIVRO"):
        return (1, "LIVRO")
    if upper.startswith("TITULO"):
        return (2, "TITULO")
    if upper.startswith("CAPITULO"):
        return (3, "CAPITULO")
    if upper.startswith("SECAO"):
        return (4, "SECAO")
    if upper.startswith("SUBSECAO"):
        return (5, "SUBSECAO")
    return (6, "DISPOSICOES")


def _extract_retificacao_pub_date(blocks: list[_HtmlBlock], start_idx: int) -> str | None:
    for blk in blocks[start_idx : start_idx + 10]:
        text = blk.operative_text
        m = re.search(
            r"Retifica[çc][ãa]o\s+do\s+D\.?O\.?\s+de\s+(\d{2}[-/]\d{2}[-/]\d{2,4})",
            text,
            re.IGNORECASE,
        )
        if m:
            parsed = _parse_br_date(m.group(1))
            if parsed:
                return parsed
    return None


@dataclass
class _ParaSegment:
    text: str
    struck_alternatives: list[str] = field(default_factory=list)
    editorial_notes: list[str] = field(default_factory=list)
    annotations: list[tuple[str, str]] = field(default_factory=list)


def _extract_sp_articles(
    blocks: list[_HtmlBlock],
    *,
    allow_quoted: bool = False,
) -> tuple[str, list[dict[str, Any]], list[list[_ParaSegment]], str | None]:
    articles: list[dict[str, Any]] = []
    article_segments: list[list[_ParaSegment]] = []
    heading_stack: list[tuple[int, str, str]] = []
    current_art: dict[str, Any] | None = None
    current_segs: list[_ParaSegment] = []
    body_paragraphs: list[str] = []
    seen_first_article = False
    pending_struck: list[str] = []
    retificacao_pub_date: str | None = None
    in_closing = False

    for idx, blk in enumerate(blocks):
        op = blk.operative_text
        op_single = re.sub(r"\s+", " ", op).strip()

        if (
            blk.tag in {"h1", "h2", "h3", "h4", "h5", "h6", "p", "div"}
            and _RETIFICACAO_RE.match(op_single)
            and (
                blk.tag != "p"
                or seen_first_article
                or re.match(r"^retifica[çc][ãa]o\s+d[eo]\s+d\.?o\.?", op_single, re.IGNORECASE)
            )
        ):
            retificacao_pub_date = _extract_retificacao_pub_date(blocks, idx)
            break

        if blk.all_struck:
            if blk.struck_text:
                # Ignore struck-through editorial annotations (e.g. "- § 2º com redação dada...")
                if not re.match(r"^\s*-\s+", blk.struck_text):
                    pending_struck.append(blk.struck_text)
            continue

        if not op_single:
            continue

        if seen_first_article and _CLOSING_RE.match(op_single):
            in_closing = True
            pending_struck.clear()
            continue

        if in_closing:
            continue

        if blk.is_editorial:
            note_clean = re.sub(r"^\s*-\s*", "", op_single).strip()
            if current_art is not None and note_clean:
                notes = current_art.setdefault("editorial_notes", [])
                notes.append(note_clean)
                if current_segs:
                    current_segs[-1].editorial_notes.append(note_clean)
                    current_segs[-1].annotations.extend(blk.annotations)
            pending_struck.clear()
            continue

        # Check heading tags (<h4> etc.)
        if blk.tag in {"h4", "h5", "h6"}:
            heading_text = op_single
            heading_info = _classify_heading(heading_text)
            if heading_info is not None:
                rank, kind = heading_info
                if rank >= 1:
                    heading_stack = [item for item in heading_stack if item[1] != "PREAMBULO"]
                while heading_stack and heading_stack[-1][0] >= rank:
                    heading_stack.pop()
                heading_stack.append((rank, kind, heading_text))
                if seen_first_article:
                    body_paragraphs.append(heading_text)
                pending_struck.clear()
                continue

        art_num = _match_article_start(op_single, allow_quoted=allow_quoted)
        if art_num is not None:
            seen_first_article = True
            if current_art is not None:
                articles.append(current_art)
                article_segments.append(current_segs)
            art_text = op if "\n" in op else op_single
            current_art = {
                "number": art_num,
                "text": art_text,
                "history": "unavailable",
            }
            if heading_stack:
                current_art["title_path"] = " > ".join(t for _, _, t in heading_stack)
            seg = _ParaSegment(
                text=art_text,
                struck_alternatives=list(pending_struck),
                editorial_notes=list(blk.inline_editorial_notes),
                annotations=list(blk.annotations) if blk.inline_editorial_notes else [],
            )
            if blk.inline_editorial_notes:
                current_art.setdefault("editorial_notes", []).extend(blk.inline_editorial_notes)
            pending_struck.clear()
            current_segs = [seg]
            body_paragraphs.append(art_text)
            continue

        heading_info = _classify_heading(op_single)
        if heading_info is not None and not op_single.endswith("."):
            rank, kind = heading_info
            if rank >= 1:
                heading_stack = [item for item in heading_stack if item[1] != "PREAMBULO"]
            while heading_stack and heading_stack[-1][0] >= rank:
                heading_stack.pop()
            heading_stack.append((rank, kind, op_single))
            if seen_first_article:
                body_paragraphs.append(op_single)
            pending_struck.clear()
            continue

        if current_art is not None:
            para_text = op if "\n" in op else op_single
            current_art["text"] = f"{current_art['text']}\n{para_text}"
            if blk.inline_editorial_notes:
                current_art.setdefault("editorial_notes", []).extend(blk.inline_editorial_notes)
            current_segs.append(
                _ParaSegment(
                    text=para_text,
                    struck_alternatives=list(pending_struck),
                    editorial_notes=list(blk.inline_editorial_notes),
                    annotations=list(blk.annotations) if blk.inline_editorial_notes else [],
                )
            )
            pending_struck.clear()
            body_paragraphs.append(para_text)
        elif seen_first_article:
            body_paragraphs.append(op_single)

    if current_art is not None:
        articles.append(current_art)
        article_segments.append(current_segs)

    full_text = "\n\n".join(body_paragraphs).strip()
    if not full_text:
        full_text = "\n".join(
            re.sub(r"\s+", " ", b.operative_text).strip()
            for b in blocks
            if b.operative_text and not b.all_struck
        ).strip()
    return full_text, articles, article_segments, retificacao_pub_date


def _extract_title_meta(title_str: str) -> tuple[str | None, str | None, str | None]:
    m = _TITLE_ACT_RE.search(title_str)
    if not m:
        return None, None, None
    doc_type = _kind_to_doc_type(m.group("kind"))
    num_raw = (m.group("num") or "").replace(".", "").strip()
    if doc_type == "constituicao" and not num_raw:
        num_raw = m.group("year")
    month_key = _strip_accents_lower(m.group("month"))
    month_num = _MONTHS_PT.get(month_key)
    date_str: str | None = None
    if month_num is not None:
        candidate = f"{int(m.group('year')):04d}-{month_num:02d}-{int(m.group('day')):02d}"
        if _is_valid_iso_date(candidate):
            date_str = candidate
    return doc_type, num_raw or None, date_str


def _extract_commencement_from_articles(
    articles: list[dict[str, Any]],
    publication_date: str | None,
) -> tuple[str, str, str] | None:
    """Return (effective_from, prev_end, evidence) if commencement rule is verifiable."""
    for art in articles:
        text = str(art.get("text") or "")
        # Match the act's operative clause, excluding quoted drafting examples.
        clause = re.match(
            r"^(?:Artigo|Art\.?)\s*\d+(?:\.?[º°o])?\s*[.\-–—]?\s*"
            r"(?:Esta|Este)\s+(?:lei(?:\s+complementar)?|decreto(?:-lei)?|resolu[çc][ãa]o)"
            r"\s+(?=entra(?:r[áa])?\s+em\s+vigor)",
            text, re.IGNORECASE,
        )
        if not clause:
            continue

        text = text[clause.end():]

        # Pattern 1: "entra em vigor após decorridos N (...) dias de sua publicação oficial"
        m_vac = re.match(
            r"entra(?:r[áa])?\s+em\s+vigor\s+(?:ap[óo]s\s+decorridos|no\s+prazo\s+de)\s+"
            r"(\d+)\s*(?:\([^)]+\))?\s*dias,?\s+(?:de|a\s+partir\s+da(?:\s+data\s+de)?)\s+(?:sua\s+)?publica[çc][ãa]o",
            text,
            re.IGNORECASE,
        )
        if m_vac and publication_date and _is_valid_iso_date(publication_date):
            days = int(m_vac.group(1))
            pub = date.fromisoformat(publication_date)
            # Inclusive counting rule (LC 863/1999 Art. 5 §1): day 1 = pub,
            # day N = pub + (N - 1), effective date = pub + N.
            eff_date = pub + timedelta(days=days)
            prev_end = pub + timedelta(days=days - 1)
            return eff_date.isoformat(), prev_end.isoformat(), "commencement_clause"

        # Pattern 2: "entra em vigor na data de sua publicação"
        if re.match(
            r"entra(?:r[áa])?\s+em\s+vigor\s+na\s+data\s+de\s+sua\s+publica[çc][ãa]o",
            text,
            re.IGNORECASE,
        ):
            if publication_date and _is_valid_iso_date(publication_date):
                pub = date.fromisoformat(publication_date)
                prev_end = pub - timedelta(days=1)
                return pub.isoformat(), prev_end.isoformat(), "commencement_clause"

        # Pattern 3: explicit calendar date "entra em vigor em DD de <mes> de YYYY"
        m_date = re.match(
            r"entra(?:r[áa])?\s+em\s+vigor\s+(?:em|no\s+dia)\s+(\d{1,2})[ºo°]?\s+de\s+"
            r"([A-Za-zÀ-ÖØ-öø-ÿ]+)\s+de\s+(\d{4})",
            text,
            re.IGNORECASE,
        )
        if m_date:
            month_num = _MONTHS_PT.get(_strip_accents_lower(m_date.group(2)))
            if month_num:
                eff_str = f"{int(m_date.group(3)):04d}-{month_num:02d}-{int(m_date.group(1)):02d}"
                if _is_valid_iso_date(eff_str):
                    eff_d = date.fromisoformat(eff_str)
                    return eff_str, (eff_d - timedelta(days=1)).isoformat(), "commencement_clause"
    return None


@dataclass
class _AmendingActInfo:
    urn: str
    doc_type: str
    number: str
    date: str
    publication_date: str | None
    effective_from: str | None
    prev_end: str | None
    evidence: str | None
    id_norma: str | None = None


def _build_amending_info_from_doc(doc: dict[str, Any]) -> _AmendingActInfo:
    pub_date = doc.get("publication_date")
    comm = _extract_commencement_from_articles(doc.get("articles", []), pub_date)
    eff_from, prev_end, evidence = comm if comm else (None, None, None)
    return _AmendingActInfo(
        urn=str(doc["id"]),
        doc_type=str(doc["doc_type"]),
        number=str(doc["number"]),
        date=str(doc["date"]),
        publication_date=pub_date,
        effective_from=eff_from,
        prev_end=prev_end,
        evidence=evidence,
    )


def _discover_sibling_amending_acts(
    source_path: Path | None,
    manifest: dict[str, Any],
) -> dict[tuple[str, str, str], _AmendingActInfo]:
    """Index only sibling HTML files in source_path.parent (never reach outside tmp_path)."""
    index: dict[tuple[str, str, str], _AmendingActInfo] = {}
    if source_path is None or not source_path.parent.is_dir():
        return index
    resolved_self = source_path.resolve()
    for sibling in sorted(source_path.parent.iterdir()):
        if not sibling.is_file():
            continue
        if sibling.suffix.lower() not in {".html", ".htm"}:
            continue
        if sibling.resolve() == resolved_self:
            continue
        try:
            doc = parse_act_html(
                sibling.read_bytes(),
                manifest,
                source_path=sibling,
                discover_siblings=False,
            )
        except Exception:  # noqa: BLE001 — ignore unreadable unrelated siblings
            continue
        info = _build_amending_info_from_doc(doc)
        index[(info.doc_type, info.number, info.date)] = info
    return index


def _find_amending_act_for_notes(
    notes: list[str],
    amending_index: dict[tuple[str, str, str], _AmendingActInfo],
) -> _AmendingActInfo | None:
    if not notes or not amending_index:
        return None
    for note in notes:
        if "vide " in note.lower():
            continue
        m = _AMENDING_CITE_RE.search(note)
        if not m:
            continue
        dt = _kind_to_doc_type(m.group("kind"))
        num = m.group("num").replace(".", "").strip()
        cite_date: str | None = None
        if m.group("day") and m.group("month") and m.group("year"):
            cand = f"{int(m.group('year')):04d}-{int(m.group('month')):02d}-{int(m.group('day')):02d}"
            if _is_valid_iso_date(cand):
                cite_date = cand
        if cite_date and (dt, num, cite_date) in amending_index:
            return amending_index[(dt, num, cite_date)]
        for (idx_dt, idx_num, _idx_date), info in amending_index.items():
            if idx_dt == dt and idx_num == num:
                return info
    return None


def _reconstruct_article_versions(
    articles: list[dict[str, Any]],
    article_segments: list[list[_ParaSegment]],
    *,
    orig_effective_from: str | None,
    amending_index: dict[tuple[str, str, str], _AmendingActInfo],
) -> None:
    """Populate versions[] and history='verified' only when verified amending evidence exists."""
    for art, segs in zip(articles, article_segments):
        all_notes = art.get("editorial_notes") or []
        if not all_notes:
            continue

        # Require a single clear amending act with verified commencement/effective date
        # and at least one prior struck wording or addition note covering all changes.
        matched_acts: list[_AmendingActInfo] = []
        for seg in segs:
            act = _find_amending_act_for_notes(seg.editorial_notes, amending_index)
            if act is not None and act not in matched_acts:
                matched_acts.append(act)

        if len(matched_acts) != 1:
            continue
        amending_act = matched_acts[0]
        if not amending_act.effective_from or not amending_act.prev_end or not amending_act.evidence:
            continue

        has_prior_strike = any(bool(seg.struck_alternatives) for seg in segs)
        if not has_prior_strike:
            continue

        # Build prior wording by replacing changed segments with their struck alternatives
        # and omitting newly added segments ("acrescentado pela ...").
        prior_parts: list[str] = []
        for seg in segs:
            if seg.struck_alternatives:
                prior_parts.extend(seg.struck_alternatives)
            elif any("acrescentad" in n.lower() for n in seg.editorial_notes):
                continue
            else:
                prior_parts.append(seg.text)

        prior_text = "\n".join(part for part in prior_parts if part.strip()).strip()
        if not prior_text or prior_text == art["text"]:
            continue

        art["history"] = "verified"
        art["versions"] = [
            {
                "text": art["text"],
                "effective_from": amending_act.effective_from,
                "effective_to": None,
                "status": "in_force",
                "amended_by": amending_act.urn,
                "evidence": amending_act.evidence,
            },
        ]
        if orig_effective_from and orig_effective_from <= amending_act.prev_end:
            art["versions"].insert(0, {
                "text": prior_text,
                "effective_from": orig_effective_from,
                "effective_to": amending_act.prev_end,
                "status": "superseded",
                "amended_by": None,
                "evidence": "publication",
            })


def parse_act_html(
    raw_html: bytes | str,
    manifest: dict[str, Any],
    *,
    source_url: str | None = None,
    source_path: Path | None = None,
    fetched_at: str | None = None,
    capture_bytes: bytes | None = None,
    capture_media_type: str = "text/html",
    capture_role: str | None = None,
    allow_partial_html: bool = False,
    discover_siblings: bool = True,
    amending_acts: dict[tuple[str, str, str], _AmendingActInfo] | None = None,
    urn_override: str | None = None,
    doc_type_override: str | None = None,
    number_override: str | None = None,
    date_override: str | None = None,
    publication_date_override: str | None = None,
) -> dict[str, Any]:
    if isinstance(raw_html, bytes):
        raw_bytes = raw_html
        html_text = raw_html.decode("utf-8", errors="replace")
    else:
        html_text = raw_html
        raw_bytes = raw_html.encode("utf-8")

    if not html_text.strip():
        raise IncompleteInventoryError("Empty ALESP HTML document")

    if not allow_partial_html and not _is_complete_html(html_text):
        raise IncompleteInventoryError("Truncated ALESP HTML document (missing </html>/</body>)")

    scope_id = (
        "ctl00_PlaceHolderMain_ctl21__ControlWrapper_RichHtmlField"
        if "ctl00_PlaceHolderMain_ctl21__ControlWrapper_RichHtmlField" in html_text
        else None
    )

    parser = _AlespHTMLParser(scope_id=scope_id)
    parser.feed(html_text)
    parser.close()
    blocks = parser.finish()

    meta_fields = parser.meta_fields
    if scope_id is not None and not meta_fields:
        # Also run an unscoped quick pass to capture SharePoint #dvDados fields if needed
        meta_parser = _AlespHTMLParser(scope_id=None)
        meta_parser.feed(html_text)
        meta_parser.close()
        meta_fields = meta_parser.meta_fields
        if not parser.og_title:
            parser.og_title = meta_parser.og_title
        if not parser.page_title:
            parser.page_title = meta_parser.page_title

    # Extract title
    title = ""
    for blk in blocks:
        if blk.tag in {"h1"} and "última atualização" not in blk.operative_text.lower():
            title = blk.operative_text
            break
    if not title:
        for blk in blocks:
            if blk.tag == "p" and blk.operative_text:
                if _TITLE_ACT_RE.search(blk.operative_text):
                    title = re.sub(r"\s+", " ", blk.operative_text).strip()
                    break
    if not title:
        title = parser.og_title or meta_fields.get("txtNome") or parser.page_title or "Norma Estadual SP"
    title = re.sub(r"\s+", " ", title).strip()

    dt_from_title, num_from_title, date_from_title = _extract_title_meta(title)
    if (not dt_from_title or not date_from_title) and parser.og_title:
        dt2, num2, date2 = _extract_title_meta(parser.og_title)
        dt_from_title = dt_from_title or dt2
        num_from_title = num_from_title or num2
        date_from_title = date_from_title or date2

    doc_type = doc_type_override or dt_from_title
    if not doc_type and meta_fields.get("ddlTipo"):
        doc_type = _kind_to_doc_type(meta_fields["ddlTipo"])
    doc_type = doc_type or "lei"

    number = number_override or num_from_title or meta_fields.get("txtNumDoe") or "0"
    number = re.sub(r"[^a-zA-Z0-9._-]", "", number.replace(".", "")) or "0"

    doc_date = (
        date_override
        or _parse_br_date(meta_fields.get("txtDataAto"))
        or date_from_title
        or "1900-01-01"
    )

    full_text, articles, article_segments, retif_pub_date = _extract_sp_articles(
        blocks, allow_quoted=False
    )

    pub_date = publication_date_override or _parse_br_date(meta_fields.get("txtDataPublicacao"))
    if not pub_date:
        for blk in blocks[:12]:
            m_doe = re.search(r"\(DOE\s+(\d{2}[-/]\d{2}[-/]\d{2,4})\)", blk.operative_text, re.IGNORECASE)
            if m_doe:
                pub_date = _parse_br_date(m_doe.group(1))
                if pub_date:
                    break
    if not pub_date and retif_pub_date:
        pub_date = retif_pub_date

    # Determine consolidation accurately:
    # Only True when actual ALESP compilation/consolidation markers exist AND articles are present.
    has_editorial_amendment_notes = any(
        any(
            kw in note.lower()
            for kw in ("redação dada pela", "acrescentad", "revogad", "alterad")
        )
        for art in articles
        for note in art.get("editorial_notes", [])
    )
    is_consolidated = bool(articles) and (
        parser.has_ultima_atualizacao
        or parser.has_compilacao_link
        or parser.has_strike_tags
        or parser.has_anotacao_attr
        or has_editorial_amendment_notes
    )

    # Reconstruct versions when sibling/passed amending acts are available
    if is_consolidated and (discover_siblings or amending_acts):
        combined_index: dict[tuple[str, str, str], _AmendingActInfo] = {}
        if discover_siblings and source_path is not None:
            combined_index.update(_discover_sibling_amending_acts(source_path, manifest))
        if amending_acts:
            combined_index.update(amending_acts)
        if combined_index:
            if not pub_date:
                same_act = combined_index.get((doc_type, number, doc_date))
                if same_act:
                    pub_date = same_act.publication_date
            commencement = _extract_commencement_from_articles(articles, pub_date)
            _reconstruct_article_versions(
                articles,
                article_segments,
                orig_effective_from=commencement[0] if commencement else None,
                amending_index=combined_index,
            )

    availability = "full_text" if articles else "metadata_only"
    if not articles:
        is_consolidated = False

    if not full_text:
        full_text = meta_fields.get("txtEmenta") or title

    urn = urn_override or _build_urn(doc_type=doc_type, date_str=doc_date, number=number)
    resolved_fetched_at = fetched_at or now_iso_utc()

    if not source_url:
        if source_path is not None:
            dd = doc_date[8:10]
            mm = doc_date[5:7]
            yyyy = doc_date[0:4]
            source_url = ALESP_REPO_ACT_URL.format(
                doc_type=doc_type, year=yyyy, number=number, dd=dd, mm=mm, yyyy=yyyy
            )
        else:
            source_url = str(manifest.get("text_source") or manifest.get("url") or "")

    cap_bytes = capture_bytes if capture_bytes is not None else raw_bytes
    role = capture_role or (
        "consolidated_text"
        if is_consolidated
        else ("original_text" if articles else "act_record")
    )

    status = "in_force"
    if "revogada" in title.lower() or "revogado" in title.lower():
        status = "revoked"

    doc: dict[str, Any] = {
        "id": urn,
        "source_id": str(manifest.get("source_id") or "sp_estadual"),
        "jurisdiction": str(manifest.get("jurisdiction") or "br.sp.estadual"),
        "doc_type": doc_type,
        "number": number,
        "date": doc_date,
        "title": title,
        "text": full_text,
        "articles": articles,
        "consolidated": bool(is_consolidated),
        "availability": availability,
        "status": status,
        "licence": str(
            manifest.get("licence_note")
            or "Public Domain (Sao Paulo state legislation, Lei Federal 9.610/1998 Art. 8o IV)"
        ),
        "source_url": source_url,
        "fetched_at": resolved_fetched_at,
        "capture": {
            "sha256": hashlib.sha256(cap_bytes).hexdigest(),
            "media_type": capture_media_type,
            "role": role,
            "retrieved_at": resolved_fetched_at,
        },
        "schema_version": "1.1.0",
    }
    if pub_date is not None:
        doc["publication_date"] = pub_date
    return doc


# ---------------------------------------------------------------------------
# LexML <crossQueryResult> & ALESP normas.xml Parsing
# ---------------------------------------------------------------------------


def _elem_itertext(el: ET.Element | None, *, strip_all_ws: bool = False) -> str:
    if el is None:
        return ""
    raw = "".join(el.itertext())
    if strip_all_ws:
        return re.sub(r"\s+", "", raw)
    return re.sub(r"\s+", " ", raw).strip()


def _parse_urn_parts(urn: str) -> tuple[str, str, str]:
    # urn:lex:br;sao.paulo:estadual:<doc_type>:<date>;<number>
    m = re.match(
        r"^urn:lex:br[^:]*:[^:]*:([^:]+):(\d{4}(?:-\d{2}-\d{2})?);([^;]+)$",
        urn,
    )
    if m:
        dt = m.group(1)
        d_str = m.group(2)
        if len(d_str) == 4:
            d_str = f"{d_str}-01-01"
        num = m.group(3)
        if dt == "constituicao" and num.startswith("seq-alesp-"):
            num = d_str[:4]
        return dt, d_str, num
    return "norma", "1900-01-01", "0"


def parse_lexml_crossquery_xml(
    raw_bytes: bytes,
    manifest: dict[str, Any],
    *,
    source_url: str | None = None,
    fetched_at: str | None = None,
    capture_media_type: str = "application/xml",
    capture_role: str = "inventory",
    skip_urns: set[str] | frozenset[str] = frozenset(),
) -> list[dict[str, Any]]:
    if not raw_bytes or not raw_bytes.strip():
        raise IncompleteInventoryError("Empty LexML XML input")
    try:
        root = ET.fromstring(raw_bytes)
    except ET.ParseError as exc:
        raise IncompleteInventoryError(f"Malformed LexML XML: {exc}") from exc

    hits = root.findall(".//docHit")
    if not hits:
        raise IncompleteInventoryError("LexML crossQueryResult contains 0 docHit records")

    sha256_hex = hashlib.sha256(raw_bytes).hexdigest()
    resolved_fetched_at = fetched_at or now_iso_utc()
    docs: list[dict[str, Any]] = []

    for hit in hits:
        meta = hit.find("meta")
        container = meta if meta is not None else hit
        urn = _elem_itertext(container.find("urn"), strip_all_ws=True)
        if not urn or urn in skip_urns:
            continue

        dt_urn, date_urn, num_urn = _parse_urn_parts(urn)
        date_el = _elem_itertext(container.find("date"))
        doc_date = date_el if _is_valid_iso_date(date_el) else date_urn
        title = _elem_itertext(container.find("title")) or urn
        desc = _elem_itertext(container.find("description"))
        subject = _elem_itertext(container.find("subject"))

        docs.append(
            {
                "id": urn,
                "source_id": str(manifest.get("source_id") or "sp_estadual"),
                "jurisdiction": str(manifest.get("jurisdiction") or "br.sp.estadual"),
                "doc_type": dt_urn,
                "number": num_urn,
                "date": doc_date,
                "title": title,
                "text": desc or subject or title,
                "articles": [],
                "consolidated": False,
                "availability": "metadata_only",
                "status": "unknown",
                "licence": str(
                    manifest.get("licence_note")
                    or "Public Domain (Sao Paulo state legislation, Lei Federal 9.610/1998 Art. 8o IV)"
                ),
                "source_url": source_url or LEXML_RESOLVER_URL.format(urn=urn),
                "fetched_at": resolved_fetched_at,
                "capture": {
                    "sha256": sha256_hex,
                    "media_type": capture_media_type,
                    "role": capture_role,
                    "retrieved_at": resolved_fetched_at,
                },
                "schema_version": "1.1.0",
            }
        )
    return docs


def _parse_normas_root(raw_bytes: bytes) -> ET.Element:
    if not raw_bytes or not raw_bytes.strip():
        raise IncompleteInventoryError("Empty ALESP normas.xml input")
    try:
        root = ET.fromstring(raw_bytes)
    except ET.ParseError as exc:
        raise IncompleteInventoryError(f"Malformed or truncated ALESP XML: {exc}") from exc
    return root


def count_alesp_xml_inventory(raw_bytes: bytes) -> int:
    root = _parse_normas_root(raw_bytes)
    tag = root.tag.split("}")[-1].lower()
    if tag == "normas":
        normas = root.findall("norma")
        if not normas:
            raise IncompleteInventoryError("ALESP normas.xml contains 0 <norma> elements")
        return len(normas)
    if tag == "crossqueryresult":
        hits = root.findall(".//docHit")
        if not hits:
            raise IncompleteInventoryError("LexML crossQueryResult contains 0 docHit elements")
        return len(hits)
    raise IncompleteInventoryError(f"Unexpected XML root element <{root.tag}> for sp_estadual")


def _should_fetch_acts(manifest: dict[str, Any]) -> bool:
    query = manifest.get("index_count_query")
    if isinstance(query, dict) and "fetch_acts" in query:
        return bool(query["fetch_acts"])
    return False


def _candidate_act_urls(
    *,
    doc_type: str,
    date_str: str,
    number: str,
    url_ficha: str,
    id_norma: str,
) -> list[str]:
    urls: list[str] = []
    if _is_valid_iso_date(date_str) and number:
        dd, mm, yyyy = date_str[8:10], date_str[5:7], date_str[0:4]
        urls.append(
            ALESP_REPO_ACT_URL.format(
                doc_type=doc_type,
                year=yyyy,
                number=number,
                dd=dd,
                mm=mm,
                yyyy=yyyy,
            )
        )
    if url_ficha:
        urls.append(url_ficha)
    elif id_norma:
        urls.append(ALESP_NORMA_URL.format(id_norma=id_norma))
    return list(dict.fromkeys(urls))


def parse_alesp_normas_xml(
    raw_bytes: bytes,
    manifest: dict[str, Any],
    *,
    source_url: str | None = None,
) -> InventoryResult:
    root = _parse_normas_root(raw_bytes)
    tag = root.tag.split("}")[-1].lower()
    if tag == "crossqueryresult":
        docs = parse_lexml_crossquery_xml(
            raw_bytes, manifest, source_url=source_url, capture_role="inventory"
        )
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])
    if tag != "normas":
        raise IncompleteInventoryError(f"Unexpected XML root element <{root.tag}> for sp_estadual")

    normas = root.findall("norma")
    if not normas:
        raise IncompleteInventoryError("ALESP normas.xml contains 0 <norma> elements")

    query = manifest.get("index_count_query")
    custom_tipo_map = (
        {str(k): str(v) for k, v in query["id_tipos"].items()}
        if isinstance(query, dict) and isinstance(query.get("id_tipos"), dict)
        else {}
    )
    tipo_map = {**DEFAULT_ID_TIPO_MAP, **custom_tipo_map}

    xml_sha256 = hashlib.sha256(raw_bytes).hexdigest()
    xml_fetched_at = str(root.attrib.get("fetched_at") or "").strip() or now_iso_utc()
    fetch_acts = _should_fetch_acts(manifest)
    licence = str(
        manifest.get("licence_note")
        or "Public Domain (Sao Paulo state legislation, Lei Federal 9.610/1998 Art. 8o IV)"
    )

    documents: list[dict[str, Any]] = []
    failures: list[FailedRecord] = []
    inventory_count = 0

    full_text_acts = query.get("full_text_acts", {}) if isinstance(query, dict) and source_url else {}
    amending_index = {}
    if full_text_acts:
        priority = {key: idx for idx, key in enumerate(full_text_acts)}
        normas.sort(key=lambda row: priority.get(row.findtext("idNorma"), len(priority)))

    for norma in normas:
        id_norma = (norma.findtext("idNorma") or "").strip()
        id_tipo = (norma.findtext("idTipo") or "").strip()
        doc_type = tipo_map.get(id_tipo, "norma")

        # Only filter actual bills if doc_type itself is a legislative bill;
        # NEVER filter enacted laws because of <propositura> (originating bill).
        if doc_type in _BILL_DOC_TYPES:
            continue

        inventory_count += 1

        raw_date = (norma.findtext("data") or "").strip()
        doc_date = _parse_xml_date(raw_date)
        raw_data_do = (norma.findtext("dataDO") or "").strip()
        pub_date = _parse_xml_date(raw_data_do)
        url_ficha = (norma.findtext("urlFicha") or "").strip()
        if doc_date is None:
            fallback_id = (
                f"urn:lex:br;sao.paulo:estadual:{doc_type}:1900-01-01;seq-alesp-{id_norma}"
                if id_norma
                else None
            )
            failures.append(
                FailedRecord(
                    id=fallback_id,
                    error=f"Invalid or missing ALESP <data> date {raw_date!r} for idNorma={id_norma!r}",
                    source_url=url_ficha or source_url or str(manifest.get("url") or ""),
                )
            )
            continue

        numero_raw = (norma.findtext("numero") or "").strip()
        if doc_type == "constituicao" and (numero_raw in {"", "0"} or id_norma == "155101"):
            number = doc_date[:4] if doc_date != "1900-01-01" else "1989"
        else:
            number = re.sub(r"[^a-zA-Z0-9._-]", "", numero_raw.replace(".", "")) or (
                f"seq-alesp-{id_norma}" if id_norma else "0"
            )

        urn = _build_urn(
            doc_type=doc_type,
            date_str=doc_date,
            number=number,
            id_norma=id_norma or None,
        )

        ementa = re.sub(r"\s+", " ", (norma.findtext("ementa") or "")).strip()
        title = ementa or f"{doc_type} {number}/{doc_date[:4]}"
        situacao = (norma.findtext("situacao") or "").strip()
        propositura = re.sub(r"\s+", " ", (norma.findtext("propositura") or "")).strip()

        if situacao == "1":
            status = (
                "revoked"
                if re.search(r"\(\s*revogad[ao]\s*\)|^\s*revogad[ao]\b", title, re.IGNORECASE)
                else "in_force"
            )
        elif situacao == "5":
            status = "revoked"
        else:
            status = "unknown"

        act_url = url_ficha or source_url or str(manifest.get("url") or "")

        if fetch_acts or id_norma in full_text_acts:
            cand_urls = _candidate_act_urls(
                doc_type=doc_type,
                date_str=doc_date,
                number=number,
                url_ficha=url_ficha,
                id_norma=id_norma,
            )
            if id_norma in full_text_acts:
                cand_urls = [full_text_acts[id_norma]]
            fetched_html: bytes | None = None
            used_url: str = cand_urls[0] if cand_urls else act_url
            last_exc: Exception | None = None
            for curl in cand_urls:
                try:
                    fetched_html = _fetch_cached_or_remote(curl, kind="html", manifest=manifest)
                    used_url = curl
                    break
                except Exception as exc:  # noqa: BLE001 — per-act failure bucket
                    last_exc = exc
                    used_url = curl

            if fetched_html is None:
                failures.append(
                    FailedRecord(
                        id=urn,
                        error=str(last_exc or "Failed to fetch ALESP act HTML"),
                        source_url=used_url,
                    )
                )
                continue

            try:
                doc = parse_act_html(
                    fetched_html,
                    manifest,
                    source_url=used_url,
                    fetched_at=now_iso_utc(),
                    urn_override=None if id_norma in full_text_acts else urn,
                    doc_type_override=None if id_norma in full_text_acts else doc_type,
                    number_override=None if id_norma in full_text_acts else number,
                    date_override=None if id_norma in full_text_acts else doc_date,
                    publication_date_override=pub_date,
                    discover_siblings=False,
                    amending_acts=amending_index,
                )
                if id_norma in full_text_acts:
                    if doc["id"] != urn or not doc["articles"]:
                        raise ValueError(f"Official text does not identify or contain articles for {urn}")
                    info = _build_amending_info_from_doc(doc)
                    amending_index[(doc_type, number, doc_date)] = info
                doc["source_situation"] = situacao
                doc["status"] = status
                if propositura:
                    doc["propositura"] = propositura
                if id_norma:
                    doc["id_norma"] = id_norma
                documents.append(doc)
            except Exception as exc:  # noqa: BLE001 — per-act parse failure bucket
                failures.append(
                    FailedRecord(id=urn, error=str(exc), source_url=used_url)
                )
            continue

        # Offline inventory-only mode: emit metadata_only record without network fetch
        doc_rec: dict[str, Any] = {
            "id": urn,
            "source_id": str(manifest.get("source_id") or "sp_estadual"),
            "jurisdiction": str(manifest.get("jurisdiction") or "br.sp.estadual"),
            "doc_type": doc_type,
            "number": number,
            "date": doc_date,
            "title": title,
            "text": ementa or title,
            "articles": [],
            "consolidated": False,
            "availability": "metadata_only",
            "status": status,
            "source_situation": situacao,
            "licence": licence,
            "source_url": act_url,
            "fetched_at": xml_fetched_at,
            "capture": {
                "sha256": xml_sha256,
                "media_type": "application/xml",
                "role": "inventory",
                "retrieved_at": xml_fetched_at,
            },
            "schema_version": "1.1.0",
        }
        if pub_date is not None:
            doc_rec["publication_date"] = pub_date
        if propositura:
            doc_rec["propositura"] = propositura
        if id_norma:
            doc_rec["id_norma"] = id_norma
        documents.append(doc_rec)

    # Separate official records that share a type, signature date and number.
    # Give each ambiguous member a stable source ID regardless of XML order.
    key_counts = Counter(doc["id"] for doc in documents)
    for doc in documents:
        if key_counts[doc["id"]] > 1 and doc.get("id_norma"):
            doc["id"] = (
                f"urn:jl:sp_estadual:{doc['doc_type']}:{doc['date']};{doc['id_norma']}"
            )

    capture_root = os.environ.get("JL_ALESP_ACQUISITION_DIR")
    if capture_root:
        from .normalize import enriched
        return InventoryResult(inventory_count=inventory_count,
                               documents=(doc for doc, _ in enriched(Path(capture_root), documents)),
                               failures=failures)

    return InventoryResult(
        inventory_count=inventory_count,
        documents=documents,
        failures=failures,
    )


def parse_sample_json_payload(
    payload: Any,
    manifest: dict[str, Any],
    *,
    raw_bytes: bytes | None = None,
) -> list[dict[str, Any]]:
    if isinstance(payload, dict) and "records" in payload and isinstance(payload["records"], list):
        return [r for r in payload["records"] if isinstance(r, dict)]
    if isinstance(payload, list):
        return [r for r in payload if isinstance(r, dict)]
    if not isinstance(payload, dict):
        raise ValueError("Unsupported JSON payload for sp_estadual parser")
    if "id" in payload and "source_id" in payload and "alesp_html" not in payload and "lexml_xml" not in payload:
        return [payload]

    cap_bytes = (
        raw_bytes
        if raw_bytes is not None
        else json.dumps(payload, ensure_ascii=False).encode("utf-8")
    )
    fetched_at = str(payload.get("fetched_at") or "").strip() or now_iso_utc()
    primary_urn = str(payload.get("urn") or "").strip()
    docs: list[dict[str, Any]] = []
    emitted_urns: set[str] = set()

    alesp_html = payload.get("alesp_html")
    if isinstance(alesp_html, str) and alesp_html.strip():
        dt_urn, date_urn, num_urn = _parse_urn_parts(primary_urn) if primary_urn else (None, None, None)
        primary_doc = parse_act_html(
            alesp_html,
            manifest,
            source_url=str(payload.get("secondary_url") or payload.get("url") or ""),
            fetched_at=fetched_at,
            capture_bytes=cap_bytes,
            capture_media_type="application/json",
            capture_role="act_record",
            allow_partial_html=True,
            discover_siblings=False,
            urn_override=primary_urn or None,
            doc_type_override=dt_urn,
            number_override=num_urn,
            date_override=date_urn,
        )
        docs.append(primary_doc)
        emitted_urns.add(primary_doc["id"])

    lexml_xml = payload.get("lexml_xml")
    if isinstance(lexml_xml, str) and lexml_xml.strip():
        lexml_docs = parse_lexml_crossquery_xml(
            lexml_xml.encode("utf-8"),
            manifest,
            source_url=str(payload.get("url") or ""),
            fetched_at=fetched_at,
            capture_media_type="application/json",
            capture_role="act_record",
            skip_urns=emitted_urns,
        )
        # Ensure capture.sha256 reflects sample.json raw bytes for every record emitted from sample.json
        cap_sha = hashlib.sha256(cap_bytes).hexdigest()
        for ldoc in lexml_docs:
            ldoc["capture"]["sha256"] = cap_sha
        docs.extend(lexml_docs)

    if not docs:
        raise ValueError("Unsupported JSON payload structure for sp_estadual parser")
    return docs


# ---------------------------------------------------------------------------
# Temporal Article Resolution (`resolve_article_at`)
# ---------------------------------------------------------------------------


def _normalize_article_query(article_num: str) -> str:
    s = str(article_num).strip()
    s = re.sub(r"^(?:Artigo|Art\.?)\s*", "", s, flags=re.IGNORECASE)
    s = s.rstrip(".").strip()
    m = re.match(r"^(\d+(?:\.\d{3})*)[ºo°]?((?:-[A-Za-z]+)*)$", s)
    if m:
        return m.group(1).replace(".", "") + m.group(2).upper()
    return s.upper()


def resolve_article_at(
    doc: dict[str, Any],
    article_num: str,
    as_of: str,
) -> dict[str, Any]:
    """Resolve an article's text, temporal status, history, and evidence as of YYYY-MM-DD."""
    if not isinstance(as_of, str) or not DATE_RE.fullmatch(as_of):
        raise ValueError(f"Invalid as_of date (expected YYYY-MM-DD): {as_of!r}")
    try:
        date.fromisoformat(as_of)
    except ValueError as exc:
        raise ValueError(f"Invalid as_of date (expected YYYY-MM-DD): {as_of!r}") from exc

    target_num = _normalize_article_query(article_num)
    matched_art: dict[str, Any] | None = None
    for art in doc.get("articles", []):
        if isinstance(art, dict) and _normalize_article_query(str(art.get("number", ""))) == target_num:
            matched_art = art
            break

    if matched_art is None:
        return {
            "doc_id": doc.get("id"),
            "article": target_num,
            "as_of": as_of,
            "text": "",
            "status": "unknown",
            "history": "unavailable",
            "evidence": None,
            "effective_from": None,
            "effective_to": None,
            "amended_by": None,
        }

    versions = matched_art.get("versions")
    if matched_art.get("history") != "verified" or not isinstance(versions, list) or not versions:
        return {
            "doc_id": doc.get("id"),
            "article": matched_art["number"],
            "as_of": as_of,
            "text": matched_art.get("text", ""),
            "status": "unknown",
            "history": "unavailable",
            "evidence": None,
            "effective_from": None,
            "effective_to": None,
            "amended_by": None,
        }

    sorted_versions = sorted(versions, key=lambda v: str(v.get("effective_from", "")))
    for ver in sorted_versions:
        eff_from = str(ver.get("effective_from", ""))
        eff_to = ver.get("effective_to")
        if eff_from <= as_of and (eff_to is None or as_of <= str(eff_to)):
            return {
                "doc_id": doc.get("id"),
                "article": matched_art["number"],
                "as_of": as_of,
                "text": ver.get("text", matched_art.get("text", "")),
                "status": ver.get("status", "unknown"),
                "history": "verified",
                "evidence": ver.get("evidence"),
                "effective_from": eff_from,
                "effective_to": eff_to,
                "amended_by": ver.get("amended_by"),
            }

    first_ver = sorted_versions[0]
    if not first_ver.get("amended_by") and as_of < str(first_ver.get("effective_from", "")):
        return {
            "doc_id": doc.get("id"),
            "article": matched_art["number"],
            "as_of": as_of,
            "text": first_ver.get("text", matched_art.get("text", "")),
            "status": "not_yet_in_force",
            "history": "verified",
            "evidence": first_ver.get("evidence"),
            "effective_from": first_ver.get("effective_from"),
            "effective_to": first_ver.get("effective_to"),
            "amended_by": first_ver.get("amended_by"),
        }

    return {
        "doc_id": doc.get("id"),
        "article": matched_art["number"],
        "as_of": as_of,
        "text": matched_art.get("text", ""),
        "status": "unknown",
        "history": "unavailable",
        "evidence": None,
        "effective_from": None,
        "effective_to": None,
        "amended_by": None,
    }
