"""Resolve municipal texts from the Prefeitura and Câmara's original publications."""
from bisect import bisect_right
from collections.abc import Callable
from email.utils import parsedate_to_datetime
import gzip
import hashlib
import os
from pathlib import Path
from tempfile import NamedTemporaryFile
import re
import time
from threading import Lock
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit

from overlay.ingest.core.store import now_iso_utc
from overlay.ingest.parsers.sp_municipal import parser


class Captures:
    """Persist exact HTTP entity bytes during one inventory snapshot."""

    def __init__(self, directory: Path, fetch: Callable[[str], bytes]):
        self.directory = directory
        self.fetch = fetch
        self.cooldowns = {}
        self.lock = Lock()

    def _download(self, url):
        host = urlsplit(url).hostname
        for attempt in range(3):
            while True:
                with self.lock:
                    wait = self.cooldowns.get(host, 0) - time.monotonic()
                if wait <= 0:
                    break
                time.sleep(wait)
            try:
                return self.fetch(url)
            except (OSError, parser.IncompleteInventoryError) as exc:
                cause = exc.__cause__ or exc
                delay = 2 ** attempt
                if isinstance(cause, HTTPError):
                    if cause.code not in {408, 429, 500, 502, 503, 504}:
                        raise
                    retry = cause.headers.get("Retry-After") if cause.headers else None
                    if retry:
                        try:
                            delay = max(delay, int(retry))
                        except ValueError:
                            try:
                                delay = max(delay, parsedate_to_datetime(retry).timestamp() - time.time())
                            except (TypeError, ValueError, OverflowError):
                                pass
                elif not isinstance(cause, (URLError, TimeoutError, ConnectionError)):
                    raise
                with self.lock:
                    self.cooldowns[host] = max(self.cooldowns.get(host, 0), time.monotonic() + delay)
                if attempt == 2:
                    raise

    def path(self, url: str) -> Path:
        key = hashlib.sha256(url.encode()).hexdigest()
        return self.directory / key[:2] / (key + ".gz")

    def read(self, url: str) -> bytes:
        path = self.path(url)
        directory = path.parent
        if path.exists():
            return gzip.decompress(path.read_bytes())
        data = self._download(url)
        directory.mkdir(exist_ok=True, parents=True)
        # Multiple IDs may refer to the same publication.
        with NamedTemporaryFile(dir=directory, delete=False) as temp:
            temp.write(gzip.compress(data, compresslevel=1, mtime=0))
        try:
            os.link(temp.name, path)
        except FileExistsError:
            # A second process fetched this URL concurrently. Both documents must
            # cite the same bytes retained for this immutable snapshot.
            return gzip.decompress(path.read_bytes())
        finally:
            Path(temp.name).unlink(missing_ok=True)
        return data


def published_number(row):
    # Older CADLEM slugs include the issuing office; the indexed heading has
    # the actual number. Keep its existing ID for references from the census.
    match = re.search(r"\bN[º°o.]\s*([0-9.]+)", row.get("title", ""), re.I)
    return match.group(1).replace(".", "") if match else row["number"]


def archive_url(row):
    number = published_number(row)
    if not number.isdigit():
        return None
    year = row["date"][:4]
    directories = {
        "decreto.lei": f"decretoslei/DLEI{int(number):04d}-{year}.pdf",
        "emenda": f"emendasleiorganica/E{number}{year[-2:]}.pdf",
        "lei": f"leis/L{number}.pdf",
        "decreto": f"decretos/D{number}.pdf",
    }
    path = directories.get(row["doc_type"])
    return f"https://www.saopaulo.sp.leg.br/iah/fulltext/{path}" if path else None


def pdf_heading(text):
    header = parser._clean_text(text[:1200])
    header = re.sub(r"^(DECRETO-LEI|DECRETO|LEI)!\s+(?=N)", r"\1 ", header, flags=re.I)
    header = re.sub(r"(?i)\bN[.º°o0\s]+(?=\d)", "Nº ", header)
    return parser._metadata_from_heading(header)


