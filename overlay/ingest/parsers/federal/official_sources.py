from __future__ import annotations

import hashlib
import html as html_lib
import http.client
import os
import re
import tempfile
import time
import unicodedata
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from datetime import date, timedelta
from html.parser import HTMLParser
from pathlib import Path
from typing import Any

from overlay.ingest.parsers.federal.legalize_br import (
    DATE_RE,
    LEXML_URN_RE,
    now_iso_utc,
    resolve_cache_dir,
)

SENADO_URN_URL = "https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn={urn}"
SENADO_PUB_URL = "https://legis.senado.leg.br/norma/{doc_id}/publicacao/{id_binario}"
CAMARA_CONSOLIDATED_FALLBACKS: dict[str, str] = {
    "urn:lex:br:federal:lei:2018-08-14;13709": (
        "https://www2.camara.leg.br/legin/fed/lei/2018/"
        "lei-13709-14-agosto-2018-787077-normaatualizada-pl.html"
    ),
}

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

_ART_START_RE = re.compile(
    r"^(?i:art(?:igo)?)\.?\s*"
    r"(?P<num>(?:[lL](?=\d)|\d)(?:\d{0,2}(?:\.\d{3})+|\d*))"
    r"(?P<ord>[ºo°])?"
    r"(?P<suffix>(?:-[A-Za-z]+)*)"
    r"(?P<rest>.*)$"
)
_HEADING_RE = re.compile(
    r"^(LIVRO|T[ÍI]TULO|CAP[ÍI]TULO|SE[ÇC][ÃA]O|SUBSE[ÇC][ÃA]O|PARTE|PRE[ÂA]MBULO|"
    r"DISPOSI[ÇC][ÕO]ES\s+(?:GERAIS|FINAIS|TRANSIT[ÓO]RIAS|PRELIMINARES)|ATO\s+DAS\s+DISPOSI[ÇC][ÕO]ES)\b",
    re.IGNORECASE,
)
_BLOCK_TAGS = frozenset({"p", "div", "dir", "li", "h1", "h2", "h3", "h4", "h5", "h6", "tr"})
_SKIP_TAGS = frozenset({"head", "script", "style", "noscript", "strike", "del", "s", "nav", "header", "footer"})

_SENADO_TIPO_TO_DOC_TYPE = {
    "LEI-n": "lei",
    "LEI": "lei",
    "LCP": "lei.complementar",
    "DEL": "decreto.lei",
    "DEC": "decreto",
    "DLG": "decreto.legislativo",
    "CONST": "constituicao",
    "EMC": "emenda.constitucional",
    "MPV": "medida.provisoria",
}


