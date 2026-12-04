from __future__ import annotations

import gzip
import hashlib
import http.client
import json
import re
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Iterable
from dataclasses import dataclass, field
from datetime import date, timedelta
from html.parser import HTMLParser
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import FailedRecord, IncompleteInventoryError, InventoryResult
from overlay.ingest.core.store import now_iso_utc
from overlay.ingest.parsers.sp_municipal import catalogue

REPO_ROOT = Path(__file__).resolve().parents[4]
JURISDICTION = "br.sp.municipal.sao_paulo"
SOURCE_ID = "sp_municipal"
DEFAULT_LICENCE = (
    "Public Domain (Lei Federal nº 9.610/1998, Art. 8º, IV; "
    "Prefeitura de São Paulo - Catálogo de Legislação Municipal)"
)
DEFAULT_BASE_URL = "https://legislacao.prefeitura.sp.gov.br"
SCHEMA_VERSION = "1.1.0"

SYNTHETIC_URN_RE = re.compile(
    r"^urn:jl:[a-z0-9_]+:[a-z0-9._-]+:[0-9]{4}-[0-9]{2}-[0-9]{2};[a-zA-Z0-9._-]+$"
)
LEXML_URN_RE = re.compile(
    r"^urn:lex:br([;:][a-z0-9._-]+)+:[0-9]{4}(-[0-9]{2}-[0-9]{2})?;[a-z0-9._-]+$"
)
DATE_RE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
BR_DATE_RE = re.compile(r"\b(\d{2})/(\d{2})/(\d{4})\b")

