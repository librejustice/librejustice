"""Link a Câmara facsimile to the dated act in its official bibliographic record."""
from datetime import date, datetime
import fcntl
from html import unescape
import unicodedata
from html.parser import HTMLParser
import hashlib
import json
from pathlib import Path
import re
from tempfile import NamedTemporaryFile
from urllib.parse import urlencode, urljoin, urlsplit

HOST = "https://www.saopaulo.sp.leg.br"
TYPES = {"decreto.lei": "DECRETO-LEI", "lei": "LEI", "decreto": "DECRETO",
         "emenda": "EMENDA À LEI ORGÂNICA"}


class OriginalLinks(HTMLParser):
    def __init__(self):
        super().__init__()
        self.cell = None
        self.anchor = None
        self.links = []

    def handle_starttag(self, tag, attrs):
        if tag == "td":
            self.cell = []
        elif tag == "a" and self.cell is not None:
            self.anchor = (dict(attrs).get("href", ""), [])

    def handle_data(self, data):
        if self.cell is not None:
            self.cell.append(data)
        if self.anchor is not None:
            self.anchor[1].append(data)

    def handle_endtag(self, tag):
        if tag == "a" and self.anchor is not None:
            href, label = self.anchor
            if "".join(label).strip().lower() == "texto original":
                self.links.append((" ".join("".join(self.cell).split()), urljoin(HOST, href)))
            self.anchor = None
        if tag == "td":
            self.cell = self.anchor = None


def normalized_summary(value):
    plain = unescape(re.sub(r"<[^>]+>", " ", value))
    plain = unicodedata.normalize("NFKD", plain.casefold())
    return " ".join(re.findall(r"[a-z0-9]+", "".join(c for c in plain if not unicodedata.combining(c))))


_FUNCTION_WORDS = {"a", "as", "o", "os", "e", "de", "da", "das", "do", "dos", "em", "no", "na",
                   "para", "um", "uma", "que", "sobre", "dispoe", "autoriza", "institui", "altera", "aprova",
                   "outras", "providencias"}


def _printed_subject_witness(first, second, body):
    """Match the longer catalogue subject in the printed act, including its extra particulars."""
    def terms(text):
        return [t for t in text.split() if t not in _FUNCTION_WORDS]
    short, long = sorted((terms(first), terms(second)), key=len)
    if len(short) < 2 or len(long) < 5 or len(set(long) - set(short)) < 2 or long[:len(short)] != short:
        return None
    printed = terms(normalized_summary(body))
    for i, term in enumerate(printed):
        if term != long[0]:
            continue
        found = 1
        for j in range(i + 1, min(len(printed), i + 100)):
            if printed[j] == long[found]:
                found += 1
                if found == len(long):
                    return " ".join(printed[i:j+1])
    return None


def lookup(row, number, captures, *, detail=None, expected_url=None, any_year=False, pdf_identity=None, printed_text=""):
    kind = TYPES[row["doc_type"]]
    fields = [("IsisScript", "iah.xis"), ("base", "legis"), ("lang", "pt"),
              ("form", "A"), ("hits", "10"), ("nextAction", "search")]
    criteria = [
        ("init", kind, "^nTn^LTipo de norma^x/5^yDATABASE"),
        ("and", number, "^nNn^LNúmero da norma^x/6^yDATABASE"),
    ]
    if not any_year:
        criteria.append(("and", row["date"][:4], "^nDn^LAno da norma^x/10^yDATABASE"))
    for connector, value, index in criteria:
        fields.extend([("conectSearch", connector), ("exprSearch", value), ("indexSearch", index)])
    url = HOST + "/cgi-bin/wxis.bin/iah/scripts/?" + urlencode(fields)
    record = captures.read(url)
    links = OriginalLinks()
    try:
        html = record.decode("utf-8")
    except UnicodeDecodeError:
        html = record.decode("cp1252", errors="replace")
    links.feed(html)
    identity = re.compile(rf"^{re.escape(kind)}\s+N[º°.]\s*([\d.]+)\s+(\d{{2}}/\d{{2}}/\d{{4}})(?:\s|\()", re.I)
    discrepancies = {}
    for label, href in links.links:
        match = identity.match(label)
        target = urlsplit(href)
        if (target.scheme != "https" or target.netloc != urlsplit(HOST).netloc
                or not target.path.startswith("/iah/fulltext/") or not target.path.lower().endswith(".pdf")):
            continue
        if (expected_url and href != expected_url) or not match or match[1].replace(".", "") != number:
            continue
        official_date = datetime.strptime(match[2], "%d/%m/%Y").date()
        listed_date = date.fromisoformat(row["date"])
        if official_date != listed_date:
            # Historical publishers sometimes index signing and publication on different
            # days. Equivalent type and number alone cannot resolve this discrepancy.
            printed_confirms = pdf_identity == (row["doc_type"], number, official_date.isoformat())
            if not detail or len(links.links) != 1:
                continue
            if abs((listed_date - official_date).days) > 7 and (not printed_confirms
                    or abs(listed_date.year - official_date.year) > 1):
                continue
            detail_url, detail_bytes = detail
            detail_matches = re.findall(r'<div[^>]*class="[^"]*\bbx-ementa\b[^"]*"[^>]*>(.*?)</div>',
                                     detail_bytes.decode("utf-8", errors="replace"), re.S | re.I)
            library_match = re.search(r'>Ementa:</td>\s*<td[^>]*>.*?</td>\s*<td[^>]*>(.*?)</td>',
                                      html, re.I | re.S)
            if not detail_matches or not library_match:
                continue
            subject = normalized_summary(library_match[1])
            distinctive = set(subject.split()) - _FUNCTION_WORDS
            if len(distinctive) < 2:
                continue
            subjects = [normalized_summary(part) for part in detail_matches]
            bare = lambda text: re.sub(r"\bsobre (?:a|o|as|os) ", "sobre ", text)
            equivalent = next((s for s in subjects if bare(s) == bare(subject)), None)
            reason = "same_subject"
            witness = None
            if not equivalent and printed_confirms:
                # The printed heading independently confirms the date and identity
                # when the two catalogue headings inflect these nouns differently.
                inflections = {"vias": "via", "publicas": "publica", "imoveis": "imovel", "bens": "bem",
                               "terrenos": "terreno", "sto": "santo", "sta": "santa", "municipaes": "municipais",
                               "apropriados": "apropriado"}
                def inflected(text):
                    text = re.sub(r"\b(leis|decretos|atos) n(?:s|os)? (?=\d)", r"\1 ", bare(text))
                    return [inflections.get(term, term) for term in text.split()]
                equivalent = next((s for s in subjects if inflected(s) == inflected(subject)), None)
                reason = "subject_inflection_and_printed_heading"
                if not equivalent and printed_text:
                    for candidate in subjects:
                        witness = _printed_subject_witness(candidate, subject, printed_text)
                        if witness:
                            equivalent = candidate
                            reason = "catalogue_subject_details_in_printed_act"
                            break
            if not equivalent:
                continue
            discrepancies = {"prefeitura_date": row["date"], "camara_date": official_date.isoformat(),
                             "prefeitura_ementa": equivalent, "camara_ementa": subject, "subject_match": reason,
                             "prefeitura_url": detail_url, "prefeitura_sha256": hashlib.sha256(detail_bytes).hexdigest()}
            if witness:
                discrepancies["normalized_printed_witness"] = witness
            if equivalent == subject:
                discrepancies["matched_ementa"] = subject
        break
    else:
        raise ValueError("Câmara catalogue does not confirm the dated original PDF")
    return href, {**discrepancies, "catalogue_url": url, "catalogue_sha256": hashlib.sha256(record).hexdigest()}