class _ParagraphHTMLParser(HTMLParser):
    """Extract clean block-level paragraphs while skipping revoked/strikeout & chrome tags."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.paragraphs: list[str] = []
        self._buf: list[str] = []
        self._skip_stack: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        t = tag.lower()
        if t in _SKIP_TAGS:
            self._skip_stack.append(t)
            return
        if self._skip_stack:
            return
        if t in _BLOCK_TAGS:
            self._flush()
        elif t == "br":
            self._buf.append(" ")

    def handle_endtag(self, tag: str) -> None:
        t = tag.lower()
        if self._skip_stack:
            if self._skip_stack[-1] == t:
                self._skip_stack.pop()
            elif t in self._skip_stack:
                idx = len(self._skip_stack) - 1 - self._skip_stack[::-1].index(t)
                del self._skip_stack[idx:]
            return
        if t in _BLOCK_TAGS:
            self._flush()

    def handle_data(self, data: str) -> None:
        if not self._skip_stack:
            self._buf.append(data)

    def _flush(self) -> None:
        if not self._buf:
            return
        text = html_lib.unescape("".join(self._buf))
        text = re.sub(r"\s+", " ", text).strip()
        self._buf.clear()
        if text:
            self.paragraphs.append(text)

    def finish(self) -> list[str]:
        self._flush()
        return self.paragraphs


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
    upper = _strip_accents_upper(para)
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

    for para in paragraphs:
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
            if _looks_like_portal_chrome(para):
                continue
            current_art["text"] = f"{current_art['text']}\n{para}"
            body_paragraphs.append(para)
        elif seen_first_article:
            body_paragraphs.append(para)

    if current_art is not None:
        articles.append(current_art)

    full_text = "\n\n".join(body_paragraphs).strip()
    if not full_text:
        full_text = "\n".join(paragraphs).strip()
    return full_text, articles


def extract_articles_from_html(html_text: str) -> tuple[str, list[dict[str, Any]]]:
    """Parse statutory HTML into (full_text, articles[]) with number, text, and title_path."""
    # Senado embeds the official document inside a second HTML root, surrounded
    # by site navigation. Keep the preamble and annexes inside that document.
    roots = list(re.finditer(r"<html\b", html_text, re.I))
    embedded = len(roots) == 2
    if embedded:
        html_text = re.split(r"</html\s*>", html_text[roots[1].start():], maxsplit=1, flags=re.I)[0]
    parser = _ParagraphHTMLParser()
    parser.feed(html_text)
    parser.close()
    paragraphs = parser.finish()

    full_text, articles = _extract_articles_from_paragraphs(paragraphs, allow_quoted=False)
    if not articles:
        q_full_text, q_articles = _extract_articles_from_paragraphs(paragraphs, allow_quoted=True)
        if q_articles:
            full_text, articles = q_full_text, q_articles
    if embedded and articles:
        full_text = "\n\n".join(paragraphs)
    return full_text, articles


def _looks_like_portal_chrome(para: str) -> bool:
    lower = para.lower().strip()
    if lower.startswith(
        (
            "voltar ao topo",
            "legislação federal - senado federal",
            "portal da câmara",
            "este texto não substitui",
            "publicação:",
            "publicacao:",
            "diário oficial da união",
            "diario oficial da uniao",
        )
    ):
        return True
    if lower in {"carregando", "por favor, aguarde."}:
        return True
    return "senado federal - praça dos três poderes" in lower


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


def _is_valid_xml(data: bytes) -> bool:
    if not data or not data.strip():
        return False
    try:
        ET.fromstring(data)
        return True
    except ET.ParseError:
        return False


def _is_complete_html(text: str) -> bool:
    return bool(text.strip()) and bool(re.search(r"</(?:html|body)\s*>", text, re.IGNORECASE))


def _fetch_bytes_with_retry(url: str, *, retries: int = 4, timeout: int = 25) -> bytes:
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
        except (http.client.IncompleteRead, OSError, urllib.error.URLError) as exc:
            last_err = exc
        time.sleep(0.4 * (attempt + 1))
    assert last_err is not None
    raise last_err


def fetch_senado_urn_xml(urn: str, cache_dir: Path | None = None) -> bytes:
    cdir = resolve_cache_dir(cache_dir)
    key = hashlib.sha256(urn.encode("utf-8")).hexdigest()[:16]
    cache_file = cdir / f"senado_urn_{key}.xml"
    if cache_file.exists() and cache_file.stat().st_size > 0:
        cached = cache_file.read_bytes()
        if _is_valid_xml(cached):
            return cached
        cache_file.unlink(missing_ok=True)

    url = SENADO_URN_URL.format(urn=urllib.request.quote(urn, safe=":;"))
    data = _fetch_bytes_with_retry(url)
    if not _is_valid_xml(data):
        raise ValueError(f"Invalid XML fetched from {url}")
    _atomic_write_bytes(cache_file, data)
    return data


def corrected_discovery_identity(record: dict[str, Any], xml: bytes) -> str | None:
    """Match an archive entry against the Senate's descriptions independently of its date."""
    def words(text: str) -> set[str]:
        text = re.sub(r"\bART\.?(?=\s|$)", "ARTIGO", _strip_accents_upper(text))
        text = re.sub(r"\bN[Oº°]\.?\s+(?=\d)", "", text)
        text = re.sub(r"(?<=\d)[Oº°]\b", "", text)
        return set(re.findall(r"[A-Z0-9]+", text))

    subject = words(record["text"])
    matches = set()
    for act in ET.fromstring(xml).findall("./documentos/documento"):
        act_type = (act.findtext("tipo") or "").split("-")[0]
        signed = _parse_ddmmyyyy(act.findtext("dataassinatura"))
        if (_SENADO_TIPO_TO_DOC_TYPE.get(act_type) != record["doc_type"]
                or act.findtext("numero") != record["number"] or not signed
                or signed[:4] != record["date"][:4]):
            continue
        official_subject = words(act.findtext("ementa") or "")
        common = subject & official_subject
        if len(common) >= 5 and len(common) / len(subject | official_subject) >= 0.8:
            matches.add(f"urn:lex:br:federal:{record['doc_type']}:{signed};{record['number']}")
    return matches.pop() if len(matches) == 1 else None


