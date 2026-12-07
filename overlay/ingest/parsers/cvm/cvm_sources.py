from __future__ import annotations

import hashlib
import html as html_lib
import http.client
import io
import os
import re
import tempfile
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET
import zipfile
from datetime import date
from html.parser import HTMLParser
from pathlib import Path
from typing import Any

from overlay.ingest.core.runner import IncompleteInventoryError
from overlay.ingest.core.store import now_iso_utc

CVM_BASE_URL = "https://conteudo.cvm.gov.br/legislacao/"
CVM_DEFAULT_CATEGORIES = (
    "https://conteudo.cvm.gov.br/legislacao/resolucoes.html",
    "https://conteudo.cvm.gov.br/legislacao/instrucoes.html",
    "https://conteudo.cvm.gov.br/legislacao/deliberacoes.html",
)

DATE_RE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")
SYNTHETIC_URN_RE = re.compile(
    r"^urn:jl:[a-z0-9_]+:[a-z0-9._-]+:[0-9]{4}-[0-9]{2}-[0-9]{2};[a-zA-Z0-9._-]+$"
)

_MONTHS_PT: dict[str, int] = {
    "janeiro": 1,
    "fevereiro": 2,
    "março": 3,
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

_MONTHS_EN: dict[str, int] = {
    "jan": 1,
    "feb": 2,
    "mar": 3,
    "apr": 4,
    "may": 5,
    "jun": 6,
    "jul": 7,
    "aug": 8,
    "sep": 9,
    "oct": 10,
    "nov": 11,
    "dec": 12,
}

_ART_START_RE = re.compile(
    r"^(?i:Art(?:igo)?)\.?\s*"
    r"(?P<num>(?:[lL](?=\d)|\d)(?:\d{0,2}(?:\.\d{3})+|\d*))"
    r"(?P<ord>[ºo°])?"
    r"(?P<suffix>(?:-[A-Za-z]+)*)"
    r"(?P<rest>.*)$"
)

_HEADING_RE = re.compile(
    r"^(LIVRO|T[ÍI]TULO|CAP[ÍI]TULO|SE[ÇC][ÃA]O|SUBSE[ÇC][ÃA]O|PARTE|PRE[ÂA]MBULO|"
    r"ANEXO|SUPLEMENTO|"
    r"DISPOSI[ÇC][ÕO]ES\s+(?:GERAIS|FINAIS|TRANSIT[ÓO]RIAS|PRELIMINARES)|ATO\s+DAS\s+DISPOSI[ÇC][ÕO]ES)\b",
    re.IGNORECASE,
)

_ANEXO_HEADING_RE = re.compile(
    r"^ANEXO(?:\s+NORMATIVO)?\s+(?:[IVXLCDM]+|[A-Z]|ÚNICO|UNICO)(?:-[A-Z0-9]+)?(?:\s*[-–—].*|\s*)$"
)
_SUPLEMENTO_HEADING_RE = re.compile(
    r"^SUPLEMENTO\s+[A-Z0-9]+(?:\s*[-–—].*|\s*)$"
)
_TOC_TRAILING_PAGE_RE = re.compile(r"[A-Za-zÀ-ÿ\)\]]\d{1,4}$")
_RUNNING_HEADER_RE = re.compile(
    r"^(?:TEXTO\s+INTEGRAL\s+D[AO]\s+)?(?:RESOLU[ÇC][ÃA]O|INSTRU[ÇC][ÃA]O|DELIBERA[ÇC][ÃA]O)\s+CVM\s+N[º°o]?\s*\d+",
    re.IGNORECASE,
)

_BLOCK_TAGS = frozenset({"p", "div", "dir", "li", "h1", "h2", "h3", "h4", "h5", "h6", "tr"})
_SKIP_TAGS = frozenset({"script", "style", "noscript", "strike", "del", "s", "nav", "header", "footer"})

_DOC_TYPE_PATTERNS: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"\bResolu[çc][ãa]o\s+CVM\b", re.IGNORECASE), "resolucao"),
    (re.compile(r"\bInstru[çc][ãa]o\s+CVM\b", re.IGNORECASE), "instrucao"),
    (re.compile(r"\bDelibera[çc][ãa]o\s+CVM\b", re.IGNORECASE), "deliberacao"),
    (re.compile(r"\bParecer\s+de\s+Orienta[çc][ãa]o(?:\s+CVM)?\b", re.IGNORECASE), "parecer_orientacao"),
    (re.compile(r"\bOf[íi]cio[- ]Circular\b", re.IGNORECASE), "oficio_circular"),
    (re.compile(r"\bAto\s+Declarat[óo]rio\b", re.IGNORECASE), "ato_declaratorio"),
    (re.compile(r"\bPortaria\s+CVM\b", re.IGNORECASE), "portaria"),
    (re.compile(r"\bNota\s+Explicativa\b", re.IGNORECASE), "nota_explicativa"),
]

_URL_SLUG_TYPE_PATTERNS: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r"(?:^|/)(?:resolucoes/)?resol0*([0-9]+[a-zA-Z]?)(?:consolid)?\.", re.IGNORECASE), "resolucao"),
    (re.compile(r"(?:^|/)(?:instrucoes/)?inst0*([0-9]+[a-zA-Z]?)(?:consolid)?\.", re.IGNORECASE), "instrucao"),
    (re.compile(r"(?:^|/)(?:deliberacoes/)?delib?0*([0-9]+[a-zA-Z]?)(?:consolid)?\.", re.IGNORECASE), "deliberacao"),
    (re.compile(r"(?:^|/)(?:pareceres/)?parec0*([0-9]+[a-zA-Z]?)(?:consolid)?\.", re.IGNORECASE), "parecer_orientacao"),
    (re.compile(r"(?:^|/)(?:portarias/)?port0*([0-9]+[a-zA-Z]?)(?:consolid)?\.", re.IGNORECASE), "portaria"),
]