def prove(row, number, pdf_url, data, captures, *, detail=None, evidence=None, pdf_identity=None, printed_text="", any_year=False):
    if evidence is None:
        _, evidence = lookup(row, number, captures, detail=detail, expected_url=pdf_url, pdf_identity=pdf_identity, printed_text=printed_text, any_year=any_year)
    return retain(row, pdf_url, data, captures, {"identity_method": "camara_catalogue", **evidence})


def retain(row, pdf_url, data, captures, evidence):
    from io import BytesIO
    from pypdf import PdfReader
    pages = len(PdfReader(BytesIO(data)).pages)
    if not pages:
        raise ValueError("No original PDF pages")
    source_key = hashlib.sha256(pdf_url.encode()).hexdigest()
    receipt = {"id": row["id"], "source_url": pdf_url, "media_type": "application/pdf",
               "pages": pages, "sha256": hashlib.sha256(data).hexdigest(),
               "capture_path": f"captures/{source_key[:2]}/{source_key}.gz",
               **evidence}
    save_receipt(captures, "facsimiles", receipt)
    return receipt


def save_receipt(captures, category, receipt):
    key = hashlib.sha256(receipt["id"].encode()).hexdigest()
    directory = captures.directory.parent / category / key[:2]
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / (key + ".json")
    with (directory / ".publish.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if category == "facsimiles" and path.is_file():
            previous = json.loads(path.read_text())
            if previous["sha256"] == receipt["sha256"]:
                receipt = {**previous, **receipt}
                if "catalogue_url" in receipt:
                    receipt["identity_method"] = "camara_catalogue"
            else:
                # Keep the first independently identified original and retain other
                # original editions with their own source URL and digest.
                alternatives = {r["sha256"]: r for r in previous.get("alternate_originals", [])}
                alternatives[receipt["sha256"]] = receipt
                receipt = {**previous, "alternate_originals": list(alternatives.values())}
        with NamedTemporaryFile(mode="w", dir=directory, delete=False) as tmp:
            json.dump(receipt, tmp)
        Path(tmp.name).replace(path)


def publication_locator(row, detail, captures):
    from overlay.ingest.parsers.sp_municipal import parser
    page_url, original = detail
    slug = urlsplit(page_url).path.rstrip("/").rsplit("/", 1)[-1]
    pattern = rf"""href=["'](/{re.escape(slug)}/detalhe/[0-9a-f]+)["']"""
    match = re.search(pattern, original.decode("utf-8", errors="replace"), re.I)
    if not match:
        return
    url = urljoin(page_url, match[1])
    data = captures.read(url)
    page = parser._ActHTMLParser()
    page.feed(data.decode("utf-8", errors="replace"))
    page.close()
    if not page.detail_rows.get("Fonte"):
        return
    capture_key = hashlib.sha256(url.encode()).hexdigest()
    receipt = {"id": row["id"], "source_url": url, "media_type": "text/html",
               "sha256": hashlib.sha256(data).hexdigest(), "source_fields": page.detail_rows,
               "capture_path": f"captures/{capture_key[:2]}/{capture_key}.gz"}
    save_receipt(captures, "locators", receipt)
    return url