def resolve_discovery_alias(record: dict[str, Any]) -> tuple[str | None, dict[str, str]]:
    number = record["number"]
    if not number.isdecimal():
        return None, {}
    url = f"https://legis.senado.leg.br/dadosabertos/legislacao/lista?numero={number}"
    path = resolve_cache_dir(None) / f"senado_numero_{number}.xml"
    data = path.read_bytes() if path.exists() else b""
    if not _is_valid_xml(data):
        data = _fetch_bytes_with_retry(url)
        if ET.fromstring(data).tag != "ListaDocumento":
            raise ValueError(f"Unexpected Senate number lookup for {number}")
        _atomic_write_bytes(path, data)
    return corrected_discovery_identity(record, data), {
        "url": url, "sha256": hashlib.sha256(data).hexdigest(),
    }


def _decode_publication(data: bytes) -> str:
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return data.decode("cp1252", errors="replace")


def fetch_senado_publication_bytes(
    doc_id: str, id_binario: str, cache_dir: Path | None = None,
) -> bytes:
    path = resolve_cache_dir(cache_dir) / f"senado_pub_{doc_id}_{id_binario}.html"
    if path.exists():
        data = path.read_bytes()
        if _is_complete_html(_decode_publication(data)):
            return data

    url = SENADO_PUB_URL.format(doc_id=doc_id, id_binario=id_binario)
    data = _fetch_bytes_with_retry(url)
    if not _is_complete_html(_decode_publication(data)):
        raise ValueError(f"Incomplete HTML fetched from {url}")
    _atomic_write_bytes(path, data)
    return data


def fetch_senado_publication_html(
    doc_id: str, id_binario: str, cache_dir: Path | None = None,
) -> str:
    return _decode_publication(fetch_senado_publication_bytes(doc_id, id_binario, cache_dir))


def fetch_camara_html(
    url: str,
    cache_dir: Path | None = None,
) -> tuple[str, bytes]:
    cdir = resolve_cache_dir(cache_dir)
    key = hashlib.sha256(url.encode("utf-8")).hexdigest()[:16]
    cache_file = cdir / f"camara_{key}.html"
    if cache_file.exists() and cache_file.stat().st_size > 0:
        cached_bytes = cache_file.read_bytes()
        cached_text = cached_bytes.decode("utf-8", errors="replace")
        if _is_complete_html(cached_text):
            return cached_text, cached_bytes
        cache_file.unlink(missing_ok=True)

    data = _fetch_bytes_with_retry(url)
    text = data.decode("utf-8", errors="replace")
    if not _is_complete_html(text):
        raise ValueError(f"Incomplete HTML fetched from {url}")
    _atomic_write_bytes(cache_file, data)
    return text, data


def select_senado_publication(xml_bytes: bytes) -> tuple[str | None, str | None, bool]:
    """Select the best (doc_id, id_binario, is_consolidated) tuple from Senado XML."""
    root = ET.fromstring(xml_bytes)
    doc = root.find(".//documento")
    if doc is None:
        return None, None, False
    doc_id = doc.attrib.get("id")
    pubs = doc.findall(".//publicacao")

    for tipo_pref in ("ATMVACD", "ATMVA"):
        for pub in pubs:
            if (pub.findtext("tipo") or "").strip() == tipo_pref:
                id_bin = (pub.findtext("idBinario") or "").strip()
                if id_bin:
                    return doc_id, id_bin, True

    # Republications can consist of a correction notice alone.
    for tipo_pref in ("PUB", "REP"):
        for pub in pubs:
            if (pub.findtext("tipo") or "").strip() == tipo_pref:
                id_bin = (pub.findtext("idBinario") or "").strip()
                if id_bin:
                    return doc_id, id_bin, False

    for pub in pubs:
        tipo = (pub.findtext("tipo") or "").strip()
        id_bin = (pub.findtext("idBinario") or "").strip()
        if id_bin and tipo != "RED":
            return doc_id, id_bin, False

    for pub in pubs:
        id_bin = (pub.findtext("idBinario") or "").strip()
        if id_bin:
            return doc_id, id_bin, False

    return doc_id, None, False