_PORTUGUESE_DATE_RE = re.compile(
    r"\bde\s+(\d{1,2})\s*[ºo°]?\s+de\s+"
    r"(janeiro|fevereiro|mar[çc]o|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro)"
    r"\s+de\s+(\d{4})\b",
    re.IGNORECASE,
)
_CTIME_DATE_RE = re.compile(
    r"\b(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun)\s+"
    r"(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\s+"
    r"(\d{1,2})\s+\d{2}:\d{2}:\d{2}\s+[A-Z]{2,5}\s+(\d{4})\b"
)
_DOU_DATE_RE = re.compile(
    r"Publicad[oa]\s+no\s+DOU\s+de\s+(\d{2})[./](\d{2})[./](\d{2,4})",
    re.IGNORECASE,
)


def resolve_cache_dir(cache_dir: Path | None = None) -> Path | None:
    """Return explicit JL_CACHE_DIR/cvm if configured, avoiding writes outside temp/explicit dirs."""
    if cache_dir is not None:
        return Path(cache_dir) / "cvm"
    env_dir = os.environ.get("JL_CACHE_DIR", "").strip()
    if env_dir:
        return Path(env_dir) / "cvm"
    return None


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


def is_complete_html(text: str) -> bool:
    return bool(text.strip()) and bool(re.search(r"</(?:html|body)\s*>", text, re.IGNORECASE))


def is_complete_pdf(data: bytes) -> bool:
    if not data.lstrip().startswith(b"%PDF-"):
        return False
    return b"%%EOF" in data[-2048:]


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
            if exc.code in {400, 401, 403, 404, 410}:
                raise
        except (http.client.IncompleteRead, OSError, urllib.error.URLError) as exc:
            last_err = exc
        if attempt + 1 < retries:
            time.sleep(0.3 * (attempt + 1))
    assert last_err is not None
    raise last_err


def fetch_binary_cached(url: str, *, cache_dir: Path | None = None) -> bytes:
    cdir = resolve_cache_dir(cache_dir)
    ext = Path(urllib.parse.urlparse(url).path).suffix.lower() or ".bin"

    def complete(data: bytes) -> bool:
        if ext == ".pdf":
            return is_complete_pdf(data)
        if ext == ".docx":
            return zipfile.is_zipfile(io.BytesIO(data))
        if ext in {".htm", ".html"}:
            return is_complete_html(data.decode("utf-8", errors="replace"))
        return bool(data)

    cache_file = None
    if cdir is not None:
        key = hashlib.sha256(url.encode("utf-8")).hexdigest()[:24]
        cache_file = cdir / f"cvm_{key}{ext}"
        if cache_file.is_file() and time.time() - cache_file.stat().st_mtime < 86400:
            cached = cache_file.read_bytes()
            if complete(cached):
                return cached
    data = fetch_bytes_with_retry(url)
    if not complete(data):
        raise IncompleteInventoryError(f"Incomplete CVM capture at {url}")
    if cache_file is not None:
        _atomic_write_bytes(cache_file, data)
    return data


class _CVMHtmlParser(HTMLParser):
    """Extract clean paragraphs, title, h2 headings, metadata paragraphs, and links from CVM HTML."""

    def __init__(self, *, act_content: bool = False) -> None:
        super().__init__(convert_charrefs=True)
        self._act_content = act_content
        self._section_depth = 0
        self._past_act_body = False
        self.paragraphs: list[str] = []
        self.meta_paragraphs: list[str] = []
        self.titles: list[str] = []
        self.h2s: list[str] = []
        self.links: list[tuple[str, str, dict[str, str]]] = []

        self._buf: list[str] = []
        self._skip_stack: list[str] = []
        self._in_title = False
        self._title_buf: list[str] = []
        self._in_h2 = False
        self._h2_buf: list[str] = []
        self._in_a = False
        self._a_href: str | None = None
        self._a_attrs: dict[str, str] = {}
        self._a_buf: list[str] = []
        self._in_p = False
        self._p_buf: list[str] = []
        self._in_td = False
        self._td_buf: list[str] = []
        self._cur_block_tag: str | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        t = tag.lower()
        attr_map = {k.lower(): (v or "") for k, v in attrs}

        if self._past_act_body:
            return
        if t == "section" and self._act_content:
            if self._section_depth:
                self._section_depth += 1
            elif "contentArticle" in attr_map.get("class", "").split():
                self._flush()
                self.paragraphs.clear()
                self.meta_paragraphs.clear()
                self.links.clear()
                self._section_depth = 1

        if t == "title":
            self._in_title = True
            self._title_buf.clear()

        if t in _SKIP_TAGS:
            self._skip_stack.append(t)
            return
        if self._skip_stack:
            return

        if t == "h2":
            self._in_h2 = True
            self._h2_buf.clear()
        if t == "p":
            self._in_p = True
            self._p_buf.clear()
        if t in {"td", "th"}:
            self._in_td = True
            self._td_buf.clear()
        if t == "a" and "href" in attr_map:
            self._in_a = True
            self._a_href = attr_map["href"]
            self._a_attrs = attr_map
            self._a_buf.clear()

        if t in _BLOCK_TAGS:
            self._flush()
            self._cur_block_tag = t
        elif t == "br":
            self._buf.append(" ")
            if self._in_p:
                self._p_buf.append(" ")
            if self._in_td:
                self._td_buf.append(" ")

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()
        if self._past_act_body:
            return
        if t == "section" and self._section_depth:
            self._section_depth -= 1
            if self._section_depth == 0:
                self._flush()
                self._past_act_body = True
                return
        if t == "title" and self._in_title:
            self._in_title = False
            title_txt = re.sub(r"\s+", " ", html_lib.unescape("".join(self._title_buf))).strip()
            if title_txt:
                self.titles.append(title_txt)
            self._title_buf.clear()

        if self._skip_stack:
            if self._skip_stack[-1] == t:
                self._skip_stack.pop()
            elif t in self._skip_stack:
                idx = len(self._skip_stack) - 1 - self._skip_stack[::-1].index(t)
                del self._skip_stack[idx:]
            return

        if t == "h2" and self._in_h2:
            self._in_h2 = False
            h2_txt = re.sub(r"\s+", " ", html_lib.unescape("".join(self._h2_buf))).strip()
            if h2_txt:
                self.h2s.append(h2_txt)
            self._h2_buf.clear()

        if t == "p" and self._in_p:
            self._in_p = False
            p_txt = re.sub(r"\s+", " ", html_lib.unescape("".join(self._p_buf))).strip()
            if p_txt:
                self.meta_paragraphs.append(p_txt)
            self._p_buf.clear()

        if t in {"td", "th"} and self._in_td:
            self._in_td = False
            td_txt = re.sub(r"\s+", " ", html_lib.unescape("".join(self._td_buf))).strip()
            if td_txt:
                self.meta_paragraphs.append(td_txt)
            self._td_buf.clear()
            self._buf.append(" ")

        if t == "a" and self._in_a:
            self._in_a = False
            a_txt = re.sub(r"\s+", " ", html_lib.unescape("".join(self._a_buf))).strip()
            if self._a_href is not None:
                self.links.append((self._a_href, a_txt, self._a_attrs))
            self._a_href = None
            self._a_attrs = {}
            self._a_buf.clear()

        if t in _BLOCK_TAGS:
            self._flush()

    def handle_data(self, data: str) -> None:
        if self._past_act_body:
            return
        if self._in_title:
            self._title_buf.append(data)
        if self._skip_stack:
            return
        self._buf.append(data)
        if self._in_h2:
            self._h2_buf.append(data)
        if self._in_p:
            self._p_buf.append(data)
        if self._in_td:
            self._td_buf.append(data)
        if self._in_a:
            self._a_buf.append(data)

    def _flush(self) -> None:
        block_tag = self._cur_block_tag
        self._cur_block_tag = None
        if not self._buf:
            return
        text = html_lib.unescape("".join(self._buf))
        text = re.sub(r"\s+", " ", text).strip()
        self._buf.clear()
        if text:
            self.paragraphs.append(text)
            if block_tag in {"div", "tr"}:
                self.meta_paragraphs.append(text)

    def finish(self) -> None:
        self._flush()


