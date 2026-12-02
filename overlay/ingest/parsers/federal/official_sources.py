from __future__ import annotations

import hashlib
import html as html_lib
import http.client
import re
import time
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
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

_ART_START_RE = re.compile(r"^Art\.\s*(\d+(?:-[A-Za-z]+)?)\s*(?:[ºo°\.]|$)", re.IGNORECASE)
_HEADING_RE = re.compile(
    r"^(LIVRO|T[ÍI]TULO|CAP[ÍI]TULO|SE[ÇC][ÃA]O|SUBSE[ÇC][ÃA]O|PARTE|PREÂMBULO|"
    r"DISPOSIÇÕES\s+(?:GERAIS|FINAIS|TRANSITÓRIAS|PRELIMINARES)|ATO\s+DAS\s+DISPOSIÇÕES)\b",
    re.IGNORECASE,
)
_BLOCK_TAGS = frozenset({"p", "div", "li", "h1", "h2", "h3", "h4", "h5", "h6", "tr"})
_SKIP_TAGS = frozenset({"script", "style", "noscript", "strike", "del", "s", "nav", "header", "footer"})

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


def extract_articles_from_html(html_text: str) -> tuple[str, list[dict[str, str]]]:
    """Parse statutory HTML into (full_text, articles[]) with number, text, and title_path."""
    parser = _ParagraphHTMLParser()
    parser.feed(html_text)
    parser.close()
    paragraphs = parser.finish()

    articles: list[dict[str, str]] = []
    heading_stack: list[str] = []
    current_art: dict[str, str] | None = None
    body_paragraphs: list[str] = []
    seen_first_article = False

    for para in paragraphs:
        art_match = _ART_START_RE.match(para)
        if art_match:
            seen_first_article = True
            if current_art is not None:
                articles.append(current_art)
            art_num = art_match.group(1).upper() if "-" in art_match.group(1) else art_match.group(1)
            current_art = {
                "number": art_num,
                "text": para,
            }
            if heading_stack:
                current_art["title_path"] = " > ".join(heading_stack)
            body_paragraphs.append(para)
            continue

        if _HEADING_RE.match(para) and len(para) <= 220:
            if para.upper().startswith(("LIVRO", "PARTE")):
                heading_stack = [para]
            elif para.upper().startswith("TÍTULO") or para.upper().startswith("TITULO"):
                heading_stack = heading_stack[:1] + [para] if heading_stack else [para]
            elif para.upper().startswith("CAPÍTULO") or para.upper().startswith("CAPITULO"):
                heading_stack = heading_stack[:2] + [para] if heading_stack else [para]
            else:
                heading_stack = heading_stack[:3] + [para] if heading_stack else [para]
            if seen_first_article:
                body_paragraphs.append(para)
            continue

        if current_art is not None:
            # Skip portal footer boilerplate if encountered after articles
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


def _looks_like_portal_chrome(para: str) -> bool:
    lower = para.lower()
    if lower.startswith(("voltar ao topo", "legislação federal - senado federal", "portal da câmara")):
        return True
    return "senado federal - praça dos três poderes" in lower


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
        except http.client.IncompleteRead as exc:
            if exc.partial and len(exc.partial) > 200:
                return exc.partial
            last_err = exc
        except (OSError, urllib.error.URLError) as exc:
            last_err = exc
        time.sleep(0.4 * (attempt + 1))
    assert last_err is not None
    raise last_err


def fetch_senado_urn_xml(urn: str, cache_dir: Path | None = None) -> bytes:
    cdir = resolve_cache_dir(cache_dir)
    key = hashlib.sha256(urn.encode("utf-8")).hexdigest()[:16]
    cache_file = cdir / f"senado_urn_{key}.xml"
    if cache_file.exists() and cache_file.stat().st_size > 0:
        return cache_file.read_bytes()

    url = SENADO_URN_URL.format(urn=urllib.request.quote(urn, safe=":;"))
    data = _fetch_bytes_with_retry(url)
    cache_file.write_bytes(data)
    return data


def fetch_senado_publication_html(
    doc_id: str,
    id_binario: str,
    cache_dir: Path | None = None,
) -> str:
    cdir = resolve_cache_dir(cache_dir)
    cache_file = cdir / f"senado_pub_{doc_id}_{id_binario}.html"
    if cache_file.exists() and cache_file.stat().st_size > 0:
        return cache_file.read_text(encoding="utf-8", errors="replace")

    url = SENADO_PUB_URL.format(doc_id=doc_id, id_binario=id_binario)
    data = _fetch_bytes_with_retry(url)
    text = data.decode("utf-8", errors="replace")
    cache_file.write_text(text, encoding="utf-8")
    return text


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

    for tipo_pref in ("REP", "PUB"):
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
    m = re.match(r"^(\d{2})/(\d{2})/(\d{4})$", raw.strip())
    if m:
        return f"{m.group(3)}-{m.group(2)}-{m.group(1)}"
    if DATE_RE.fullmatch(raw.strip()):
        return raw.strip()
    return None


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


def parse_senado_document(
    payload: dict[str, Any],
    manifest: dict[str, Any],
    *,
    html_override: str | None = None,
    consolidated_override: bool | None = None,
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

    title = (
        (ident.findtext("normaNome") if ident is not None else None)
        or str(payload.get("title") or "").strip()
        or f"{doc_type} {number}"
    ).strip()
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

    articles: list[dict[str, str]] = []
    full_text = ""
    if isinstance(html_body, str) and html_body.strip():
        full_text, articles = extract_articles_from_html(html_body)

    if not articles:
        is_consolidated = False
    if not full_text:
        full_text = ementa or title

    status = _derive_senado_status(doc_el) if doc_el is not None else "unknown"
    if not source_url:
        source_url = SENADO_URN_URL.format(urn=urn)

    fetched_at = str(payload.get("fetched_at") or "").strip() or now_iso_utc()

    return {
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
        "status": status,
        "licence": str(
            manifest.get("licence_note")
            or "Public Domain (Brazilian federal legislation, Lei 9.610/1998 Art. 8o IV)"
        ),
        "source_url": source_url,
        "fetched_at": fetched_at,
        "schema_version": "1.0.0",
    }


def fetch_and_parse_urn(
    urn: str,
    manifest: dict[str, Any],
    cache_dir: Path | None = None,
) -> dict[str, Any]:
    """Fetch Senado XML + best full-text publication HTML for a LexML URN and normalize it."""
    xml_bytes = fetch_senado_urn_xml(urn, cache_dir=cache_dir)
    doc_id, id_binario, is_consolidated = select_senado_publication(xml_bytes)
    html_text: str | None = None
    pub_url = SENADO_URN_URL.format(urn=urn)
    if doc_id and id_binario:
        html_text = fetch_senado_publication_html(doc_id, id_binario, cache_dir=cache_dir)
        pub_url = SENADO_PUB_URL.format(doc_id=doc_id, id_binario=id_binario)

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
    )