def _parse_ddmmyyyy(raw: str | None) -> str | None:
    if not raw:
        return None
    s = raw.strip()
    m = re.match(r"^(\d{1,2})/(\d{1,2})/(\d{4})$", s)
    if m:
        day, month, year = int(m.group(1)), int(m.group(2)), int(m.group(3))
        try:
            return date(year, month, day).isoformat()
        except ValueError:
            return None
    if DATE_RE.fullmatch(s):
        return s
    return None


def _parse_pt_date_parts(day_str: str, month_str: str, year_str: str) -> date | None:
    month = _MONTHS_PT.get(month_str.strip().lower())
    if month is None:
        return None
    try:
        return date(int(year_str), month, int(day_str))
    except ValueError:
        return None


def _extract_senado_publication_date(doc_el: ET.Element | None) -> str | None:
    if doc_el is None:
        return None
    pubs = doc_el.findall(".//publicacao")
    for tipo_pref in ("PUB", "REP"):
        for pub in pubs:
            if (pub.findtext("tipo") or "").strip() == tipo_pref:
                parsed = _parse_ddmmyyyy(pub.findtext("data"))
                if parsed:
                    return parsed
    return None


def _extract_dou_publication_date(html_or_text: str) -> str | None:
    plain = re.sub(r"<[^>]+>", " ", html_lib.unescape(html_or_text))
    plain = re.sub(r"\s+", " ", plain)
    m_pt = re.search(
        r"Di[aá]rio\s+Oficial[^.]{0,100}?(\d{1,2})[ºo°]?\s+de\s+([a-zç]+)\s+de\s+(\d{4})",
        plain,
        re.IGNORECASE,
    )
    if m_pt:
        parsed = _parse_pt_date_parts(m_pt.group(1), m_pt.group(2), m_pt.group(3))
        if parsed is not None:
            return parsed.isoformat()

    m_slash = re.search(
        r"Di[aá]rio\s+Oficial[^.]{0,100}?(\d{1,2})/(\d{1,2})/(\d{4})",
        plain,
        re.IGNORECASE,
    )
    if m_slash:
        parsed_str = _parse_ddmmyyyy(f"{m_slash.group(1)}/{m_slash.group(2)}/{m_slash.group(3)}")
        if parsed_str is not None:
            return parsed_str
    return None


_COMMENCEMENT_LINE_RE = re.compile(
    r"^\s*(?:[IVXLCDM]+(?:-[A-Za-z]+)?)\s*[-–]\s*"
    r"dia\s+(\d{1,2})[ºo°]?\s+de\s+([a-zç]+)\s+de\s+(\d{4})\s*,\s*"
    r"quanto\s+aos?\s+arts?\.?\s*(.+?)(?=;|\n|\.\s*\(|$)",
    re.IGNORECASE,
)
_AMENDING_NOTE_RE = re.compile(
    r"((?:Lei(?:\s+Complementar)?|Medida\s+Provis[oó]ria)\s+n[ºo°]?\s*[\d.]+,\s*de\s*(\d{1,2})/(\d{1,2})/(\d{4}))",
    re.IGNORECASE,
)


def _parse_article_ref_list(raw_list: str) -> list[str]:
    cleaned = re.sub(r"\be\b", ",", raw_list, flags=re.IGNORECASE)
    refs: list[str] = []
    for part in cleaned.split(","):
        token = part.strip().rstrip(".").strip()
        if not token:
            continue
        m = re.match(r"^(\d+(?:\.\d{3})*)[ºo°]?((?:-[A-Za-z]+)*)$", token)
        if m:
            refs.append(m.group(1).replace(".", "") + m.group(2).upper())
    return refs