def parse_html_structure(html_text: str, *, act_content: bool = False) -> _CVMHtmlParser:
    parser = _CVMHtmlParser(act_content=act_content)
    parser.feed(html_text)
    parser.close()
    parser.finish()
    return parser


def _strip_accents_upper(text: str) -> str:
    nfkd = unicodedata.normalize("NFKD", text)
    return "".join(ch for ch in nfkd if not unicodedata.combining(ch)).upper()


def _match_article_start(para: str, *, allow_quoted: bool = False) -> str | None:
    """Return normalized article number if paragraph starts an article, else None."""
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
    if raw_num.startswith(("l", "L")):
        raw_num = "1" + raw_num[1:]
    suffix = (m.group("suffix") or "").upper()
    return f"{raw_num}{suffix}"


def _classify_heading(para: str) -> tuple[int, str] | None:
    if len(para) > 220 or not _HEADING_RE.match(para):
        return None
    # Never classify TOC entries with trailing page numbers (e.g., "...FINALIDADE4") as headings
    if _TOC_TRAILING_PAGE_RE.search(para):
        return None

    upper = _strip_accents_upper(para)
    if upper.startswith("ANEXO"):
        # Avoid classifying prose mentions ("Anexo III à presente Instrução...", "Anexo acrescentado pela...")
        if not para.startswith("ANEXO"):
            return None
        if not _ANEXO_HEADING_RE.match(para.strip()):
            return None
        if re.search(
            r"\b(?:inclu[íi]d[ao]|acrescentad[ao]|alterad[ao]|com\s+reda[çc][ãa]o|à\s+presente)\b",
            para,
            re.IGNORECASE,
        ):
            return None
        return (1, "ANEXO")
    if upper.startswith("SUPLEMENTO"):
        if not para.startswith("SUPLEMENTO") or not _SUPLEMENTO_HEADING_RE.match(para.strip()):
            return None
        return (1, "SUPLEMENTO")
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


def _looks_like_cvm_noise(para: str, *, seen_first_article: bool) -> bool:
    s = para.strip()
    if not s:
        return True
    if seen_first_article:
        if re.fullmatch(r"\d{1,4}", s):
            return True
        if _RUNNING_HEADER_RE.match(s) and len(s) < 120:
            return True
    lower = s.lower()
    if lower.startswith(
        (
            "voltar ao topo",
            "este texto não substitui",
            "este texto nao substitui",
        )
    ):
        return True
    return False


def _extract_articles_from_paragraphs(
    paragraphs: list[str],
    *,
    allow_quoted: bool = False,
) -> tuple[str, list[dict[str, Any]]]:
    articles: list[dict[str, Any]] = []
    heading_stack: list[tuple[int, str, str]] = []
    current_art: dict[str, Any] | None = None
    body_paragraphs: list[str] = []
    seen_first_article = False
    in_toc = False

    for raw_para in paragraphs:
        para = re.sub(r"\s+", " ", raw_para).strip()
        if not para:
            continue

        if not seen_first_article:
            if re.match(r"^SUM[ÁA]RIO\d*$", para, re.IGNORECASE):
                in_toc = True
                heading_stack.clear()
                continue
            if _TOC_TRAILING_PAGE_RE.search(para):
                in_toc = True
                continue
            if in_toc:
                # Preamble or actual body heading without trailing page number ends TOC
                if re.search(
                    r"\btorna\s+p[úu]blico\s+que\b|\bresolveu\s+baixar\b|\bAPROVOU\s+a\s+seguinte\b",
                    para,
                    re.IGNORECASE,
                ):
                    in_toc = False
                    heading_stack.clear()
                    continue
                if _match_article_start(para, allow_quoted=allow_quoted) is not None:
                    in_toc = False
                elif _classify_heading(para) is not None:
                    in_toc = False
                    heading_stack.clear()
                else:
                    continue

        art_num = _match_article_start(para, allow_quoted=allow_quoted)
        if art_num is not None:
            seen_first_article = True
            if current_art is not None:
                articles.append(current_art)
            current_art = {
                "number": art_num,
                "text": para,
                "history": "unavailable",
            }
            if heading_stack:
                current_art["title_path"] = " > ".join(t for _, _, t in heading_stack)
            body_paragraphs.append(para)
            continue

        heading_info = _classify_heading(para)
        if heading_info is not None:
            rank, kind = heading_info
            if rank >= 1:
                heading_stack = [item for item in heading_stack if item[1] != "PREAMBULO"]
            if kind in {"PARTE", "LIVRO"}:
                existing_idx = next(
                    (idx for idx, (_, existing_kind, _) in enumerate(heading_stack) if existing_kind == kind),
                    None,
                )
                if existing_idx is not None:
                    del heading_stack[existing_idx:]
                else:
                    while heading_stack and heading_stack[-1][0] > rank:
                        heading_stack.pop()
            else:
                while heading_stack and heading_stack[-1][0] >= rank:
                    heading_stack.pop()
            heading_stack.append((rank, kind, para))
            if seen_first_article:
                body_paragraphs.append(para)
            continue

        if current_art is not None:
            if _looks_like_cvm_noise(para, seen_first_article=seen_first_article):
                continue
            current_art["text"] = f"{current_art['text']}\n{para}"
            body_paragraphs.append(para)
        elif seen_first_article:
            body_paragraphs.append(para)

    if current_art is not None:
        articles.append(current_art)

    full_text = "\n\n".join(body_paragraphs).strip()
    return full_text, articles