_SHORT_TITLE = re.compile(r"^[ \t]*(DECRETO-LEI|DECRETO|LEI)\s+N[.º°o\s]*([0-9][0-9.]*)[ \t.]*$", re.I)
_ISSUER_DATE = re.compile(
    r"(?:Pa[çc]o da C[âa]mara|Intend[êe]ncia.{0,100}?da C[âa]mara)"
    r".{0,80}?(?:S\.|S[ãa]o)\s+Paulo[.,\s]+(\d{1,2})\s+de\s+([a-zç]+)\s+de\s+(\d{4})",
    re.I | re.S)


def printed_number_and_closing(pages, alternative_title=""):
    """Nineteenth-century São Paulo acts give the number in the title and date at signature."""
    if not pages:
        return None
    title = None
    for source in (pages[0], alternative_title):
        for line in source.strip().splitlines()[:4]:
            if match := _SHORT_TITLE.fullmatch(line):
                title = (match[1].lower().replace("-", "."), match[2].replace(".", ""), line.strip())
                break
        if title:
            break
    if not title:
        return None
    for page in pages:
        for line in page.splitlines():
            if (match := _SHORT_TITLE.fullmatch(line)) and match[2].replace(".", "") != title[1]:
                return None
    tail = re.sub(r"-\s*\n\s*", "", pages[-1][-2000:])
    signed = list(_ISSUER_DATE.finditer(tail))
    if len(signed) != 1:
        return None
    match = signed[0]
    date = parser._parse_pt_date(*match.groups())
    if not date or not re.search(r"Intendente|Secret[áa]rio|Registrad[ao]|Presidente", tail[match.end():], re.I):
        return None
    return (title[0], title[1], date), {"printed_number_line": title[2], "printed_issuer_closing": match.group().strip()}


TITLE_LINE = re.compile(r"(?m)^[ \t]*(?:DECRETO(?:[- ]LEI)?|LEI(?: COMPLEMENTAR)?|EMENDA(?: À LEI ORGÂNICA)?)"
                        r"[ \t]+(?:N[.º°oO,0\s]*|(?=\d))[ \t]*\d")


def signed_closing(text, row, catalogue):
    """An official signed closing independently repeats a damaged year in an OCR title."""
    if not catalogue or not catalogue.get("catalogue_url") or len(list(TITLE_LINE.finditer(text))) != 1:
        return None
    heading = pdf_heading(text)
    if not heading or heading[:2] != (row["doc_type"], published_number(row)):
        return None
    expected = catalogue.get("camara_date", row["date"])
    if heading[2] == expected or heading[2][4:] != expected[4:]:
        return None
    pattern = (r"(?im)^Prefeitura (?:Municipal|do Munic[íi]pio) de S[ãa]o Paulo,?\s+"
               r"(\d{1,2}) de ([a-zç]+) de (\d{4})[^\n]*")
    matches = list(re.finditer(pattern, text))
    if len(matches) != 1:
        return None
    sign = matches[0]
    if (parser._parse_pt_date(*sign.groups()) != expected
            or not re.search(r"(?im)^O Prefeito\b", text[sign.end():sign.end()+400])):
        return None
    return {"date": expected, "quote": sign.group().strip(), "whole_page_heading_date": heading[2]}


def isolate_act(source_text, row, catalogue=None):
    accepted_dates = {row["date"]}
    if catalogue and catalogue.get("camara_date"):
        accepted_dates.add(catalogue["camara_date"])
    expected = (row["doc_type"], published_number(row))
    titles = [(m.start(), pdf_heading(source_text[m.start():m.start()+280])) for m in TITLE_LINE.finditer(source_text)]
    matches = [i for i, (_, identity) in enumerate(titles) if identity and identity[:2] == expected
               and identity[2] in accepted_dates]
    if not matches:
        identity = pdf_heading(source_text)
        if signed_closing(source_text, row, catalogue):
            return source_text.strip()
        if not titles and identity and identity[:2] == expected and identity[2] in accepted_dates:
            return source_text
        if len(titles) > 1 or identity or not catalogue:
            raise ValueError("PDF heading does not establish inventory identity")
        return source_text
    index = matches[0]
    start = titles[index][0]
    for offset, next_id in titles[index+1:]:
        if next_id and next_id[:2] == expected and next_id[2] in accepted_dates:
            continue
        if (next_id and next_id[0] == expected[0] and next_id[1].isdigit() and expected[1].isdigit()
                and int(next_id[1]) == int(expected[1]) + 1 and next_id[2] >= min(accepted_dates)):
            return source_text[start:offset].strip()
        raise ValueError("Cannot establish act boundaries around another publication heading")
    return source_text[start:].strip()