def _annotate_commencement_versions(
    articles: list[dict[str, Any]],
    doc_date: str,
) -> None:
    """Attach verified commencement_clause versions ONLY to explicitly deferred articles."""
    if not articles:
        return

    by_num = {art["number"]: art for art in articles}
    for art in articles:
        text = art.get("text", "")
        if "entra em vigor" not in text.lower():
            continue
        for line in text.splitlines():
            m = _COMMENCEMENT_LINE_RE.match(line)
            if not m:
                continue
            eff_date = _parse_pt_date_parts(m.group(1), m.group(2), m.group(3))
            if eff_date is None:
                continue

            amended_by: str | None = None
            amend_date: date | None = None
            note_match = _AMENDING_NOTE_RE.search(line)
            if note_match:
                amended_by = note_match.group(1).strip()
                amend_iso = _parse_ddmmyyyy(
                    f"{note_match.group(2)}/{note_match.group(3)}/{note_match.group(4)}"
                )
                if amend_iso:
                    amend_date = date.fromisoformat(amend_iso)

            # Only deferred commencement clauses (> 30 days after amending act) establish verified deferral
            if amend_date is None or (eff_date - amend_date).days <= 30:
                continue

            prev_end = (eff_date - timedelta(days=1)).isoformat()
            first_from = doc_date if DATE_RE.fullmatch(doc_date) and doc_date <= prev_end else prev_end

            for target_num in _parse_article_ref_list(m.group(4)):
                target = by_num.get(target_num)
                if target is None:
                    continue
                target["history"] = "verified"
                target["versions"] = [
                    {
                        "text": target["text"],
                        "effective_from": first_from,
                        "effective_to": prev_end,
                        "status": "not_yet_in_force",
                        "amended_by": amended_by,
                        "evidence": "commencement_clause",
                    },
                    {
                        "text": target["text"],
                        "effective_from": eff_date.isoformat(),
                        "effective_to": None,
                        "status": "in_force",
                        "amended_by": amended_by,
                        "evidence": "commencement_clause",
                    },
                ]


def _derive_senado_status(doc_el: ET.Element) -> str:
    for vide in doc_el.findall(".//vide"):
        comment = (vide.findtext("comentario") or "").lower()
        if ("revogação" in comment or "revogacao" in comment) and (
            "norma no todo" in comment or "revogação total" in comment or "revogacao total" in comment
        ):
            return "revoked"
    obs = (doc_el.findtext("observacao") or "").lower()
    if "revogada no todo" in obs or "norma revogada" in obs:
        return "revoked"
    return "in_force"


_CAMARA_HEADER_RE = re.compile(
    r"(LEI(?:\s+COMPLEMENTAR|\s+DELEGADA)?|DECRETO-LEI|DECRETO\s+LEGISLATIVO|DECRETO|MEDIDA\s+PROVIS[ÓO]RIA|EMENDA\s+CONSTITUCIONAL)"
    r"\s+N[ºo°]?\s*([\d.]+)\s*,\s*DE\s+(\d{1,2})[ºo°]?\s+DE\s+([a-zç]+)\s+DE\s+(\d{4})",
    re.IGNORECASE,
)

_HEADER_KIND_TO_DOC_TYPE = {
    "lei": "lei",
    "lei complementar": "lei.complementar",
    "lei delegada": "lei.delegada",
    "decreto-lei": "decreto.lei",
    "decreto legislativo": "decreto.legislativo",
    "decreto": "decreto",
    "medida provisoria": "medida.provisoria",
    "emenda constitucional": "emenda.constitucional",
}