def extract_articles_from_text(text: str) -> tuple[str, list[dict[str, Any]]]:
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    full_text, articles = _extract_articles_from_paragraphs(lines, allow_quoted=False)
    if not articles:
        q_full, q_articles = _extract_articles_from_paragraphs(lines, allow_quoted=True)
        if q_articles:
            return q_full, q_articles
    return full_text, articles


def extract_articles_from_html(html_text: str) -> tuple[str, list[dict[str, Any]], _CVMHtmlParser]:
    parsed = parse_html_structure(html_text, act_content=True)
    # A quoted provision on a detail page may belong to a different act.
    full_text, articles = _extract_articles_from_paragraphs(parsed.paragraphs, allow_quoted=False)
    return full_text, articles, parsed


def extract_text_from_docx_bytes(data: bytes) -> str:
    """Extract paragraphs from a .docx archive using stdlib zipfile + ElementTree, skipping <w:del> and strikeout."""
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as zf:
            xml_bytes = zf.read("word/document.xml")
            note_parts = {
                kind: zf.read(f"word/{kind}s.xml")
                for kind in ("footnote", "endnote")
                if f"word/{kind}s.xml" in zf.namelist()
            }
    except (zipfile.BadZipFile, KeyError, OSError) as exc:
        raise IncompleteInventoryError(f"Invalid CVM DOCX payload: {exc}") from exc

    try:
        root = ET.fromstring(xml_bytes)
        word = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
        notes = {
            (kind, node.get(word + "id")): node
            for kind, raw in note_parts.items()
            for node in ET.fromstring(raw).findall(word + kind)
        }
    except ET.ParseError as exc:
        raise IncompleteInventoryError(f"Malformed word/document.xml in CVM DOCX: {exc}") from exc

    def _local(tag: str) -> str:
        return tag.rsplit("}", 1)[-1] if "}" in tag else tag

    def _is_strike_run(r_elem: ET.Element) -> bool:
        for child in r_elem:
            if _local(child.tag) == "rPr":
                for prop in child:
                    pname = _local(prop.tag)
                    if pname in {"strike", "dstrike"}:
                        val = next(
                            (v for k, v in prop.attrib.items() if _local(k) == "val"),
                            "true",
                        )
                        if str(val).lower() not in {"0", "false", "off"}:
                            return True
        return False

    active_notes = set()

    def _collect_text(elem: ET.Element, parts: list[str]) -> None:
        lname = _local(elem.tag)
        if lname in {"del", "delText", "moveFrom"}:
            return
        if lname == "r" and _is_strike_run(elem):
            return
        if elem.tag in {word + "footnoteReference", word + "endnoteReference"}:
            kind = lname.removesuffix("Reference")
            identifier = elem.get(word + "id")
            key = (kind, identifier)
            if key not in notes or key in active_notes:
                raise IncompleteInventoryError(f"Unresolved CVM DOCX {kind} reference {identifier}")
            active_notes.add(key)
            content = []
            _collect_text(notes[key], content)
            active_notes.remove(key)
            label = "nota de rodapé" if kind == "footnote" else "nota de fim"
            parts.append(f" [{label} {identifier}: {' '.join(''.join(content).split())}] ")
            return
        if lname == "t" and elem.text:
            parts.append(elem.text)
            return
        if lname == "tab":
            parts.append(" ")
            return
        if lname == "br":
            parts.append("\n")
            return
        for child in elem:
            _collect_text(child, parts)
        if lname == "p" and active_notes:
            parts.append(" ")

    paragraphs: list[str] = []
    for elem in root.iter():
        if _local(elem.tag) == "p":
            parts: list[str] = []
            _collect_text(elem, parts)
            para = re.sub(r"[ \t]+", " ", "".join(parts)).strip()
            if para:
                paragraphs.append(para)

    return "\n".join(paragraphs)


def extract_text_from_pdf_bytes(data: bytes) -> str:
    from pypdf import PdfReader
    from pypdf.errors import PyPdfError

    try:
        reader = PdfReader(io.BytesIO(data))
        return "\n".join(page.extract_text() for page in reader.pages)
    except (PyPdfError, ValueError, OSError, KeyError):
        # Some official attachments are unreadable. Their wrapper still
        # supplies the metadata and alternative formats may supply articles.
        return ""


def _normalize_number(num_str: str) -> str:
    cleaned = num_str.strip().replace(".", "")
    m = re.fullmatch(r"0*(\d+)([A-Za-z-]*)", cleaned)
    if m:
        return f"{int(m.group(1))}{m.group(2).upper()}"
    return cleaned


def _parse_pt_date(text: str) -> str | None:
    m = _PORTUGUESE_DATE_RE.search(text)
    if not m:
        return None
    day = int(m.group(1))
    month_key = m.group(2).lower()
    month = _MONTHS_PT.get(month_key)
    year = int(m.group(3))
    if not month:
        return None
    try:
        return date(year, month, day).isoformat()
    except ValueError:
        return None


def _parse_ctime_date(text: str) -> str | None:
    m = _CTIME_DATE_RE.search(text)
    if not m:
        return None
    month = _MONTHS_EN.get(m.group(1).lower())
    day = int(m.group(2))
    year = int(m.group(3))
    if not month:
        return None
    try:
        return date(year, month, day).isoformat()
    except ValueError:
        return None