ARTICLE = re.compile(r"(?im)^\s*Art(?:igo|[.,])?\s*([1-9]\d*(?:-[A-Z])?|[lI](?=[.º°])|[úu]nico)(?=[\s.º°o-]|,[º°])")


def article_number(match):
    token = match.group(1).casefold()
    if token in {"unico", "único"}:
        return "único"
    return "1" if token in {"i", "l"} else match.group(1)


def pdf_document(row, manifest, pages, url, data, *, catalogue=None):
    watermark = re.compile(r"(?im)^.*?Câmara Municipal de São Paulo\s*/\s*SGP\s*/.*$")
    readable = [watermark.sub("", text).strip() for text in pages]
    if not readable or any(len(re.findall(r"\w+", page)) < 4 for page in readable):
        raise ValueError("PDF page has no usable text layer")
    complete_pages = "\n\n".join(readable)
    source_text = isolate_act(complete_pages, row, catalogue)
    start = complete_pages.index(source_text)
    offsets = []
    position = 0
    for page in readable:
        offsets.append(position)
        position += len(page) + 2
    signature = signed_closing(complete_pages, row, catalogue)
    page_range = {"first": bisect_right(offsets, start),
                  "last": bisect_right(offsets, start + len(source_text) - 1), "total": len(readable)}
    header = parser._clean_text(source_text[:1200])
    marks = list(ARTICLE.finditer(source_text))
    if not marks:
        raise ValueError("PDF has no identifiable statutory article")
    articles = []
    for i, mark in enumerate(marks):
        end = marks[i + 1].start() if i + 1 < len(marks) else len(source_text)
        articles.append({"number": article_number(mark),
                         "text": source_text[mark.start():end].strip(), "history": "unavailable"})
    retrieved = now_iso_utc()
    return {**row, **({"printed_signature": signature} if signature else {}), "number": published_number(row), "title": row.get("title") or header, "jurisdiction": parser.JURISDICTION,
            "text": source_text, "articles": articles, "availability": "full_text", "source_page_range": page_range,
            "consolidated": False, "status": "unknown", "licence": manifest["licence_note"],
            "source_url": url, "schema_version": "1.1.0", "fetched_at": retrieved,
            "capture": {"sha256": hashlib.sha256(data).hexdigest(), "media_type": "application/pdf",
                        "role": "original_text", "retrieved_at": retrieved}}


def prefeitura_urls(row):
    origin = urlsplit(row["source_url"])
    if origin.hostname != "legislacao.prefeitura.sp.gov.br" or origin.scheme != "https":
        raise ValueError("Expected an HTTPS Prefeitura inventory link")
    path = origin.path.rstrip("/")
    if path.endswith("/consolidado"):
        path = path.removesuffix("/consolidado")
    slug = path.rsplit("/", 1)[-1]
    if not slug or not re.fullmatch(r"[\w.%-]+", slug):
        raise ValueError("Invalid Prefeitura act permalink")
    return f"{parser.DEFAULT_BASE_URL}/{slug}/consolidado", f"{parser.DEFAULT_BASE_URL}/leis/{slug}"