def parse_camara_html_document(
    raw_input: bytes | str,
    manifest: dict[str, Any],
    *,
    source_path: Path | None = None,
    source_url: str | None = None,
    fetched_at: str | None = None,
    publication_date: str | None = None,
) -> dict[str, Any]:
    """Parse a Câmara dos Deputados HTML norm file into a normalized 1.1.0 document."""
    if isinstance(raw_input, bytes):
        raw_bytes = raw_input
        html_text = raw_bytes.decode("utf-8", errors="replace")
    else:
        html_text = raw_input
        raw_bytes = html_text.encode("utf-8")

    parser = _ParagraphHTMLParser()
    parser.feed(html_text)
    parser.close()
    paragraphs = parser.finish()
    head_plain = "\n".join(paragraphs[:30])

    doc_type = "lei"
    number = "0"
    doc_date = "1900-01-01"
    title = ""

    m_hdr = _CAMARA_HEADER_RE.search(head_plain)
    if m_hdr:
        kind_norm = re.sub(r"\s+", " ", _strip_accents_upper(m_hdr.group(1))).lower()
        doc_type = _HEADER_KIND_TO_DOC_TYPE.get(kind_norm, "lei")
        number = m_hdr.group(2).replace(".", "").strip() or "0"
        parsed_dt = _parse_pt_date_parts(m_hdr.group(3), m_hdr.group(4), m_hdr.group(5))
        if parsed_dt is not None:
            doc_date = parsed_dt.isoformat()
        title = re.sub(r"\s+", " ", m_hdr.group(0)).strip()

    urn = f"urn:lex:br:federal:{doc_type}:{doc_date};{number}"
    if not title:
        title = source_path.stem if source_path else f"{doc_type} {number}"

    full_text, articles = extract_articles_from_html(html_text)
    _annotate_commencement_versions(articles, doc_date)
    if not full_text:
        full_text = title

    lower_html = html_text.lower()
    name_hint = (source_path.name.lower() if source_path else "") + " " + (source_url or "").lower()
    head_lines_no_nav = [
        p
        for p in paragraphs[:30]
        if p.strip().lower() not in {"veja também:", "publicação original"}
    ]
    head_repub_lower = "\n".join(head_lines_no_nav).lower()
    is_normaatualizada_hint = (
        "normaatualizada" in name_hint
        and "republicacao" not in name_hint
        and "publicacaooriginal" not in name_hint
    )
    is_republicacao = (
        "republicacao" in name_hint
        or "publicacaooriginal" in name_hint
        or "republicação" in head_repub_lower
        or (not is_normaatualizada_hint and "publicação original" in head_repub_lower)
    )
    has_consolidation_markers = (
        "normaatualizada" in name_hint
        or "updated" in name_hint
        or "com redação dada pela" in lower_html
        or "(redação dada pela" in lower_html
        or "acrescido pela" in lower_html
        or "acrescida pela" in lower_html
        or "revogado pela" in lower_html
        or "revogada pela" in lower_html
    )
    consolidated = bool(articles) and has_consolidation_markers and not is_republicacao
    availability = "full_text" if articles else "metadata_only"
    pub_date = publication_date or _extract_dou_publication_date(html_text)

    doc_fetched_at = (fetched_at or "").strip() or now_iso_utc()
    resolved_source_url = (
        (source_url or "").strip()
        or (f"file://{source_path}" if source_path is not None else "")
        or f"https://www2.camara.leg.br/legin/fed/{doc_type}/{doc_date[:4]}/norma-{number}.html"
    )

    doc: dict[str, Any] = {
        "id": urn,
        "source_id": str(manifest.get("source_id") or "federal"),
        "jurisdiction": str(manifest.get("jurisdiction") or "br.federal"),
        "doc_type": doc_type,
        "number": number,
        "date": doc_date,
        "title": title,
        "text": full_text,
        "articles": articles,
        "consolidated": bool(consolidated),
        "availability": availability,
        "status": "in_force" if articles else "unknown",
        "licence": str(
            manifest.get("licence_note")
            or "Public Domain (Brazilian federal legislation, Lei 9.610/1998 Art. 8o IV)"
        ),
        "source_url": resolved_source_url,
        "fetched_at": doc_fetched_at,
        "capture": {
            "sha256": hashlib.sha256(raw_bytes).hexdigest(),
            "media_type": "text/html",
            "role": "consolidated_text" if consolidated else ("original_text" if articles else "act_record"),
            "retrieved_at": doc_fetched_at,
        },
        "schema_version": "1.1.0",
    }
    if pub_date is not None:
        doc["publication_date"] = pub_date
    return doc