def extract_publication_date(*texts: str) -> str | None:
    for text in texts:
        if not text:
            continue
        m = _DOU_DATE_RE.search(text)
        if m:
            day = int(m.group(1))
            month = int(m.group(2))
            year_raw = m.group(3)
            year = int(year_raw)
            if len(year_raw) == 2:
                year = 2000 + year if year <= 49 else 1900 + year
            try:
                return date(year, month, day).isoformat()
            except ValueError:
                continue
    return None


def _derive_from_core_set(
    doc_type: str | None,
    number: str | None,
    manifest: dict[str, Any],
) -> tuple[str | None, str | None]:
    if not doc_type or not number:
        return None, None
    norm_num = _normalize_number(number)
    for urn in manifest.get("core_set") or []:
        parts = str(urn).split(":")
        if len(parts) != 5 or parts[0] != "urn" or parts[1] != "jl" or parts[2] != "cvm":
            continue
        u_type = parts[3]
        rest = parts[4]
        if ";" not in rest:
            continue
        u_date, u_num = rest.split(";", 1)
        if u_type == doc_type and _normalize_number(u_num) == norm_num and DATE_RE.fullmatch(u_date):
            return str(urn), u_date
    return None, None


def extract_identity_metadata(
    *,
    synthetic_id: str | None = None,
    url: str | None = None,
    title_candidates: list[str] | None = None,
    text: str = "",
    html_paragraphs: list[str] | None = None,
    manifest: dict[str, Any] | None = None,
) -> tuple[str, str, str, str, str]:
    """Return (synthetic_urn, doc_type, number, date_iso, title)."""
    manifest = manifest or {}
    titles = [t.strip() for t in (title_candidates or []) if t and t.strip()]

    # 1. If explicit valid synthetic_id provided, parse canonical fields from it
    if synthetic_id and SYNTHETIC_URN_RE.fullmatch(synthetic_id):
        parts = synthetic_id.split(":")
        doc_type = parts[3]
        act_date, number = parts[4].split(";", 1)
        title = titles[0] if titles else f"{doc_type.replace('_', ' ').title()} CVM {number}"
        return synthetic_id, doc_type, number, act_date, title

    # 2. Extract doc_type and number from title/text/url
    doc_type: str | None = None
    number: str | None = None

    search_pool = titles + [text[:1200]] + (html_paragraphs or [])[:8]
    for candidate in search_pool:
        if not candidate:
            continue
        for pat, dtype in _DOC_TYPE_PATTERNS:
            m = pat.search(candidate)
            if m:
                doc_type = dtype
                after = candidate[m.end() :]
                nm = re.match(r"^\s*(?:n[º°o]?\.?\s*)?(\d+(?:\.\d{3})*(?:-[A-Za-z])?)", after, re.IGNORECASE)
                if nm:
                    number = _normalize_number(nm.group(1))
                break
        if doc_type and number:
            break

    if (not doc_type or not number) and url:
        for pat, dtype in _URL_SLUG_TYPE_PATTERNS:
            m = pat.search(url)
            if m:
                doc_type = doc_type or dtype
                number = number or _normalize_number(m.group(1))
                break

    doc_type = doc_type or "norma"
    number = number or "0"

    # A dated heading for this exact instrument is stronger evidence than
    # the portal timestamp. Dates quoted in the ementa often concern other acts.
    act_date = None
    for pattern, kind in _DOC_TYPE_PATTERNS:
        if kind != doc_type:
            continue
        heading = re.search(
            r"^\s*(?:TEXTO INTEGRAL D[AO]\s+)?" + pattern.pattern
            + r"\s*(?:n[º°o]?\.?\s*)?0*" + re.escape(number) + r"\s*,?\s*"
            + _PORTUGUESE_DATE_RE.pattern,
            text[:2500], re.I | re.M,
        )
        if heading:
            act_date = _parse_pt_date(heading.group())
        break
    if not act_date:
        act_date = next(
            (dt for para in html_paragraphs or [] if (dt := _parse_ctime_date(para))),
            None,
        ) or _parse_pt_date(text[:2500])
    if not act_date and titles:
        for t in titles:
            act_date = _parse_pt_date(t)
            if act_date:
                break
    if not act_date and html_paragraphs:
        for p in html_paragraphs[:15]:
            act_date = _parse_ctime_date(p) or _parse_pt_date(p)
            if act_date:
                break
    if not act_date and text:
        act_date = _parse_ctime_date(text[:2500])

    if not act_date:
        _, core_date = _derive_from_core_set(doc_type, number, manifest)
        act_date = core_date

    if not act_date:
        act_date = extract_publication_date(" ".join(html_paragraphs or []), text[:2500])

    if not act_date:
        act_date = "1900-01-01"

    urn = f"urn:jl:cvm:{doc_type}:{act_date};{number}"
    if not SYNTHETIC_URN_RE.fullmatch(urn):
        safe_num = re.sub(r"[^a-zA-Z0-9._-]", "", number) or "0"
        safe_type = re.sub(r"[^a-z0-9._-]", "_", doc_type.lower()) or "norma"
        urn = f"urn:jl:cvm:{safe_type}:{act_date};{safe_num}"

    if titles:
        title = titles[0]
    else:
        first_line = next((ln.strip() for ln in text.splitlines() if ln.strip()), "")
        title = first_line[:200] if first_line else f"{doc_type.replace('_', ' ').title()} CVM {number}"

    return urn, doc_type, number, act_date, title