def resolve(row, manifest, captures):
    errors = []
    detail = None
    for url in prefeitura_urls(row):
        try:
            data = captures.read(url)
            if "/leis/" in url:
                detail = (url, data)
            doc = parser._parse_html_document(data, manifest, source_url=url)
            if doc and doc["id"] == row["id"] and doc["availability"] == "full_text" and doc["articles"]:
                if not doc["consolidated"]:
                    doc["status"] = "unknown"
                return doc
            errors.append(f"{url}: missing text or conflicting identity")
        except (OSError, ValueError, parser.IncompleteInventoryError) as exc:
            errors.append(f"{url}: {exc}")

    url = archive_url(row)
    if url:
        from overlay.ingest.parsers.sp_municipal import archive, pdf_text
        try:
            evidence = None
            try:
                data = captures.read(url)
                if not data.startswith(b"%PDF-"):
                    raise ValueError("response is not a PDF")
            except (OSError, ValueError, parser.IncompleteInventoryError) as exc:
                errors.append(f"{url}: {exc}")
                url, evidence = archive.lookup(row, published_number(row), captures, detail=detail, any_year=True)
                data = captures.read(url)
                if not data.startswith(b"%PDF-"):
                    raise ValueError("catalogued original is not a PDF")
            catalogue = None
            if evidence:
                catalogue = archive.prove(row, published_number(row), url, data, captures, evidence=evidence)
            methods = [("Portuguese OCR", pdf_text.scanned)]
            if not pdf_text.has_hidden_ocr(data):
                methods.insert(0, ("embedded_text", pdf_text.embedded))
            for method, extract in methods:
                try:
                    if method == "Portuguese OCR" and not catalogue:
                        try:
                            catalogue = archive.prove(row, published_number(row), url, data, captures, detail=detail)
                        except Exception as exc:
                            errors.append(f"Câmara identity: {exc}")
                    if method == "Portuguese OCR":
                        pages = extract(data, cache_dir=captures.directory.parent / "transcriptions")
                    else:
                        pages = extract(data)
                    printed = pdf_heading(pages[0]) if pages else None
                    header_evidence = None
                    if not printed and pages:
                        alternative = pdf_text.embedded(data) if method == "Portuguese OCR" else []
                        early = printed_number_and_closing(pages, alternative[0] if alternative else "")
                        if early:
                            printed, header_evidence = early
                    if method == "Portuguese OCR" and not catalogue and not printed:
                        header = pdf_text.scanned_heading(data)
                        printed = pdf_heading(header)
                        if printed and printed[:2] == (row["doc_type"], published_number(row)):
                            header_evidence = {"heading_recipe": "Portuguese OCR 3600px top quarter, psm 6",
                                               "heading_text": header.strip()}
                    if not catalogue and printed and printed[:2] == (row["doc_type"], published_number(row)) and printed[2] != row["date"]:
                        try:
                            scoped = isolate_act("\n\n".join(pages), row, {"camara_date": printed[2]})
                            catalogue = archive.prove(row, published_number(row), url, data, captures,
                                                     detail=detail, pdf_identity=printed, printed_text=scoped,
                                                     any_year=printed[2][:4] != row["date"][:4])
                        except (OSError, ValueError, parser.IncompleteInventoryError) as exc:
                            errors.append(f"Câmara and PDF identity: {exc}")
                    if not catalogue and printed == (
                            row["doc_type"], published_number(row), row["date"]):
                        catalogue = archive.retain(row, url, data, captures, {
                            "identity_method": ("printed_number_and_issuer_date" if header_evidence and
                                                "printed_issuer_closing" in header_evidence else "official_pdf_heading"),
                            "heading_transcription": method})
                    if catalogue and header_evidence:
                        catalogue.update(header_evidence)
                        archive.save_receipt(captures, "facsimiles", catalogue)
                    doc = pdf_document(row, manifest, pages, url, data, catalogue=catalogue)
                    if catalogue:
                        doc["original_facsimile"] = catalogue
                    doc["transcription"] = {"method": method, "pages": len(pages)}
                    doc["transcription"]["quality"] = ("machine_transcription_unreviewed" if method == "Portuguese OCR"
                                                       else "publisher_text_layer_unreviewed")
                    return doc
                except Exception as exc:
                    errors.append(f"{url} ({method}): {exc}")
        except (OSError, ValueError, parser.IncompleteInventoryError) as exc:
            errors.append(f"{url}: {exc}")
    if detail:
        from overlay.ingest.parsers.sp_municipal import archive
        try:
            locator = archive.publication_locator(row, detail, captures)
            if locator:
                errors.append(f"Prefeitura publication reference: {locator}")
        except (OSError, ValueError, parser.IncompleteInventoryError) as exc:
            errors.append(f"Prefeitura publication reference: {exc}")
    raise ValueError(" | ".join(errors))