def parse_senado_document(
    payload: dict[str, Any],
    manifest: dict[str, Any],
    *,
    html_override: str | None = None,
    consolidated_override: bool | None = None,
    capture_bytes: bytes | None = None,
    capture_media_type: str | None = None,
    capture_role: str | None = None,
) -> dict[str, Any]:
    """Build a normalized-document dict from a Senado XML (+ optional HTML) payload."""
    senado_xml = payload.get("senado_xml")
    doc_el: ET.Element | None = None
    if isinstance(senado_xml, str) and senado_xml.strip():
        root = ET.fromstring(senado_xml)
        doc_el = root.find(".//documento")

    ident = doc_el.find("identificacao") if doc_el is not None else None
    url_doc = (ident.findtext("urlDocumento") if ident is not None else None) or ""

    urn = str(payload.get("urn") or "").strip()
    if not urn and "urn=" in url_doc:
        urn = url_doc.split("urn=", 1)[1].strip()

    doc_type = ""
    doc_date = ""
    number = ""
    if urn and LEXML_URN_RE.fullmatch(urn):
        parts = urn.split(":")
        tail = parts[-1]
        doc_type = parts[-2] if len(parts) >= 5 else ""
        if ";" in tail:
            d_part, n_part = tail.split(";", 1)
            if DATE_RE.fullmatch(d_part):
                doc_date = d_part
            number = n_part

    if not doc_type and ident is not None:
        raw_tipo = (ident.findtext("tipo") or "").strip()
        doc_type = _SENADO_TIPO_TO_DOC_TYPE.get(raw_tipo, raw_tipo.lower() or "lei")
    if not doc_date and ident is not None:
        doc_date = _parse_ddmmyyyy(ident.findtext("dataassinatura")) or "1900-01-01"
    if not number and ident is not None:
        number = re.sub(r"[^a-zA-Z0-9._-]", "", (ident.findtext("numero") or "").strip()) or "0"

    if not urn or not LEXML_URN_RE.fullmatch(urn):
        urn = f"urn:lex:br:federal:{doc_type or 'lei'}:{doc_date or '1900-01-01'};{number or '0'}"

    raw_norma_nome = (ident.findtext("normaNome") if ident is not None else None) or ""
    title = (
        raw_norma_nome.strip()
        or str(payload.get("title") or "").strip()
        or f"{doc_type or 'lei'} {number or '0'}"
    )
    ementa = (doc_el.findtext("ementa") if doc_el is not None else None) or ""
    ementa = ementa.strip()

    html_body = html_override
    is_consolidated = consolidated_override if consolidated_override is not None else False
    source_url = str(payload.get("url") or "").strip()

    if html_body is None:
        if isinstance(payload.get("camara_consolidated_html"), str) and payload["camara_consolidated_html"].strip():
            html_body = payload["camara_consolidated_html"]
            is_consolidated = True
            if isinstance(payload.get("camara_consolidated_url"), str) and payload["camara_consolidated_url"].strip():
                source_url = payload["camara_consolidated_url"].strip()
        elif isinstance(payload.get("camara_html"), str) and payload["camara_html"].strip():
            html_body = payload["camara_html"]
            is_consolidated = False
            if isinstance(payload.get("secondary_url"), str) and payload["secondary_url"].strip():
                source_url = payload["secondary_url"].strip()

    articles: list[dict[str, Any]] = []
    full_text = ""
    if isinstance(html_body, str) and html_body.strip():
        full_text, articles = extract_articles_from_html(html_body)
        _annotate_commencement_versions(articles, doc_date or "1900-01-01")

    if not articles:
        is_consolidated = False
    if not full_text:
        full_text = ementa or title

    availability = "full_text" if articles else "metadata_only"
    status = _derive_senado_status(doc_el) if doc_el is not None else "unknown"
    if not source_url:
        source_url = SENADO_URN_URL.format(urn=urn)

    fetched_at = str(payload.get("fetched_at") or "").strip() or now_iso_utc()
    pub_date = _extract_senado_publication_date(doc_el)
    if pub_date is None and isinstance(html_body, str) and html_body.strip():
        pub_date = _extract_dou_publication_date(html_body)

    if capture_bytes is not None:
        raw_cap = capture_bytes
    elif isinstance(html_body, str) and html_body.strip():
        raw_cap = html_body.encode("utf-8")
    elif isinstance(senado_xml, str):
        raw_cap = senado_xml.encode("utf-8")
    else:
        raw_cap = b""

    media_type = capture_media_type or (
        "text/html" if isinstance(html_body, str) and html_body.strip() else "application/xml"
    )
    role = capture_role or (
        "consolidated_text" if is_consolidated else ("original_text" if articles else "act_record")
    )

    doc: dict[str, Any] = {
        "id": urn,
        "source_id": str(manifest.get("source_id") or "federal"),
        "jurisdiction": str(manifest.get("jurisdiction") or "br.federal"),
        "doc_type": doc_type or "lei",
        "number": number or "0",
        "date": doc_date or "1900-01-01",
        "title": title,
        "text": full_text,
        "articles": articles,
        "consolidated": bool(is_consolidated),
        "availability": availability,
        "status": status,
        "licence": str(
            manifest.get("licence_note")
            or "Public Domain (Brazilian federal legislation, Lei 9.610/1998 Art. 8o IV)"
        ),
        "source_url": source_url,
        "fetched_at": fetched_at,
        "capture": {
            "sha256": hashlib.sha256(raw_cap).hexdigest(),
            "media_type": media_type,
            "role": role,
            "retrieved_at": fetched_at,
        },
        "schema_version": "1.1.0",
    }
    if pub_date is not None:
        doc["publication_date"] = pub_date
    return doc