def classify_document_status(
    *,
    titles: list[str],
    meta_paragraphs: list[str],
    extracted_text: str = "",
) -> str:
    """Classify document-level status (in_force|revoked|unknown) without false-positives on sub-provisions."""
    header_parts = [t for t in titles if t]
    # Take leading header lines from extracted_text only (before articles begin)
    leading_lines: list[str] = []
    for ln in extracted_text.splitlines()[:25]:
        s = ln.strip()
        if not s:
            continue
        if _ART_START_RE.match(s):
            break
        leading_lines.append(s)

    header_blob = " | ".join(header_parts + leading_lines[:3])
    meta_blob = " | ".join(meta_paragraphs)

    # 1. Explicit ambiguity -> unknown
    for target in (header_blob, meta_blob):
        if re.search(
            r"situa[çc][ãa]o\s*:\s*(?:indeterminad[ao]|em\s+revis[ãa]o|desconhecid[ao]|pendente)",
            target,
            re.IGNORECASE,
        ):
            return "unknown"
        if re.search(r"\b(?:situa[çc][ãa]o\s+indeterminada|em\s+revis[ãa]o)\b", target, re.IGNORECASE):
            return "unknown"

    # 2. Document-level revocation in <title>/<h2>/leading title
    if re.search(r"\(\s*revogad[ao]\b(?![^)]*\bparcial)[^)]*\)", header_blob, re.IGNORECASE):
        return "revoked"
    for hdr in header_parts + leading_lines[:5]:
        if re.search(
            r"[-–—]\s*revogad[ao](?:\s+integralmente)?(?:\s+(?:pel[ao]|por|em)\b.*)?\s*$",
            hdr.strip(),
            re.IGNORECASE,
        ):
            return "revoked"
    if re.search(
        r"\b(?:norma|resolu[çc][ãa]o|instru[çc][ãa]o|delibera[çc][ãa]o)\s+revogad[ao]\b",
        header_blob,
        re.IGNORECASE,
    ):
        return "revoked"

    # 3. Document-level revocation in wrapper metadata blocks & leading non-article lines
    for para in [*meta_paragraphs, *leading_lines]:
        p = para.strip()
        if not p:
            continue
        # Ignore article/sub-provision notes ("REVOGADOS o inciso III...", "Art. 2º REVOGADO")
        if _ART_START_RE.match(p):
            continue
        if re.search(r"situa[çc][ãa]o\s*:\s*revogad[ao]\b", p, re.IGNORECASE):
            return "revoked"
        if re.search(r"status\s*:\s*revogad[ao]|status\s*:\s*revoked\b", p, re.IGNORECASE):
            return "revoked"
        if re.search(
            r"\(\s*revogad[ao](?:\s+(?:pel[ao]|por|em|integralmente)\b[^)]*)?\s*\)",
            p,
            re.IGNORECASE,
        ):
            return "revoked"

        clauses = [
            c.strip()
            for c in re.split(r"\s*;\s*|(?<=[a-zA-Z0-9)])\.\s+(?=[A-ZÁÉÍÓÚÂÊÔÃÕÇ])", p)
            if c.strip()
        ]
        for clause in clauses:
            if _ART_START_RE.match(clause):
                continue
            if re.match(r"^\s*revogad[ao]s\b", clause, re.IGNORECASE):
                continue
            if re.match(
                r"^\s*(?:(?:esta\s+)?(?:norma|resolu[çc][ãa]o|instru[çc][ãa]o|delibera[çc][ãa]o)\s+(?:foi\s+)?)?"
                r"revogad[ao](?:\s+integralmente)?(?:\s+(?:pel[ao]|por|em)\b|\s*$)",
                clause,
                re.IGNORECASE,
            ):
                return "revoked"

    if header_parts or meta_paragraphs or leading_lines:
        return "in_force"
    return "unknown"


def _is_consolidated_doc(
    *,
    url: str | None,
    titles: list[str],
    extracted_text: str,
    meta_paragraphs: list[str],
    has_consolidated_url: bool = False,
) -> bool:
    if has_consolidated_url:
        return True
    combined = " ".join([url or "", *titles, extracted_text[:1000], *meta_paragraphs[:10]]).lower()
    return any(
        cue in combined
        for cue in (
            "consolid",
            "com alterações introduzidas",
            "com alteracoes introduzidas",
            "com as alterações",
            "com as alteracoes",
            "texto consolidado",
            "texto integral",
        )
    )


def build_normalized_document(
    *,
    raw_bytes: bytes,
    capture_media_type: str,
    capture_role: str,
    manifest: dict[str, Any],
    source_url: str,
    fetched_at: str | None = None,
    synthetic_id: str | None = None,
    raw_html: str = "",
    extracted_text: str = "",
    has_consolidated_attachment: bool = False,
) -> dict[str, Any]:
    """Build a schema 1.1.0 normalized-document dict from CVM HTML/DOCX/PDF/JSON input."""
    html_parsed = parse_html_structure(raw_html, act_content=True) if raw_html.strip() else None
    titles: list[str] = []
    meta_paragraphs: list[str] = []
    if html_parsed is not None:
        titles.extend(html_parsed.h2s)
        titles.extend(html_parsed.titles)
        meta_paragraphs = html_parsed.meta_paragraphs

    articles: list[dict[str, Any]] = []
    full_text = ""

    if extracted_text.strip():
        full_text, articles = extract_articles_from_text(extracted_text)
    elif html_parsed is not None:
        full_text, articles, _ = extract_articles_from_html(raw_html)

    # Several Deliberações enact decisions in prose or Roman-numbered clauses.
    # Require operative language in the extracted attachment, never a wrapper summary.
    operative_body = re.search(
        r"\b(?:resolveu?|deliberou|delibera|decidiu)"
        r"(?:\s*[:,]\s*\S|\s+(?:que\b|[^\W\d_]+(?:ar|er|ir)\b))",
        extracted_text, re.IGNORECASE,
    )
    signed_body = (
        any(pattern.search(extracted_text[:1800]) for pattern, _ in _DOC_TYPE_PATTERNS)
        and re.search(r"\bassinad[oa](?:\s+eletronicamente)?\s+por\s+\S", extracted_text, re.I)
    )
    if articles or operative_body or signed_body:
        availability = "full_text"
        # An annex can quote articles after the enacting decision. Keep the
        # complete extracted instrument alongside the navigable article list.
        text_val = extracted_text.strip() or full_text
        consolidated = capture_role != "original_text" and _is_consolidated_doc(
            url=source_url,
            titles=titles,
            extracted_text=extracted_text or text_val,
            meta_paragraphs=meta_paragraphs,
            has_consolidated_url=has_consolidated_attachment,
        )
    else:
        availability = "metadata_only"
        consolidated = False
        # Preserve summary/ementa from metadata_only wrappers if available, or "" (runner classifies empty or metadata_only as metadata_only)
        summary_parts = [p for p in meta_paragraphs if not _parse_ctime_date(p)]
        text_val = " ".join(summary_parts[:3]).strip()
        if not text_val and extracted_text.strip():
            text_val = extracted_text.strip()[:2000]

    urn, doc_type, number, act_date, title = extract_identity_metadata(
        synthetic_id=synthetic_id,
        url=source_url,
        title_candidates=titles,
        text=extracted_text or text_val,
        html_paragraphs=(html_parsed.paragraphs if html_parsed else None),
        manifest=manifest,
    )

    pub_date = extract_publication_date(
        " ".join(meta_paragraphs),
        raw_html[:8000] if raw_html else "",
        extracted_text[:2500] if extracted_text else "",
    )

    status = classify_document_status(
        titles=titles,
        meta_paragraphs=meta_paragraphs,
        extracted_text=extracted_text,
    )

    ts = (fetched_at or "").strip() or now_iso_utc()
    capture_sha256 = hashlib.sha256(raw_bytes).hexdigest()

    doc: dict[str, Any] = {
        "id": urn,
        "source_id": str(manifest.get("source_id") or "cvm"),
        "jurisdiction": str(manifest.get("jurisdiction") or "br.federal.cvm"),
        "doc_type": doc_type,
        "number": number,
        "date": act_date,
        "title": title,
        "text": text_val,
        "articles": articles,
        "consolidated": consolidated,
        "status": status,
        "availability": availability,
        "capture": {
            "sha256": capture_sha256,
            "media_type": capture_media_type,
            "role": capture_role,
            "retrieved_at": ts,
        },
        "licence": str(manifest.get("licence_note") or "Public Domain (Lei 9.610/1998 Art. 8o IV)"),
        "source_url": source_url,
        "fetched_at": ts,
        "schema_version": "1.1.0",
    }
    if pub_date:
        doc["publication_date"] = pub_date
    return doc