_MONTHS_PT: dict[str, int] = {
    "janeiro": 1,
    "fevereiro": 2,
    "marco": 3,
    "março": 3,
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

_PT_LONG_DATE_RE = re.compile(
    r"\b(\d{1,2})\s*(?:º|o|°)?\s+de\s+([a-zçãõéêíóú]+)\s+de\s+(\d{4})\b",
    re.IGNORECASE,
)
_SLUG_DATE_RE = re.compile(
    r"(?:^|/|-)("
    r"lei-organica|lei-complementar|decreto-lei|decreto|"
    r"emenda-legislativo|emenda-executivo|emenda|resolucao|ato|portaria|lei"
    r")-([a-z0-9._-]+)-de-(\d{1,2})-de-([a-zç]+)-de-(\d{4})(?:/|$|\?)",
    re.IGNORECASE,
)
_HREF_DATE_RE = re.compile(
    r"-de-(\d{1,2})-de-([a-zç]+)-de-(\d{4})(?:/|$|\?)",
    re.IGNORECASE,
)

_BILL_DOC_TYPES = frozenset(
    {
        "pl",
        "pdl",
        "plo",
        "pr",
        "plc",
        "plp",
        "pec",
        "req",
        "projeto_de_lei",
        "projeto_de_decreto_legislativo",
        "projeto_de_resolucao",
        "proposta_de_emenda",
    }
)
_BILL_TEXT_RE = re.compile(
    r"^(?:PL|PDL|PLO|PR|PLC|PLP|PEC|REQ)\b|"
    r"^(?:PROJETO\s+DE\s+(?:LEI|DECRETO\s+LEGISLATIVO|RESOLU[ÇC][ÃA]O)|"
    r"PROPOSTA\s+DE\s+EMENDA)\b",
    re.IGNORECASE,
)
_BILL_SLUG_RE = re.compile(
    r"/(?:projeto-de-lei|projeto-de-decreto-legislativo|projeto-de-resolucao|"
    r"proposta-de-emenda|pl|pdl|plo|pr)-\d+",
    re.IGNORECASE,
)

_HEADER_NORM_RE = re.compile(
    r"^(LEI\s+ORG[ÂA]NICA|LEI\s+COMPLEMENTAR|LEI|DECRETO-LEI|DECRETO|"
    r"EMENDA\s+À\s+LEI\s+ORG[ÂA]NICA|EMENDA|RESOLU[ÇC][ÃA]O)"
    r"(?:\s+MUNICIPAL)?\s*(?:N[º°o\.]*)?\s*([0-9][0-9.]*(?:-[A-Za-z0-9]+)?)"
    r"\s*,?\s*DE\s+(\d{1,2})\s*(?:º|o|°)?\s+DE\s+([a-zç]+)\s+DE\s+(\d{4})\b",
    re.IGNORECASE,
)

_EDITORIAL_NOTE_START_RE = re.compile(
    r"\(\s*(?:"
    r"Reda[çc][ãa]o\s+dad[ao]|"
    r"Inclu[íi]d[oa]|"
    r"Acrescid[oa]|"
    r"Alterad[oa]|"
    r"Revogad[oa]|"
    r"Vetad[oa]|"
    r"Vide\b|"
    r"Regulamentad[oa]|"
    r"Declarad[oa]\s+inconstitucional|"
    r"Suspens[oa]|"
    r"Entra\s+em\s+vigor|"
    r"Entrou\s+em\s+vigor|"
    r"Vig[êe]ncia|"
    r"NR"
    r")\b",
    re.IGNORECASE,
)
_EMPTY_SEARCH_MSG_RE = re.compile(
    r"\b(?:nenhum(?:a)?\s+(?:norma|resultado|registro)|n[ãa]o\s+(?:foram\s+)?encontrad[oa]s?|0\s+resultados?)\b",
    re.IGNORECASE,
)
_COMMENCEMENT_NOTE_RE = re.compile(
    r"(?:Entra|Entrou)\s+em\s+vigor\s+em\s+(\d{1,2})\s*(?:º|o|°)?\s+de\s+([a-zç]+)\s+de\s+(\d{4})",
    re.IGNORECASE,
)
_AMENDED_BY_RE = re.compile(
    r"(?:Reda[çc][ãa]o\s+dad[ao]\s+pel[ao]|Inclu[íi]d[oa]\s+pel[ao]|"
    r"Acrescid[oa]\s+pel[ao]|Alterad[oa]\s+pel[ao]|Revogad[oa]\s+pel[ao])\s+(.+?)\s*$",
    re.IGNORECASE,
)

_ART_START_RE = re.compile(
    r"^Art(?:igo|\.)?\s*(\d+(?:\.\d{3})*)(?:\s*[ºo°])?((?:-[A-Za-z]+)*)(?:\s*[ºo°])?(?=\s|[.\-–—]|$)",
    re.IGNORECASE,
)
_PAR_START_RE = re.compile(
    r"^(?:Parágrafo\s+[úu]nico|§\s*\d+(?:\s*[ºo°])?(?:-[A-Za-z]+)*)\b",
    re.IGNORECASE,
)
_INCISO_START_RE = re.compile(r"^([IVXLCDM]+)\s*[-–—]\s+", re.ASCII)
_ROMAN_RE = re.compile(
    r"^M{0,4}(?:CM|CD|D?C{0,3})(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})$"
)
_DEL_SPLIT_RE = re.compile(
    r"\s+(?=(?:Art(?:igo|\.)?\s*\d|Parágrafo\s+[úu]nico\b|§\s*\d|[IVXLCDM]+\s*[-–—]\s+))"
)
_FOOTER_STOP_RE = re.compile(
    r"^(?:PREFEITURA\s+DO\s+MUNIC[ÍI]PIO\s+DE\s+S[ÃA]O\s+PAULO|"
    r"Publicada\s+na\s+Secretaria|"
    r"Registrad[ao]\s+e\s+publicad[ao])",
    re.IGNORECASE,
)

_HEADING_RANKS: list[tuple[re.Pattern[str], int]] = [
    (re.compile(r"^PREÂMBULO\b", re.IGNORECASE), 0),
    (re.compile(r"^PARTE\b", re.IGNORECASE), 1),
    (re.compile(r"^LIVRO\b", re.IGNORECASE), 2),
    (re.compile(r"^T[ÍI]TULO\b", re.IGNORECASE), 3),
    (re.compile(r"^DISPOSI[ÇC][ÕO]ES\b", re.IGNORECASE), 3),
    (re.compile(r"^CAP[ÍI]TULO\b", re.IGNORECASE), 4),
    (re.compile(r"^SE[ÇC][ÃA]O\b", re.IGNORECASE), 5),
    (re.compile(r"^SUBSE[ÇC][ÃA]O\b", re.IGNORECASE), 6),
]

_SKIP_TAGS = frozenset({"script", "style", "svg", "noscript"})
_INLINE_SPACE_TAGS = frozenset({"br"})


def _strip_accents(value: str) -> str:
    nfd = unicodedata.normalize("NFD", value)
    return "".join(ch for ch in nfd if unicodedata.category(ch) != "Mn")


def _clean_text(value: str) -> str:
    text = value.replace("\xa0", " ").replace("\r", " ").replace("\n", " ").replace("\t", " ")
    return re.sub(r"\s{2,}", " ", text).strip()


def _parse_pt_date(day_s: str, month_s: str, year_s: str) -> str | None:
    month_key = _strip_accents(month_s.strip().lower())
    month = _MONTHS_PT.get(month_key)
    if month is None:
        return None
    try:
        return date(int(year_s), month, int(day_s)).isoformat()
    except ValueError:
        return None


def _parse_br_date(raw: str) -> str | None:
    m = BR_DATE_RE.search(raw or "")
    if not m:
        return None
    try:
        return date(int(m.group(3)), int(m.group(2)), int(m.group(1))).isoformat()
    except ValueError:
        return None


def _parse_href_date(href: str) -> str | None:
    m = _HREF_DATE_RE.search(href or "")
    if not m:
        return None
    return _parse_pt_date(m.group(1), m.group(2), m.group(3))


def _normalize_doc_type(raw_type: str, number: str = "", title_hint: str = "") -> str:
    norm = _strip_accents(raw_type).lower().strip()
    norm = re.sub(r"[\s\-]+", "_", norm)
    if number == "0" and ("organica" in _strip_accents(title_hint).lower() or norm in {"lei", "lei_organica"}):
        return "lei_organica"
    mapping = {
        "lei_organica": "lei_organica",
        "lei_complementar": "lei_complementar",
        "decreto_lei": "decreto.lei",
        "decreto.lei": "decreto.lei",
        "decreto": "decreto",
        "lei": "lei",
        "emenda": "emenda",
        "emenda_legislativo": "emenda",
        "emenda_executivo": "emenda",
        "emenda_a_lei_organica": "emenda",
        "resolucao": "resolucao",
        "ato": "ato",
        "portaria": "portaria",
    }
    return mapping.get(norm, re.sub(r"[^a-z0-9._-]+", "_", norm).strip("_") or "lei")


def _normalize_number(raw_num: str) -> str:
    cleaned = raw_num.strip().replace(".", "")
    cleaned = re.sub(r"[^A-Za-z0-9._-]+", "", cleaned)
    return cleaned or "0"


def _is_bill(raw_type: str = "", title: str = "", url: str = "") -> bool:
    if _normalize_doc_type(raw_type) in _BILL_DOC_TYPES:
        return True
    if raw_type and _BILL_TEXT_RE.match(_clean_text(raw_type)):
        return True
    if title and _BILL_TEXT_RE.match(_clean_text(title)):
        return True
    if url and _BILL_SLUG_RE.search(url):
        return True
    return False


def _extract_slug_metadata(url_or_path: str) -> tuple[str | None, str | None, str | None]:
    m = _SLUG_DATE_RE.search(url_or_path or "")
    if not m:
        return None, None, None
    raw_type, raw_num, day_s, month_s, year_s = m.groups()
    iso_date = _parse_pt_date(day_s, month_s, year_s)
    num = _normalize_number(raw_num)
    doc_type = _normalize_doc_type(raw_type, number=num, title_hint=url_or_path)
    return doc_type, num, iso_date


def _metadata_from_heading(title: str) -> tuple[str, str, str] | None:
    match = _HEADER_NORM_RE.match(_clean_text(title))
    if not match:
        return None
    raw_type, raw_num, day, month, year = match.groups()
    signed = _parse_pt_date(day, month, year)
    if signed is None:
        return None
    number = _normalize_number(raw_num)
    return _normalize_doc_type(raw_type, number, title), number, signed


def _infer_urn_from_url(url: str) -> str | None:
    doc_type, num, iso_date = _extract_slug_metadata(url)
    if doc_type and num and iso_date:
        return f"urn:jl:{SOURCE_ID}:{doc_type}:{iso_date};{num}"
    return None


def _heading_rank(heading: str) -> int | None:
    text = _clean_text(heading)
    for pat, rank in _HEADING_RANKS:
        if pat.match(text):
            return rank
    return None


def _is_roman(token: str) -> bool:
    return bool(token) and bool(_ROMAN_RE.fullmatch(token))


def _normalize_norm_key(label: str) -> str:
    norm = _strip_accents(_clean_text(label)).lower()
    norm = norm.replace("nº", "").replace("n°", "").replace("no", "")
    norm = re.sub(r"\s+", " ", norm).strip()
    m = re.search(r"([a-z]+)\s*([0-9][0-9.]*)\s*/\s*(\d{4})", norm)
    if m:
        return f"{m.group(1)}:{m.group(2).replace('.', '')}/{m.group(3)}"
    return norm


def _extract_editorial_notes(text: str) -> tuple[str, list[str]]:
    notes: list[str] = []
    cleaned = text
    while True:
        match = _EDITORIAL_NOTE_START_RE.search(cleaned)
        if not match:
            break
        start = match.start()
        depth = 0
        end: int | None = None
        for idx in range(start, len(cleaned)):
            ch = cleaned[idx]
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    end = idx + 1
                    break
        if end is None:
            close_idx = cleaned.find(")", start)
            if close_idx == -1:
                break
            end = close_idx + 1
        raw_note = _clean_text(cleaned[start:end])
        inner = raw_note[1:-1].strip() if raw_note.startswith("(") and raw_note.endswith(")") else raw_note
        if inner and inner not in notes:
            notes.append(inner)
        cleaned = cleaned[:start] + " " + cleaned[end:]
    cleaned = _clean_text(cleaned)
    return cleaned, notes


def _fetch_bytes(url: str, timeout: float = 30.0) -> bytes:
    target = urllib.parse.urlsplit(url)
    form = None
    if target.netloc == urllib.parse.urlsplit(DEFAULT_BASE_URL).netloc and target.path.startswith("/busca"):
        # The published page-size selector POSTs the active search fields.
        form = (target.query + "&limite=100").encode("ascii")
    req = urllib.request.Request(
        url, data=form,
        headers={"User-Agent": "JusticaLivre-Overlay/1.1 (+https://librejustice.org)", "Accept-Encoding": "gzip"},
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            data = resp.read()
            if data.startswith(b"\x1f\x8b"):
                data = gzip.decompress(data)
    except (
        urllib.error.HTTPError,
        urllib.error.URLError,
        http.client.IncompleteRead,
        TimeoutError,
        OSError,
    ) as exc:
        raise IncompleteInventoryError(f"Failed to fetch {url}: {exc}") from exc
    if not data or not data.strip():
        raise IncompleteInventoryError(f"Empty HTTP response from {url}")
    return data


def _validate_html_completeness(html_text: str, *, allow_partial: bool = False) -> None:
    if not html_text or not html_text.strip():
        raise IncompleteInventoryError("Empty HTML input")
    if allow_partial:
        return
    lower = html_text.lower()
    if "</html>" not in lower:
        raise IncompleteInventoryError("Truncated HTML: missing closing </html>")
    if "<body" in lower and "</body>" not in lower:
        raise IncompleteInventoryError("Truncated HTML: missing closing </body>")


@dataclass
class _Segment:
    text: str
    is_del: bool
    links: list[tuple[str, str]] = field(default_factory=list)


@dataclass
class _RawBlock:
    tag: str
    active_text: str
    active_links: list[tuple[str, str]]
    del_blocks: list[tuple[str, list[tuple[str, str]]]]


@dataclass
class _ParsedParagraph:
    text: str
    notes: list[str]
    links: list[tuple[str, str]]


@dataclass
class _ProvisionUnit:
    number: str
    title_path: str | None = None
    operative_paragraphs: list[_ParsedParagraph] = field(default_factory=list)
    struck_paragraphs: list[tuple[str, list[str], list[tuple[str, str]]]] = field(
        default_factory=list
    )


class _CatalogueHTMLParser(HTMLParser):
    """Extract act links and pagination next links from Prefeitura search results HTML."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.has_search_results = False
        self.act_links: list[str] = []
        self.next_links: list[str] = []
        self._results_buf: list[str] = []
        self._stack: list[tuple[str, str]] = []
        self._results_depth: int | None = None
        self._pagination_depth: int | None = None
        self._next_li_depth: int | None = None

    @property
    def results_text(self) -> str:
        return _clean_text("".join(self._results_buf))

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        t = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        cls_tokens = set(attr_map.get("class", "").lower().split())
        self._stack.append((t, attr_map.get("class", "")))

        if t == "div" and "search-results" in cls_tokens:
            self.has_search_results = True
            if self._results_depth is None:
                self._results_depth = len(self._stack)
        if t == "ul" and "pagination" in cls_tokens and self._pagination_depth is None:
            self._pagination_depth = len(self._stack)
        if t == "li" and "next" in cls_tokens and self._next_li_depth is None:
            self._next_li_depth = len(self._stack)

        if t == "a":
            href = attr_map.get("href", "").strip()
            rel = attr_map.get("rel", "").lower().split()
            if not href or href.startswith("#") or href.lower().startswith("javascript:"):
                return
            if "next" in rel or self._next_li_depth is not None:
                if href not in self.next_links:
                    self.next_links.append(href)
            elif self._results_depth is not None and self._pagination_depth is None:
                if href not in self.act_links:
                    self.act_links.append(href)

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()
        while self._stack:
            popped_tag, _ = self._stack.pop()
            depth = len(self._stack) + 1
            if self._results_depth == depth:
                self._results_depth = None
            if self._pagination_depth == depth:
                self._pagination_depth = None
            if self._next_li_depth == depth:
                self._next_li_depth = None
            if popped_tag == t:
                break

    def handle_data(self, data: str) -> None:
        if self._results_depth is not None and self._pagination_depth is None:
            self._results_buf.append(data)


class _ActHTMLParser(HTMLParser):
    """Parse Prefeitura de São Paulo consolidated, original, and detail HTML pages."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.title: str = ""
        self.breadcrumb_links: list[tuple[str, str]] = []
        self.breadcrumb_active: str = ""
        self.ementa_parts: list[str] = []
        self.custom_blocks: list[_RawBlock] = []
        self.fallback_blocks: list[_RawBlock] = []
        self.historico_items: list[tuple[str, list[tuple[str, str]]]] = []
        self.detail_rows: dict[str, str] = {}
        self.detail_heading: str = ""
        self.has_detail_box = False
        self.has_custom_style_body = False

        self._stack: list[str] = []
        self._skip_depth: int | None = None
        self._in_title = False
        self._breadcrumb_depth: int | None = None
        self._breadcrumb_active_depth: int | None = None
        self._ementa_depth: int | None = None
        self._custom_body_depth: int | None = None
        self._body_depth: int | None = None
        self._historico_depth: int | None = None
        self._detail_box_depth: int | None = None
        self._detail_h3_depth: int | None = None
        self._detail_tr_depth: int | None = None
        self._detail_td_depth: int | None = None
        self._detail_td_is_meta = False
        self._detail_meta_buf: list[str] = []
        self._detail_val_buf: list[str] = []
        self._current_detail_key: str = ""

        self._block_tag: str | None = None
        self._block_depth: int | None = None
        self._block_target_is_custom = False
        self._del_depth = 0
        self._segments: list[_Segment] = []
        self._seg_buf: list[str] = []
        self._seg_links: list[tuple[str, str]] = []

        self._hist_li_depth: int | None = None
        self._hist_buf: list[str] = []
        self._hist_links: list[tuple[str, str]] = []

        self._a_href: str | None = None
        self._a_buf: list[str] = []
        self._title_buf: list[str] = []
        self._ementa_buf: list[str] = []
        self._bc_active_buf: list[str] = []
        self._detail_h3_buf: list[str] = []

    def _flush_segment(self, is_del: bool) -> None:
        if self._seg_buf or self._seg_links:
            self._segments.append(
                _Segment(
                    text="".join(self._seg_buf),
                    is_del=is_del,
                    links=list(self._seg_links),
                )
            )
            self._seg_buf.clear()
            self._seg_links.clear()

    def _finalize_block(self) -> None:
        self._flush_segment(is_del=self._del_depth > 0)
        active_parts: list[str] = []
        active_links: list[tuple[str, str]] = []
        del_groups: list[tuple[str, list[tuple[str, str]]]] = []

        idx = 0
        while idx < len(self._segments):
            seg = self._segments[idx]
            if not seg.is_del:
                active_parts.append(seg.text)
                active_links.extend(seg.links)
                idx += 1
                continue

            # Combine adjacent <del> segments (e.g., <del>...(Redação dada pela </del><del><a>Lei...</a></del><del>)</del>)
            combined_del = [seg.text]
            combined_links = list(seg.links)
            while idx + 1 < len(self._segments):
                nxt = self._segments[idx + 1]
                if nxt.is_del:
                    combined_del.append(nxt.text)
                    combined_links.extend(nxt.links)
                    idx += 1
                elif (
                    not nxt.text.strip()
                    and idx + 2 < len(self._segments)
                    and self._segments[idx + 2].is_del
                ):
                    next_del = self._segments[idx + 2]
                    # Keep separate if the next <del> begins a distinct structural item
                    next_clean = next_del.text.lstrip()
                    if _ART_START_RE.match(next_clean) or _PAR_START_RE.match(next_clean) or _INCISO_START_RE.match(next_clean):
                        idx += 1
                        break
                    combined_del.append(nxt.text)
                    combined_del.append(next_del.text)
                    combined_links.extend(next_del.links)
                    idx += 2
                else:
                    break

            del_str = _clean_text("".join(combined_del))
            if del_str:
                # Split if multiple provisions were placed inside one <del>
                parts = _DEL_SPLIT_RE.split(del_str)
                if len(parts) > 1:
                    for part in parts:
                        p_clean = _clean_text(part)
                        if p_clean:
                            del_groups.append((p_clean, list(combined_links)))
                else:
                    del_groups.append((del_str, combined_links))
            idx += 1

        block = _RawBlock(
            tag=self._block_tag or "p",
            active_text=_clean_text("".join(active_parts)),
            active_links=active_links,
            del_blocks=del_groups,
        )
        if block.active_text or block.del_blocks:
            if self._block_target_is_custom:
                self.custom_blocks.append(block)
            else:
                self.fallback_blocks.append(block)

        self._block_tag = None
        self._block_depth = None
        self._del_depth = 0
        self._segments.clear()
        self._seg_buf.clear()
        self._seg_links.clear()

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        t = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}
        cls_tokens = set(attr_map.get("class", "").lower().split())
        elem_id = attr_map.get("id", "").lower()
        self._stack.append(t)
        depth = len(self._stack)

        if self._skip_depth is not None:
            return
        if t in _SKIP_TAGS or (
            t == "div" and ({"bx-mensagem", "share-dialog", "bx-content-links"} & cls_tokens)
        ):
            self._skip_depth = depth
            return

        if t == "title":
            self._in_title = True
            self._title_buf.clear()
            return

        if t == "ol" and "breadcrumb" in cls_tokens and self._breadcrumb_depth is None:
            self._breadcrumb_depth = depth
        if self._breadcrumb_depth is not None and t == "li" and "active" in cls_tokens:
            self._breadcrumb_active_depth = depth
            self._bc_active_buf.clear()

        if t == "div" and "bx-ementa" in cls_tokens and self._ementa_depth is None:
            self._ementa_depth = depth
        elif t == "div" and "customstyle" in cls_tokens and "bx-ementa" not in cls_tokens:
            if self._custom_body_depth is None:
                self._custom_body_depth = depth
                self.has_custom_style_body = True

        if t == "body" and self._body_depth is None:
            self._body_depth = depth

        if (elem_id == "historico" or (t == "div" and "bx-rhistorico" in cls_tokens)) and self._historico_depth is None:
            self._historico_depth = depth

        if t == "div" and "bx-tbhistorico" in cls_tokens and self._detail_box_depth is None:
            self._detail_box_depth = depth
            self.has_detail_box = True

        if self._detail_box_depth is not None:
            if t == "h3" and self._detail_h3_depth is None:
                self._detail_h3_depth = depth
                self._detail_h3_buf.clear()
            elif t == "tr" and self._detail_tr_depth is None:
                self._detail_tr_depth = depth
                self._current_detail_key = ""
                self._detail_meta_buf.clear()
                self._detail_val_buf.clear()
            elif t == "td" and self._detail_tr_depth is not None and self._detail_td_depth is None:
                self._detail_td_depth = depth
                self._detail_td_is_meta = "namemeta" in cls_tokens

        if self._historico_depth is not None and t == "li" and self._hist_li_depth is None:
            self._hist_li_depth = depth
            self._hist_buf.clear()
            self._hist_links.clear()

        if (
            self._custom_body_depth is not None or self._body_depth is not None
        ) and self._ementa_depth is None and self._detail_box_depth is None and self._historico_depth is None:
            if t in {"p", "h1", "h2", "h3", "h4", "h5", "h6"} and self._block_depth is None:
                self._block_tag = t
                self._block_depth = depth
                self._block_target_is_custom = self._custom_body_depth is not None
                self._del_depth = 0
                self._segments.clear()
                self._seg_buf.clear()
                self._seg_links.clear()
                return

        if self._block_depth is not None:
            if t in {"del", "strike", "s"}:
                if self._del_depth == 0:
                    self._flush_segment(is_del=False)
                self._del_depth += 1
            elif t in _INLINE_SPACE_TAGS:
                self._seg_buf.append(" ")

        if t == "a":
            self._a_href = attr_map.get("href", "").strip()
            self._a_buf.clear()

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()
        while self._stack:
            popped = self._stack.pop()
            depth = len(self._stack) + 1

            if self._skip_depth == depth:
                self._skip_depth = None
                if popped == t:
                    break
                continue
            if self._skip_depth is not None:
                if popped == t:
                    break
                continue

            if t == "title" and self._in_title:
                self.title = _clean_text("".join(self._title_buf))
                self._in_title = False

            if t == "a" and self._a_href is not None:
                link_text = _clean_text("".join(self._a_buf))
                href = self._a_href
                if self._breadcrumb_depth is not None and link_text:
                    self.breadcrumb_links.append((link_text, href))
                if self._block_depth is not None and href:
                    self._seg_links.append((link_text, href))
                if self._hist_li_depth is not None and href:
                    self._hist_links.append((link_text, href))
                self._a_href = None
                self._a_buf.clear()

            if self._block_depth is not None and t in {"del", "strike", "s"} and self._del_depth > 0:
                if self._del_depth == 1:
                    self._flush_segment(is_del=True)
                self._del_depth -= 1

            if self._block_depth == depth:
                self._finalize_block()

            if self._hist_li_depth == depth:
                hist_text = _clean_text("".join(self._hist_buf))
                if hist_text:
                    self.historico_items.append((hist_text, list(self._hist_links)))
                self._hist_li_depth = None

            if self._detail_h3_depth == depth:
                self.detail_heading = _clean_text("".join(self._detail_h3_buf))
                self._detail_h3_depth = None

            if self._detail_td_depth == depth:
                if self._detail_td_is_meta:
                    self._current_detail_key = _clean_text("".join(self._detail_meta_buf))
                self._detail_td_depth = None
                self._detail_td_is_meta = False

            if self._detail_tr_depth == depth:
                if self._current_detail_key:
                    val = _clean_text("".join(self._detail_val_buf))
                    self.detail_rows[self._current_detail_key] = val
                self._detail_tr_depth = None

            if self._breadcrumb_active_depth == depth:
                self.breadcrumb_active = _clean_text("".join(self._bc_active_buf))
                self._breadcrumb_active_depth = None
            if self._breadcrumb_depth == depth:
                self._breadcrumb_depth = None
            if self._ementa_depth == depth:
                ementa = _clean_text("".join(self._ementa_buf))
                if ementa:
                    self.ementa_parts.append(ementa)
                self._ementa_buf.clear()
                self._ementa_depth = None
            if self._custom_body_depth == depth:
                self._custom_body_depth = None
            if self._body_depth == depth:
                self._body_depth = None
            if self._historico_depth == depth:
                self._historico_depth = None
            if self._detail_box_depth == depth:
                self._detail_box_depth = None

            if popped == t:
                break

    def handle_data(self, data: str) -> None:
        if self._skip_depth is not None:
            return
        if self._in_title:
            self._title_buf.append(data)
        if self._breadcrumb_active_depth is not None:
            self._bc_active_buf.append(data)
        if self._ementa_depth is not None:
            self._ementa_buf.append(data)
        if self._a_href is not None:
            self._a_buf.append(data)
        if self._hist_li_depth is not None:
            self._hist_buf.append(data)
        if self._detail_h3_depth is not None:
            self._detail_h3_buf.append(data)
        if self._detail_td_depth is not None:
            if self._detail_td_is_meta:
                self._detail_meta_buf.append(data)
            else:
                self._detail_val_buf.append(data)
        if self._block_depth is not None:
            self._seg_buf.append(data)


def _build_historico_index(
    historico_items: list[tuple[str, list[tuple[str, str]]]],
) -> dict[str, dict[str, str | None]]:
    index: dict[str, dict[str, str | None]] = {}
    for item_text, links in historico_items:
        comm_date: str | None = None
        m_comm = _COMMENCEMENT_NOTE_RE.search(item_text)
        if m_comm:
            comm_date = _parse_pt_date(m_comm.group(1), m_comm.group(2), m_comm.group(3))
        for link_label, href in links:
            key = _normalize_norm_key(link_label)
            href_date = _parse_href_date(href)
            if key:
                index[key] = {
                    "label": link_label,
                    "href_date": href_date,
                    "commencement_date": comm_date,
                }
    return index


def _resolve_note_metadata(
    notes: list[str],
    links: list[tuple[str, str]],
    historico_index: dict[str, dict[str, str | None]],
) -> tuple[str | None, str | None, str | None]:
    """Return (effective_from, evidence, amended_by) from editorial notes + links + historico."""
    explicit_comm_date: str | None = None
    amended_by: str | None = None
    href_date: str | None = None

    for note in notes:
        m_comm = _COMMENCEMENT_NOTE_RE.search(note)
        if m_comm:
            explicit_comm_date = _parse_pt_date(m_comm.group(1), m_comm.group(2), m_comm.group(3))
        m_amend = _AMENDED_BY_RE.search(note)
        if m_amend and amended_by is None:
            amended_by = _clean_text(m_amend.group(1))

    for link_label, href in links:
        parsed_href_date = _parse_href_date(href)
        if parsed_href_date:
            href_date = parsed_href_date
        norm_key = _normalize_norm_key(link_label)
        hist = historico_index.get(norm_key)
        if hist:
            if not explicit_comm_date and hist.get("commencement_date"):
                explicit_comm_date = hist["commencement_date"]
            if not href_date and hist.get("href_date"):
                href_date = hist["href_date"]
            if amended_by is None and hist.get("label"):
                amended_by = hist["label"]

    if amended_by and not explicit_comm_date:
        hist = historico_index.get(_normalize_norm_key(amended_by))
        if hist:
            if hist.get("commencement_date"):
                explicit_comm_date = hist["commencement_date"]
            if not href_date and hist.get("href_date"):
                href_date = hist["href_date"]

    if explicit_comm_date:
        return explicit_comm_date, "commencement_clause", amended_by
    if href_date and amended_by:
        return href_date, "publisher_note", amended_by
    return None, None, amended_by


def _build_versions_for_unit(
    unit: _ProvisionUnit,
    doc_date: str | None,
    historico_index: dict[str, dict[str, str | None]],
    today_str: str,
) -> tuple[list[dict[str, Any]], str]:
    """Construct verified chronological versions[] or return ([], 'unavailable')."""
    if not unit.operative_paragraphs:
        return [], "unavailable"

    op_first = unit.operative_paragraphs[0]
    op_full_text = "\n".join(p.text for p in unit.operative_paragraphs if p.text)
    if not op_full_text:
        return [], "unavailable"

    # Determine if this unit has any temporal evidence at all
    has_struck = bool(unit.struck_paragraphs)
    op_all_notes: list[str] = []
    op_all_links: list[tuple[str, str]] = []
    for p in unit.operative_paragraphs:
        op_all_notes.extend(p.notes)
        op_all_links.extend(p.links)

    if not has_struck and not op_first.notes:
        return [], "unavailable"

    # Group struck paragraphs into version snapshots
    raw_snapshots: list[tuple[str, str, str, str | None]] = []
    # Each snapshot: (text, effective_from, evidence, amended_by)
    for raw_text, notes, links in unit.struck_paragraphs:
        eff_from, evidence, amended_by = _resolve_note_metadata(notes, links, historico_index)
        is_sub_para = bool(_PAR_START_RE.match(raw_text)) and not _ART_START_RE.match(raw_text)
        if eff_from is None:
            if is_sub_para and raw_snapshots:
                # Continuation paragraph (e.g. Parágrafo único) of preceding struck Art.
                prev_text, prev_eff, prev_ev, prev_am = raw_snapshots[-1]
                raw_snapshots[-1] = (f"{prev_text}\n{raw_text}", prev_eff, prev_ev, prev_am)
                continue
            if not notes and doc_date:
                eff_from = doc_date
                evidence = "publication"
                amended_by = None
            else:
                return [], "unavailable"

        # If a Parágrafo único was struck on its own (e.g., Art. 1º in LOM), prepend caput if no struck Art. exists
        if is_sub_para and not raw_snapshots and _ART_START_RE.match(op_first.text):
            raw_text = f"{op_first.text}\n{raw_text}"

        if raw_snapshots and raw_snapshots[-1][1] == eff_from and raw_snapshots[-1][3] == amended_by:
            prev_text, prev_eff, prev_ev, prev_am = raw_snapshots[-1]
            raw_snapshots[-1] = (f"{prev_text}\n{raw_text}", prev_eff, prev_ev, prev_am)
        else:
            assert evidence is not None
            raw_snapshots.append((raw_text, eff_from, evidence, amended_by))

    # Resolve operative version effective_from, evidence, amended_by
    op_eff_from, op_evidence, op_amended_by = _resolve_note_metadata(
        op_first.notes, op_first.links, historico_index
    )
    if op_eff_from is None and op_all_notes:
        op_eff_from, op_evidence, op_amended_by = _resolve_note_metadata(
            op_all_notes, op_all_links, historico_index
        )
    if op_eff_from is None:
        return [], "unavailable"
    assert op_evidence is not None

    raw_snapshots.append((op_full_text, op_eff_from, op_evidence, op_amended_by))
    raw_snapshots.sort(key=lambda item: item[1])

    # Reject duplicate effective_from dates that would create ambiguous intervals
    seen_dates: set[str] = set()
    for _t, eff, _ev, _am in raw_snapshots:
        if eff in seen_dates:
            return [], "unavailable"
        seen_dates.add(eff)

    versions: list[dict[str, Any]] = []
    for idx, (text_val, eff_from, evidence, amended_by) in enumerate(raw_snapshots):
        if idx + 1 < len(raw_snapshots):
            next_eff = date.fromisoformat(raw_snapshots[idx + 1][1])
            eff_to = (next_eff - timedelta(days=1)).isoformat()
            status = "superseded"
        else:
            eff_to = None
            status = "not_yet_in_force" if eff_from > today_str else "in_force"

        versions.append(
            {
                "text": text_val,
                "effective_from": eff_from,
                "effective_to": eff_to,
                "status": status,
                "amended_by": amended_by,
                "evidence": evidence,
            }
        )

    return versions, "verified"


def _extract_articles_and_units(
    blocks: list[_RawBlock],
) -> tuple[dict[str, _ProvisionUnit], bool, bool]:
    """Parse structural articles & caput-level incisos from body blocks.

    Returns (units_by_key, saw_del_blocks, saw_editorial_notes).
    """
    units: dict[str, _ProvisionUnit] = {}
    heading_stack: list[tuple[int, str]] = []
    in_sumario = False
    stopped_footer = False
    saw_del = False
    saw_notes = False

    current_art_key: str | None = None
    in_caput = False
    active_target_key: str | None = None

    del_art_key: str | None = None
    del_in_caput = False
    del_target_key: str | None = None

    def _ensure_unit(key: str) -> _ProvisionUnit:
        if key not in units:
            tpath = " > ".join(h for _, h in heading_stack) if heading_stack else None
            units[key] = _ProvisionUnit(number=key, title_path=tpath)
        return units[key]

    def _current_title_path() -> str | None:
        return " > ".join(h for _, h in heading_stack) if heading_stack else None

    for block in blocks:
        if stopped_footer:
            break

        # Detect and skip SUMÁRIO table of contents
        active_clean = block.active_text
        if block.tag == "p" and active_clean.upper() == "SUMÁRIO":
            in_sumario = True
            continue
        if in_sumario:
            if block.tag in {"h1", "h2", "h3", "h4", "h5", "h6"} or _ART_START_RE.match(active_clean):
                in_sumario = False
            else:
                continue

        if block.tag in {"h1", "h2", "h3", "h4", "h5", "h6"}:
            rank = _heading_rank(active_clean)
            if rank is not None:
                while heading_stack and heading_stack[-1][0] >= rank:
                    heading_stack.pop()
                heading_stack.append((rank, active_clean))
            continue

        if active_clean and _FOOTER_STOP_RE.match(active_clean) and current_art_key is not None:
            stopped_footer = True
            continue

        # 1. Process active (non-<del>) text in this block
        if active_clean:
            clean_op, op_notes = _extract_editorial_notes(active_clean)
            if op_notes:
                saw_notes = True

            m_art = _ART_START_RE.match(clean_op)
            if m_art:
                art_num = m_art.group(1).replace(".", "") + m_art.group(2).upper()
                current_art_key = art_num
                in_caput = True
                active_target_key = art_num
                del_art_key = art_num
                del_in_caput = True
                del_target_key = art_num
                unit = _ensure_unit(art_num)
                if unit.title_path is None:
                    unit.title_path = _current_title_path()
                if clean_op:
                    unit.operative_paragraphs.append(
                        _ParsedParagraph(text=clean_op, notes=op_notes, links=block.active_links)
                    )
            elif _PAR_START_RE.match(clean_op) and current_art_key is not None:
                in_caput = False
                active_target_key = current_art_key
                del_in_caput = False
                del_target_key = current_art_key
                unit = _ensure_unit(current_art_key)
                if clean_op:
                    unit.operative_paragraphs.append(
                        _ParsedParagraph(text=clean_op, notes=op_notes, links=block.active_links)
                    )
            else:
                m_inc = _INCISO_START_RE.match(clean_op)
                if m_inc and _is_roman(m_inc.group(1)) and current_art_key is not None:
                    roman = m_inc.group(1).upper()
                    if in_caput:
                        inc_key = f"{current_art_key}, {roman}"
                        active_target_key = inc_key
                        del_art_key = current_art_key
                        del_in_caput = True
                        del_target_key = inc_key
                        unit = _ensure_unit(inc_key)
                        if unit.title_path is None:
                            unit.title_path = _current_title_path()
                    else:
                        # Sub-inciso inside § or Parágrafo único stays attached to the article
                        unit = _ensure_unit(current_art_key)
                    if clean_op:
                        unit.operative_paragraphs.append(
                            _ParsedParagraph(text=clean_op, notes=op_notes, links=block.active_links)
                        )
                elif active_target_key is not None and clean_op:
                    # Continuation line of active article/inciso (skip pre-Art. 1 preamble/title lines)
                    unit = _ensure_unit(active_target_key)
                    unit.operative_paragraphs.append(
                        _ParsedParagraph(text=clean_op, notes=op_notes, links=block.active_links)
                    )

        # 2. Process <del> segments in this block
        for del_raw, del_links in block.del_blocks:
            saw_del = True
            clean_del, del_notes = _extract_editorial_notes(del_raw)
            if del_notes:
                saw_notes = True
            if not clean_del:
                continue

            m_del_art = _ART_START_RE.match(clean_del)
            if m_del_art:
                d_art = m_del_art.group(1).replace(".", "") + m_del_art.group(2).upper()
                # Inline <del>Art. 13 ...</del> inside Art. 12's <p> must not clobber active Art. 12
                if not active_clean:
                    del_art_key = d_art
                    del_in_caput = True
                    del_target_key = d_art
                unit = _ensure_unit(d_art)
                unit.struck_paragraphs.append((clean_del, del_notes, del_links))
            elif _PAR_START_RE.match(clean_del):
                target = del_art_key or current_art_key
                if target is not None:
                    del_in_caput = False
                    del_target_key = target
                    unit = _ensure_unit(target)
                    unit.struck_paragraphs.append((clean_del, del_notes, del_links))
            else:
                m_del_inc = _INCISO_START_RE.match(clean_del)
                if m_del_inc and _is_roman(m_del_inc.group(1)):
                    roman = m_del_inc.group(1).upper()
                    base_art = del_art_key or current_art_key
                    if base_art is not None:
                        if del_in_caput:
                            d_inc_key = f"{base_art}, {roman}"
                            del_target_key = d_inc_key
                            unit = _ensure_unit(d_inc_key)
                        else:
                            unit = _ensure_unit(base_art)
                        unit.struck_paragraphs.append((clean_del, del_notes, del_links))
                elif del_target_key is not None:
                    unit = _ensure_unit(del_target_key)
                    unit.struck_paragraphs.append((clean_del, del_notes, del_links))

    return units, saw_del, saw_notes


def _derive_act_metadata(
    parsed_html: _ActHTMLParser,
    blocks: list[_RawBlock],
    source_url: str,
) -> tuple[str, str, str, str, str | None, str]:
    """Derive (doc_type, number, date, title, publication_date, status) from HTML & URL."""
    title_clean = re.sub(r"\s*[«»|].*$", "", parsed_html.title).strip()
    doc_type, number, doc_date = _metadata_from_heading(title_clean) or _extract_slug_metadata(source_url)
    pub_date: str | None = None
    title = ""
    status = "in_force"

    # Check breadcrumb links for canonical slug
    if not (doc_type and number and doc_date):
        for bc_text, bc_href in parsed_html.breadcrumb_links:
            dt, num, dt_iso = _extract_slug_metadata(bc_href)
            if dt and num and dt_iso:
                doc_type, number, doc_date = dt, num, dt_iso
                if not title:
                    title = bc_text
                break

    # Check detail table metadata if present
    if parsed_html.detail_rows:
        tipo_val = ""
        for k, v in parsed_html.detail_rows.items():
            kl = _strip_accents(k).lower()
            if kl == "tipo":
                tipo_val = v
            elif "assinatura" in kl:
                parsed_d = _parse_br_date(v)
                if parsed_d:
                    doc_date = doc_date or parsed_d
            elif "publicacao" in kl:
                parsed_p = _parse_br_date(v)
                if parsed_p:
                    pub_date = parsed_p
            elif "situacao" in kl:
                vu = _strip_accents(v).upper()
                if "REVOGAD" in vu:
                    status = "revoked"
                elif any(tok in vu for tok in ("ALTERAD", "EM VIGOR", "VIGENTE", "SEM REVOGA")):
                    status = "in_force"
                else:
                    status = "unknown"

        if parsed_html.detail_heading:
            title = parsed_html.detail_heading
            m_det = re.search(
                r"\(([^)]+)\)",
                parsed_html.detail_heading,
            )
            if m_det:
                m_hdr = _HEADER_NORM_RE.match(_clean_text(m_det.group(1)))
                if m_hdr:
                    raw_t, raw_n, d_s, m_s, y_s = m_hdr.groups()
                    number = number or _normalize_number(raw_n)
                    doc_date = doc_date or _parse_pt_date(d_s, m_s, y_s)
                    doc_type = doc_type or _normalize_doc_type(raw_t, number=number, title_hint=title)
        if tipo_val and not doc_type:
            doc_type = _normalize_doc_type(tipo_val, number=number or "", title_hint=title)

    # Check HTML <title> and body header paragraphs
    candidates = [title_clean]
    for blk in blocks[:6]:
        if blk.active_text:
            candidates.append(blk.active_text)
    for cand in candidates:
        m_hdr = _HEADER_NORM_RE.match(cand)
        if m_hdr:
            raw_t, raw_n, d_s, m_s, y_s = m_hdr.groups()
            num_cand = _normalize_number(raw_n)
            date_cand = _parse_pt_date(d_s, m_s, y_s)
            type_cand = _normalize_doc_type(raw_t, number=num_cand, title_hint=cand)
            doc_type = doc_type or type_cand
            number = number or num_cand
            doc_date = doc_date or date_cand
            if not title:
                title = cand
            break

    # Refine Lei Orgânica classification when title/ementa indicates it
    ementa_joined = " ".join(parsed_html.ementa_parts)
    if (
        number == "0"
        and "organica" in _strip_accents(f"{title} {ementa_joined} {title_clean}").lower()
    ):
        doc_type = "lei_organica"

    if not title:
        if parsed_html.ementa_parts and len(parsed_html.ementa_parts[0]) <= 140 and (
            "lei org" in _strip_accents(parsed_html.ementa_parts[0]).lower()
        ):
            title = parsed_html.ementa_parts[0]
        elif title_clean:
            title = title_clean
        elif doc_type and number and doc_date:
            title = f"{doc_type.replace('_', ' ').title()} nº {number}, de {doc_date}"

    if not (doc_type and number and doc_date):
        raise IncompleteInventoryError(
            f"Could not extract municipal norm metadata (type={doc_type!r}, number={number!r}, date={doc_date!r}) from {source_url}"
        )

    return doc_type, number, doc_date, title, pub_date, status


def _parse_html_document(
    html_bytes: bytes,
    manifest: dict[str, Any],
    *,
    source_url: str,
    fetched_at: str | None = None,
    capture_sha256: str | None = None,
    capture_media_type: str = "text/html",
    capture_role: str | None = None,
    synthetic_id: str | None = None,
    allow_partial: bool = False,
) -> dict[str, Any] | None:
    html_text = html_bytes.decode("utf-8", errors="replace")
    _validate_html_completeness(html_text, allow_partial=allow_partial)

    parser = _ActHTMLParser()
    parser.feed(html_text)
    parser.close()

    blocks = (
        parser.custom_blocks
        if parser.has_custom_style_body
        else ([] if parser.has_detail_box else parser.fallback_blocks)
    )

    # Check if bill
    title_cand = re.sub(r"\s*[«»|].*$", "", parser.title).strip()
    tipo_row = next(
        (v for k, v in parser.detail_rows.items() if _strip_accents(k).lower() == "tipo"),
        "",
    )
    if _is_bill(raw_type=tipo_row, title=title_cand, url=source_url):
        return None

    doc_type, number, doc_date, title, pub_date, status = _derive_act_metadata(
        parser, blocks, source_url
    )
    if _is_bill(raw_type=doc_type, title=title, url=source_url):
        return None

    doc_id = synthetic_id or f"urn:jl:{SOURCE_ID}:{doc_type}:{doc_date};{number}"
    if not (SYNTHETIC_URN_RE.fullmatch(doc_id) or LEXML_URN_RE.fullmatch(doc_id)):
        raise ValueError(f"Generated invalid URN {doc_id!r}")

    retrieved_at = fetched_at or now_iso_utc()
    today_str = retrieved_at[:10] if len(retrieved_at) >= 10 else now_iso_utc()[:10]
    sha256_hex = capture_sha256 or hashlib.sha256(html_bytes).hexdigest()

    def _build_metadata_only_doc() -> dict[str, Any]:
        ementa = next(
            (v for k, v in parser.detail_rows.items() if _strip_accents(k).lower() == "ementa"),
            "",
        )
        meta_doc: dict[str, Any] = {
            "id": doc_id,
            "source_id": SOURCE_ID,
            "jurisdiction": JURISDICTION,
            "doc_type": doc_type,
            "number": number,
            "date": doc_date,
            "title": title,
            "text": ementa,
            "articles": [],
            "consolidated": False,
            "status": status,
            "availability": "metadata_only",
            "capture": {
                "sha256": sha256_hex,
                "media_type": capture_media_type,
                "role": capture_role or "act_record",
                "retrieved_at": retrieved_at,
            },
            "licence": str(manifest.get("licence_note") or DEFAULT_LICENCE),
            "source_url": source_url,
            "fetched_at": retrieved_at,
            "schema_version": SCHEMA_VERSION,
        }
        if pub_date:
            meta_doc["publication_date"] = pub_date
        return meta_doc

    # Detail-only metadata record
    if parser.has_detail_box and not blocks:
        return _build_metadata_only_doc()

    units, saw_del, saw_notes = _extract_articles_and_units(blocks)
    historico_index = _build_historico_index(parser.historico_items)

    articles: list[dict[str, Any]] = []
    full_text_parts: list[str] = []
    if parser.ementa_parts:
        full_text_parts.append("\n".join(parser.ementa_parts))

    for unit in units.values():
        if not unit.operative_paragraphs:
            continue
        op_text = "\n".join(p.text for p in unit.operative_paragraphs if p.text)
        if not op_text:
            continue

        all_notes: list[str] = []
        for p in unit.operative_paragraphs:
            for n in p.notes:
                if n not in all_notes:
                    all_notes.append(n)
        for _raw, notes, _links in unit.struck_paragraphs:
            for n in notes:
                if n not in all_notes:
                    all_notes.append(n)

        versions, history = _build_versions_for_unit(unit, doc_date, historico_index, today_str)
        art_obj: dict[str, Any] = {
            "number": unit.number,
            "text": op_text,
            "history": history,
        }
        if unit.title_path:
            art_obj["title_path"] = unit.title_path
        if all_notes:
            art_obj["editorial_notes"] = all_notes
        if history == "verified" and versions:
            art_obj["versions"] = versions

        articles.append(art_obj)
        full_text_parts.append(op_text)

    if not articles:
        if parser.has_detail_box:
            return _build_metadata_only_doc()
        raise IncompleteInventoryError(
            f"No statutory articles extracted from {source_url}"
        )

    bc_active_lower = _strip_accents(parser.breadcrumb_active).lower()
    is_consolidated = bool(
        "consolidado" in bc_active_lower
        or "/consolidado" in source_url.lower()
        or saw_del
        or saw_notes
        or bool(parser.historico_items)
    )
    role = capture_role or ("consolidated_text" if is_consolidated else "original_text")

    doc = {
        "id": doc_id,
        "source_id": SOURCE_ID,
        "jurisdiction": JURISDICTION,
        "doc_type": doc_type,
        "number": number,
        "date": doc_date,
        "title": title,
        "text": "\n".join(full_text_parts),
        "articles": articles,
        "consolidated": is_consolidated,
        "status": status,
        "availability": "full_text",
        "capture": {
            "sha256": sha256_hex,
            "media_type": capture_media_type,
            "role": role,
            "retrieved_at": retrieved_at,
        },
        "licence": str(manifest.get("licence_note") or DEFAULT_LICENCE),
        "source_url": source_url,
        "fetched_at": retrieved_at,
        "schema_version": SCHEMA_VERSION,
    }
    if pub_date:
        doc["publication_date"] = pub_date
    return doc


def _canonical_source_url(path: Path | None, html_text: str, manifest: dict[str, Any]) -> str:
    parser = _ActHTMLParser()
    parser.feed(html_text)
    parser.close()
    for _label, href in parser.breadcrumb_links:
        if _SLUG_DATE_RE.search(href):
            base = str(manifest.get("text_source") or manifest.get("url") or DEFAULT_BASE_URL).rstrip("/")
            if href.startswith(("http://", "https://")):
                return href
            return urllib.parse.urljoin(base + "/", href.lstrip("/"))
    if path is not None:
        return path.resolve().as_uri()
    return str(manifest.get("url") or DEFAULT_BASE_URL)


def _merge_detail_into_consolidated(
    cons_doc: dict[str, Any], detail_doc: dict[str, Any]
) -> dict[str, Any]:
    merged = dict(cons_doc)
    if detail_doc.get("publication_date"):
        merged["publication_date"] = detail_doc["publication_date"]
    if detail_doc.get("status") in {"revoked", "not_yet_in_force"}:
        merged["status"] = detail_doc["status"]
    return merged


def _parse_json_payload(
    payload: Any,
    manifest: dict[str, Any],
    *,
    raw_bytes: bytes | None = None,
) -> InventoryResult:
    if isinstance(payload, dict) and "total_pages" in payload and "pages" in payload:
        total_pages = payload.get("total_pages")
        pages = payload.get("pages")
        if not isinstance(total_pages, int) or isinstance(total_pages, bool) or total_pages <= 0:
            raise IncompleteInventoryError(f"Invalid total_pages in paginated inventory: {total_pages!r}")
        if not isinstance(pages, list):
            raise IncompleteInventoryError("Paginated inventory 'pages' must be a list")

        pages_by_num: dict[int, dict[str, Any]] = {}
        for p in pages:
            if isinstance(p, dict) and isinstance(p.get("page"), int):
                pages_by_num[p["page"]] = p
        missing = [num for num in range(1, total_pages + 1) if num not in pages_by_num]
        if missing:
            raise IncompleteInventoryError(
                f"Incomplete paginated inventory: missing page(s) {missing} of {total_pages}"
            )

        docs: list[dict[str, Any]] = []
        failures: list[FailedRecord] = []
        for page_num in range(1, total_pages + 1):
            page_obj = pages_by_num[page_num]
            recs = page_obj.get("records", page_obj.get("items"))
            if not isinstance(recs, list):
                raise IncompleteInventoryError(f"Page {page_num} missing records list")
            for rec in recs:
                sub = _parse_json_payload(rec, manifest)
                docs.extend(sub.documents)
                failures.extend(sub.failures)
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    if isinstance(payload, dict) and ("records" in payload or "items" in payload):
        items = payload.get("records", payload.get("items"))
        if not isinstance(items, list):
            raise IncompleteInventoryError("Inventory 'records'/'items' must be a list")
        docs = []
        failures = []
        for item in items:
            sub = _parse_json_payload(item, manifest)
            docs.extend(sub.documents)
            failures.extend(sub.failures)
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    if isinstance(payload, list):
        docs = []
        failures = []
        for item in payload:
            sub = _parse_json_payload(item, manifest)
            docs.extend(sub.documents)
            failures.extend(sub.failures)
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    if isinstance(payload, dict):
        if "consolidated_html" in payload and "detail_html" in payload:
            cons_raw = payload["consolidated_html"]
            det_raw = payload["detail_html"]
            cons_bytes = cons_raw.encode("utf-8") if isinstance(cons_raw, str) else bytes(cons_raw)
            det_bytes = det_raw.encode("utf-8") if isinstance(det_raw, str) else bytes(det_raw)
            src_url = str(payload.get("url") or manifest.get("url") or DEFAULT_BASE_URL)
            cons_doc = _parse_html_document(
                cons_bytes,
                manifest,
                source_url=src_url,
                fetched_at=payload.get("fetched_at"),
                allow_partial=False,
            )
            det_doc = _parse_html_document(
                det_bytes,
                manifest,
                source_url=src_url,
                fetched_at=payload.get("fetched_at"),
                allow_partial=False,
            )
            if cons_doc is None:
                return InventoryResult(inventory_count=0, documents=[], failures=[])
            if det_doc is not None:
                cons_doc = _merge_detail_into_consolidated(cons_doc, det_doc)
            return InventoryResult(inventory_count=1, documents=[cons_doc], failures=[])

        if "raw_html" in payload:
            raw_html = str(payload["raw_html"])
            url = str(payload.get("url") or manifest.get("url") or DEFAULT_BASE_URL)
            fetched_at = str(payload.get("fetched_at") or now_iso_utc())
            synthetic_id = payload.get("synthetic_id")
            if raw_bytes is None:
                raw_bytes = json.dumps(payload, ensure_ascii=False).encode("utf-8")
            sha_hex = hashlib.sha256(raw_bytes).hexdigest()
            is_partial_capture = bool(synthetic_id and payload.get("http_status") == 200)
            doc = _parse_html_document(
                raw_html.encode("utf-8"),
                manifest,
                source_url=url,
                fetched_at=fetched_at,
                capture_sha256=sha_hex,
                capture_media_type="application/json",
                capture_role="consolidated_text" if "/consolidado" in url else None,
                synthetic_id=str(synthetic_id) if synthetic_id else None,
                allow_partial=is_partial_capture,
            )
            docs = [doc] if doc is not None else []
            return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

        if "id" in payload and "source_id" in payload:
            return InventoryResult(inventory_count=1, documents=[payload], failures=[])

    raise IncompleteInventoryError("Unsupported JSON payload for sp_municipal parser")


def _parse_catalogue_url_or_html(
    first_html_bytes: bytes,
    base_url: str,
    manifest: dict[str, Any],
) -> InventoryResult | None:
    """If HTML contains search-results catalogue markup, paginate and fetch all acts."""
    first_text = first_html_bytes.decode("utf-8", errors="replace")
    cat = _CatalogueHTMLParser()
    cat.feed(first_text)
    cat.close()
    if not cat.has_search_results:
        return None

    _validate_html_completeness(first_text, allow_partial=False)

    if not cat.act_links and not _EMPTY_SEARCH_MSG_RE.search(cat.results_text):
        raise IncompleteInventoryError(
            f"Empty search-results container without result rows or explicit empty-result message: {base_url}"
        )

    act_urls: list[str] = []
    seen_acts: set[str] = set()
    seen_pages: set[str] = {base_url}
    pending_pages: list[str] = []

    def _collect_from_page(page_parser: _CatalogueHTMLParser, page_url: str) -> None:
        for href in page_parser.act_links:
            full = urllib.parse.urljoin(page_url, href)
            if _is_bill(url=full):
                continue
            if full not in seen_acts:
                seen_acts.add(full)
                act_urls.append(full)
        for nxt_href in page_parser.next_links:
            nxt_url = urllib.parse.urljoin(page_url, nxt_href)
            if nxt_url not in seen_pages and nxt_url not in pending_pages:
                pending_pages.append(nxt_url)

    _collect_from_page(cat, base_url)

    while pending_pages:
        nxt_url = pending_pages.pop(0)
        seen_pages.add(nxt_url)
        page_bytes = _fetch_bytes(nxt_url)
        page_text = page_bytes.decode("utf-8", errors="replace")
        _validate_html_completeness(page_text, allow_partial=False)
        nxt_cat = _CatalogueHTMLParser()
        nxt_cat.feed(page_text)
        nxt_cat.close()
        if not nxt_cat.has_search_results:
            raise IncompleteInventoryError(f"Catalogue page missing search-results container: {nxt_url}")
        if not nxt_cat.act_links:
            raise IncompleteInventoryError(f"Catalogue continuation without result rows: {nxt_url}")
        _collect_from_page(nxt_cat, nxt_url)

    return _fetch_catalogue_acts(act_urls, manifest)


def _fetch_live_inventory(entries: Iterable[catalogue.Entry], manifest: dict[str, Any]) -> InventoryResult:
    query = manifest.get("index_count_query", {})
    hydrate = set(manifest.get("core_set", [])) | set(query.get("full_text_ids", []))
    act_urls = []
    metadata = []
    inventory_count = 0
    retrieved = now_iso_utc()
    for entry in entries:
        inventory_count += 1
        doc_type, number, signed = _metadata_from_heading(entry.title) or _extract_slug_metadata(entry.url)
        urn = f"urn:jl:{SOURCE_ID}:{doc_type}:{signed};{number}" if doc_type and number and signed else None
        if query.get("fetch_all_acts") or urn in hydrate or not urn:
            act_urls.append(entry.url)
            continue
        metadata.append({
            "id": urn, "source_id": SOURCE_ID, "jurisdiction": JURISDICTION,
            "doc_type": doc_type, "number": number, "date": signed,
            "title": entry.title, "text": entry.title, "articles": [],
            "availability": "metadata_only", "consolidated": False, "status": "unknown",
            "licence": manifest["licence_note"], "source_url": entry.url,
            "fetched_at": retrieved, "schema_version": SCHEMA_VERSION,
            "capture": {"sha256": entry.digest, "role": "inventory", "media_type": "text/html", "retrieved_at": retrieved},
        })
    full = _fetch_catalogue_acts(act_urls, manifest)
    metadata.extend(full.documents)
    return InventoryResult(inventory_count, metadata, full.failures, index_count=inventory_count)


def _fetch_catalogue_acts(act_urls: Iterable[str], manifest: dict[str, Any]) -> InventoryResult:
    documents: list[dict[str, Any]] = []
    failures: list[FailedRecord] = []

    for act_url in act_urls:
        try:
            act_bytes = _fetch_bytes(act_url)
            consolidated = catalogue.consolidated_url(act_url, act_bytes)
            if consolidated:
                act_url = consolidated
                act_bytes = _fetch_bytes(act_url)
            doc = _parse_html_document(
                act_bytes,
                manifest,
                source_url=act_url,
                allow_partial=False,
            )
            if doc is not None:
                documents.append(doc)
        except Exception as exc:  # noqa: BLE001 — per-act fetch/parse failure belongs in failures bucket
            failures.append(
                FailedRecord(
                    id=_infer_urn_from_url(act_url),
                    error=str(exc),
                    source_url=act_url,
                )
            )

    return InventoryResult(
        inventory_count=len(documents) + len(failures),
        documents=documents,
        failures=failures,
    )


def _resolve_local_path(raw_str: str) -> Path:
    candidate = Path(raw_str)
    if candidate.exists():
        return candidate
    repo_candidate = REPO_ROOT / raw_str
    if repo_candidate.exists():
        return repo_candidate
    return candidate


def _parse_path_inventory(path: Path, manifest: dict[str, Any]) -> InventoryResult:
    if not path.exists():
        raise FileNotFoundError(f"sp_municipal raw input path not found: {path}")

    if path.is_dir():
        docs: list[dict[str, Any]] = []
        failures: list[FailedRecord] = []
        detail_by_id: dict[str, dict[str, Any]] = {}
        cons_by_id: dict[str, dict[str, Any]] = {}
        other_docs: list[dict[str, Any]] = []

        for child in sorted(path.iterdir()):
            if not child.is_file() or child.suffix.lower() not in {".html", ".htm", ".json"}:
                continue
            sub = _parse_path_inventory(child, manifest)
            failures.extend(sub.failures)
            for d in sub.documents:
                if d.get("availability") == "metadata_only":
                    detail_by_id[d["id"]] = d
                elif d.get("consolidated"):
                    cons_by_id[d["id"]] = d
                else:
                    other_docs.append(d)

        for doc_id, cdoc in cons_by_id.items():
            if doc_id in detail_by_id:
                docs.append(_merge_detail_into_consolidated(cdoc, detail_by_id.pop(doc_id)))
            else:
                docs.append(cdoc)
        docs.extend(detail_by_id.values())
        docs.extend(other_docs)
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    raw_bytes = path.read_bytes()
    if path.suffix.lower() == ".json":
        try:
            payload = json.loads(raw_bytes.decode("utf-8"))
        except json.JSONDecodeError as exc:
            raise IncompleteInventoryError(f"Corrupt/truncated JSON in {path}: {exc}") from exc
        return _parse_json_payload(payload, manifest, raw_bytes=raw_bytes)

    if path.suffix.lower() in {".html", ".htm"}:
        html_text = raw_bytes.decode("utf-8", errors="replace")
        cat_res = _parse_catalogue_url_or_html(
            raw_bytes,
            str(manifest.get("text_source") or manifest.get("url") or DEFAULT_BASE_URL),
            manifest,
        )
        if cat_res is not None:
            return cat_res
        src_url = _canonical_source_url(path, html_text, manifest)
        doc = _parse_html_document(
            raw_bytes,
            manifest,
            source_url=src_url,
            allow_partial=False,
        )
        docs = [doc] if doc is not None else []
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    raise ValueError(f"Unsupported file format for sp_municipal parser: {path}")


def parse_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> InventoryResult:
    """Parse SP municipal catalogue or act capture returning InventoryResult."""
    if raw_input is None:
        url = str(manifest.get("url") or "").strip()
        if not url:
            raise ValueError("sp_municipal manifest missing 'url'")
        raw_input = url

    if isinstance(raw_input, Path):
        return _parse_path_inventory(raw_input, manifest)

    if isinstance(raw_input, bytes):
        text = raw_input.decode("utf-8", errors="replace")
        stripped = text.lstrip()
        if not stripped:
            raise IncompleteInventoryError("Empty bytes input")
        if stripped.startswith(("{", "[")):
            try:
                payload = json.loads(text)
            except json.JSONDecodeError as exc:
                raise IncompleteInventoryError(f"Corrupt/truncated JSON: {exc}") from exc
            return _parse_json_payload(payload, manifest, raw_bytes=raw_input)
        cat_res = _parse_catalogue_url_or_html(
            raw_input,
            str(manifest.get("url") or DEFAULT_BASE_URL),
            manifest,
        )
        if cat_res is not None:
            return cat_res
        doc = _parse_html_document(
            raw_input,
            manifest,
            source_url=str(manifest.get("url") or DEFAULT_BASE_URL),
            allow_partial=False,
        )
        docs = [doc] if doc is not None else []
        return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

    if isinstance(raw_input, dict):
        return _parse_json_payload(raw_input, manifest)

    if isinstance(raw_input, str):
        stripped = raw_input.lstrip()
        if not stripped:
            raise IncompleteInventoryError("Empty string input")
        if stripped.startswith(("{", "[")):
            try:
                payload = json.loads(raw_input)
            except json.JSONDecodeError as exc:
                raise IncompleteInventoryError(f"Corrupt/truncated JSON: {exc}") from exc
            return _parse_json_payload(payload, manifest, raw_bytes=raw_input.encode("utf-8"))
        if "<" in stripped and (
            stripped.lower().startswith(("<!doctype", "<!--", "<html", "<head", "<body", "<div", "<p"))
            or "</html>" in stripped.lower()
        ):
            raw_bytes = raw_input.encode("utf-8")
            cat_res = _parse_catalogue_url_or_html(
                raw_bytes,
                str(manifest.get("url") or DEFAULT_BASE_URL),
                manifest,
            )
            if cat_res is not None:
                return cat_res
            doc = _parse_html_document(
                raw_bytes,
                manifest,
                source_url=str(manifest.get("url") or DEFAULT_BASE_URL),
                allow_partial=False,
            )
            docs = [doc] if doc is not None else []
            return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

        if raw_input == DEFAULT_BASE_URL + "/busca":
            end = date.fromisoformat(now_iso_utc()[:10])
            entries = catalogue.entries(raw_input, date.min, end, _fetch_bytes)
            return _fetch_live_inventory(entries, manifest)

        if raw_input.startswith(("http://", "https://")):
            raw_bytes = _fetch_bytes(raw_input)
            cat_res = _parse_catalogue_url_or_html(raw_bytes, raw_input, manifest)
            if cat_res is not None:
                return cat_res
            text = raw_bytes.decode("utf-8", errors="replace")
            if text.lstrip().startswith(("{", "[")):
                try:
                    payload = json.loads(text)
                except json.JSONDecodeError as exc:
                    raise IncompleteInventoryError(f"Corrupt JSON from {raw_input}: {exc}") from exc
                return _parse_json_payload(payload, manifest, raw_bytes=raw_bytes)
            doc = _parse_html_document(
                raw_bytes,
                manifest,
                source_url=raw_input,
                allow_partial=False,
            )
            docs = [doc] if doc is not None else []
            return InventoryResult(inventory_count=len(docs), documents=docs, failures=[])

        if raw_input.startswith("file:///"):
            return _parse_path_inventory(Path(raw_input[len("file://") :]), manifest)
        if raw_input.startswith(("file://", "fixture://")):
            rel = raw_input.split("://", 1)[1]
            return _parse_path_inventory(_resolve_local_path(rel), manifest)

        path = _resolve_local_path(raw_input)
        return _parse_path_inventory(path, manifest)

    if isinstance(raw_input, Iterable):
        docs: list[dict[str, Any]] = []
        failures: list[FailedRecord] = []
        for item in raw_input:
            sub = parse_inventory(item, manifest)
            docs.extend(sub.documents)
            failures.extend(sub.failures)
        return InventoryResult(
            inventory_count=len(docs) + len(failures),
            documents=docs,
            failures=failures,
        )

    raise TypeError(f"Unsupported raw_input type for sp_municipal parser: {type(raw_input)!r}")


def parse(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> Iterable[dict[str, Any]]:
    """Parse SP municipal enacted norms from captures, files, or catalogue URLs."""
    result = parse_inventory(raw_input, manifest)
    yield from result.documents


def count_inventory(
    raw_input: Path | str | bytes | Iterable[Any] | None,
    manifest: dict[str, Any],
) -> int | None:
    """Return inventory count for the resolved raw input."""
    result = parse_inventory(raw_input, manifest)
    return result.inventory_count


def count_index(manifest: dict[str, Any]) -> int | None:
    """Return index count from catalogue endpoint if available, otherwise None."""
    query = manifest.get("index_count_query")
    if isinstance(query, dict):
        for key in ("expected_count", "index_count", "count", "total"):
            val = query.get(key)
            if isinstance(val, int) and not isinstance(val, bool) and val > 0:
                return val
    return None


def _normalize_article_query(article_num: str) -> str:
    s = _clean_text(str(article_num))
    s = re.sub(r"^(?:Art(?:igo|\.)?\s*)", "", s, flags=re.IGNORECASE).strip()
    if "," in s:
        left, right = s.split(",", 1)
        left_norm = _normalize_article_query(left)
        right_clean = re.sub(r"^(?:inciso\s+)", "", right.strip(), flags=re.IGNORECASE)
        right_clean = right_clean.rstrip(".ºo°").strip().upper()
        return f"{left_norm}, {right_clean}" if right_clean else left_norm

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
    """Resolve an article or caput inciso's text, status, history, and evidence as of YYYY-MM-DD."""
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
    if as_of < str(first_ver.get("effective_from", "")):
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