def fetch_and_parse_urn(
    urn: str,
    manifest: dict[str, Any],
    cache_dir: Path | None = None,
) -> dict[str, Any]:
    """Fetch Senado XML + best full-text publication HTML for a LexML URN and normalize it."""
    xml_bytes = fetch_senado_urn_xml(urn, cache_dir=cache_dir)
    record_url = ET.fromstring(xml_bytes).findtext(".//identificacao/urlDocumento", "")
    resolved = urllib.parse.parse_qs(urllib.parse.urlsplit(record_url).query).get("urn", [])
    if resolved and resolved != [urn]:
        raise ValueError(f"Senado identity disagrees with requested URN {urn}: {resolved}")
    doc_id, id_binario, is_consolidated = select_senado_publication(xml_bytes)
    html_text: str | None = None
    pub_url = SENADO_URN_URL.format(urn=urn)
    capture_bytes: bytes = xml_bytes
    capture_media_type = "application/xml"
    capture_role = "act_record"

    if not is_consolidated and urn in CAMARA_CONSOLIDATED_FALLBACKS:
        camara_url = CAMARA_CONSOLIDATED_FALLBACKS[urn]
        html_text, capture_bytes = fetch_camara_html(camara_url, cache_dir=cache_dir)
        is_consolidated = True
        pub_url = camara_url
        capture_media_type = "text/html"
        capture_role = "consolidated_text"
    elif doc_id and id_binario:
        capture_bytes = fetch_senado_publication_bytes(doc_id, id_binario, cache_dir=cache_dir)
        html_text = _decode_publication(capture_bytes)
        pub_url = SENADO_PUB_URL.format(doc_id=doc_id, id_binario=id_binario)
        capture_media_type = "text/html"
        capture_role = "consolidated_text" if is_consolidated else "original_text"

    payload = {
        "urn": urn,
        "url": pub_url,
        "fetched_at": now_iso_utc(),
        "senado_xml": xml_bytes.decode("utf-8", errors="replace"),
    }
    return parse_senado_document(
        payload,
        manifest,
        html_override=html_text,
        consolidated_override=is_consolidated,
        capture_bytes=capture_bytes,
        capture_media_type=capture_media_type,
        capture_role=capture_role,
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
    if as_of < str(first_ver.get("effective_from", "")):
        return {
            "doc_id": doc.get("id"),
            "article": matched_art["number"],
            "as_of": as_of,
            "text": matched_art.get("text", first_ver.get("text", "")),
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