def is_category_index_url(url: str) -> bool:
    path = urllib.parse.urlparse(url).path.lower().rstrip("/")
    return bool(
        re.search(
            r"/legislacao/(?:resolucoes|instrucoes|deliberacoes|pareceres|portarias|oficios_circulares|atos_declaratorios|notas_explicativas|decisoes)(?:/index)?\.html?$",
            path,
        )
    )


def is_portal_root_url(url: str) -> bool:
    path = urllib.parse.urlparse(url).path.lower().rstrip("/")
    return path.endswith("/legislacao") or path.endswith("/legislacao/index.html") or path.endswith("/legislacao/index.htm")


def extract_index_links(html_text: str, base_url: str) -> tuple[list[str], list[str]]:
    """Return (act_urls, pagination_urls) extracted from a CVM category index page."""
    parsed = parse_html_structure(html_text)
    act_urls: list[str] = []
    seen_acts: set[str] = set()
    next_urls: list[str] = []
    seen_next: set[str] = set()

    for href, link_text, attrs in parsed.links:
        raw_href = href.strip()
        if not raw_href or raw_href.startswith(("#", "javascript:", "mailto:")):
            continue
        abs_url = urllib.parse.urljoin(base_url, raw_href)
        parsed_u = urllib.parse.urlparse(abs_url)
        if parsed_u.scheme not in {"http", "https"}:
            continue

        rel_attr = attrs.get("rel", "").lower()
        ltext = link_text.strip().lower()
        is_next = (
            "next" in rel_attr
            or ltext in {"próxima", "proxima", "next", "seguinte", ">", ">>", "›", "»"}
            or bool(re.search(r"[?&](?:page|pagina|pag)=\d+", abs_url, re.IGNORECASE))
        )
        if is_next and abs_url != base_url:
            if abs_url not in seen_next:
                seen_next.add(abs_url)
                next_urls.append(abs_url)
            continue

        if is_category_index_url(abs_url) or is_portal_root_url(abs_url):
            continue

        path_lower = parsed_u.path.lower()
        if path_lower.endswith((".html", ".htm", ".docx", ".pdf")):
            if "/legislacao/" in path_lower or re.search(r"(?:resol|inst|delib?|parec|port)\w*\.", path_lower):
                if abs_url not in seen_acts:
                    seen_acts.add(abs_url)
                    act_urls.append(abs_url)

    return act_urls, next_urls


def collect_category_act_urls(index_url: str) -> list[str]:
    """Fetch a CVM category index page and its pagination pages, returning deduplicated act URLs."""
    queue = [index_url]
    visited_pages: set[str] = set()
    all_acts: list[str] = []
    seen_acts: set[str] = set()

    while queue:
        page_url = queue.pop(0)
        if page_url in visited_pages:
            continue
        visited_pages.add(page_url)

        try:
            raw_bytes = fetch_bytes_with_retry(page_url)
        except Exception as exc:
            raise IncompleteInventoryError(
                f"Failed to fetch CVM index page {page_url}: {exc}"
            ) from exc

        html_text = raw_bytes.decode("utf-8", errors="replace")
        if not is_complete_html(html_text):
            raise IncompleteInventoryError(
                f"Truncated or incomplete HTML on CVM index page {page_url}"
            )

        params = urllib.parse.parse_qs(urllib.parse.urlsplit(page_url).query)
        if is_portal_root_url(page_url) and "pasta" in params:
            category = params["pasta"][0]
            total = re.search(r"(\d+)\s+resultados? encontrados?", html_text, re.I)
            rows = re.findall(r"<h3\b[^>]*>\s*<a\s+href=[\"']([^\"']+)", html_text, re.I)
            prefix = f"/legislacao/{category}/"
            urls = [urllib.parse.urljoin(page_url, href) for href in rows if href.startswith(prefix)]
            if not total or not urls or len(set(urls)) != int(total[1]):
                raise IncompleteInventoryError(
                    f"CVM {category}: {len(set(urls))} distinct rows, expected "
                    f"{total[1] if total else 'an official result count'}"
                )
            return list(dict.fromkeys(urls))

        acts, next_pages = extract_index_links(html_text, page_url)
        if not acts and (page_url != index_url or not next_pages):
            raise IncompleteInventoryError(f"CVM index page {page_url} yielded 0 act links")
        for act in acts:
            if act not in seen_acts:
                seen_acts.add(act)
                all_acts.append(act)
        for nxt in next_pages:
            if nxt not in visited_pages:
                queue.append(nxt)

    return all_acts


def derive_act_id_hint(act_url: str, manifest: dict[str, Any]) -> str | None:
    for pat, dtype in _URL_SLUG_TYPE_PATTERNS:
        m = pat.search(act_url)
        if m:
            num = _normalize_number(m.group(1))
            urn, _ = _derive_from_core_set(dtype, num, manifest)
            return urn
    return None


def _attachment_candidates(links: list[tuple[str, str, dict[str, str]]], base_url: str):
    base = urllib.parse.urlsplit(base_url)
    act_stem = Path(base.path).stem.lower()
    candidates = {}
    formats = {".docx": 0, ".htm": 1, ".html": 1, ".pdf": 2}
    for href, label, _ in links:
        url = urllib.parse.urljoin(base_url, href.strip())
        parsed = urllib.parse.urlsplit(url)
        path = Path(parsed.path.lower())
        ext = path.suffix
        if parsed.netloc != base.netloc or ext not in formats:
            continue
        if ext in {".htm", ".html"} and "/anexos/" not in parsed.path.lower():
            continue
        # The wrapper also links cited acts, consultation documents and annex
        # excerpts. Only the wrapper's own numbered instrument supplies text.
        if not re.fullmatch(
            re.escape(act_stem)
            + r"(?:_?consolid(?:ad[ao])?(?:_?atualiza[\w-]+|semmarcas\d*|\d+)?|republicad[ao]|site)?",
            path.stem,
        ):
            continue
        consolidated = "consolid" in (path.stem + label.lower())
        candidates[url] = (not consolidated, formats[ext], ext)
    return sorted(candidates.items(), key=lambda item: item[1][:2])


def _decode_act_html(data: bytes) -> str:
    try:
        return data.decode("utf-8-sig")
    except UnicodeDecodeError:
        return data.decode("cp1252", errors="replace")


def fetch_and_parse_act_url(act_url: str, manifest: dict[str, Any]) -> dict[str, Any]:
    """Fetch a single CVM act URL (.html, .docx, or .pdf) and return a normalized document."""
    raw_bytes = fetch_binary_cached(act_url)
    path_lower = urllib.parse.urlparse(act_url).path.lower()

    if path_lower.endswith(".docx"):
        extracted_text = extract_text_from_docx_bytes(raw_bytes)
        return build_normalized_document(
            raw_bytes=raw_bytes,
            capture_media_type="application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            capture_role="consolidated_text" if "consolid" in path_lower else "original_text",
            manifest=manifest,
            source_url=act_url,
            extracted_text=extracted_text,
            has_consolidated_attachment="consolid" in path_lower,
        )

    if path_lower.endswith(".pdf"):
        if not is_complete_pdf(raw_bytes):
            raise IncompleteInventoryError(f"Invalid or truncated CVM PDF at {act_url}")
        extracted_text = extract_text_from_pdf_bytes(raw_bytes)
        return build_normalized_document(
            raw_bytes=raw_bytes,
            capture_media_type="application/pdf",
            capture_role="consolidated_text" if extracted_text and "consolid" in path_lower else "act_record",
            manifest=manifest,
            source_url=act_url,
            extracted_text=extracted_text,
            has_consolidated_attachment="consolid" in path_lower,
        )

    html_text = raw_bytes.decode("utf-8", errors="replace")
    if not is_complete_html(html_text):
        raise IncompleteInventoryError(f"Truncated or incomplete HTML on CVM act page {act_url}")

    _, inline_articles, parsed_html = extract_articles_from_html(html_text)
    if inline_articles:
        return build_normalized_document(
            raw_bytes=raw_bytes,
            capture_media_type="text/html",
            capture_role="act_record",
            manifest=manifest,
            source_url=act_url,
            raw_html=html_text,
        )

    attachment_errors: list[str] = []
    for url, (original, _, ext) in _attachment_candidates(parsed_html.links, act_url):
        try:
            data = fetch_binary_cached(url)
            if ext == ".docx":
                media_type = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                text = extract_text_from_docx_bytes(data)
            elif ext == ".pdf":
                media_type = "application/pdf"
                if not is_complete_pdf(data):
                    raise IncompleteInventoryError("Incomplete PDF")
                text = extract_text_from_pdf_bytes(data)
            else:
                media_type = "text/html"
                body = _decode_act_html(data)
                if not is_complete_html(body):
                    raise IncompleteInventoryError("Incomplete HTML")
                text = "\n".join(parse_html_structure(body).paragraphs)
            if not text.strip():
                continue
            doc = build_normalized_document(
                raw_bytes=data,
                capture_media_type=media_type,
                capture_role="original_text" if original else "consolidated_text",
                manifest=manifest,
                source_url=act_url,
                raw_html=html_text,
                extracted_text=text,
                has_consolidated_attachment=not original,
            )
            if doc["availability"] == "full_text":
                return doc
        except (OSError, ValueError, IncompleteInventoryError, http.client.HTTPException) as exc:
            attachment_errors.append(f"{url}: {exc}")

    if attachment_errors:
        raise IncompleteInventoryError("; ".join(attachment_errors))

    return build_normalized_document(
        raw_bytes=raw_bytes,
        capture_media_type="text/html",
        capture_role="act_record",
        manifest=manifest,
        source_url=act_url,
        raw_html=html_text,
    )


def _normalize_article_query(article_num: str) -> str:
    s = str(article_num).strip()
    s = re.sub(r"^(?:Art\.?\s*)", "", s, flags=re.IGNORECASE)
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
    """Resolve a CVM article at as_of (YYYY-MM-DD); defaults to history='unavailable', status='unknown'."""
    if not isinstance(as_of, str) or not DATE_RE.fullmatch(as_of):
        raise ValueError(f"Invalid as_of date (expected YYYY-MM-DD): {as_of!r}")
    try:
        date.fromisoformat(as_of)
    except ValueError as exc:
        raise ValueError(f"Invalid as_of date (expected YYYY-MM-DD): {as_of!r}") from exc

    target_num = _normalize_article_query(article_num)
    matched_art: dict[str, Any] | None = None
    for art in doc.get("articles", []):
        if isinstance(art, dict) and _normalize_number(str(art.get("number", ""))) == target_num:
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
