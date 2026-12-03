"""Link a Câmara facsimile to the dated act in its official bibliographic record."""
from datetime import date
from html.parser import HTMLParser
import hashlib
import json
from pathlib import Path
import re
from tempfile import NamedTemporaryFile
from urllib.parse import urlencode, urljoin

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


def prove(row, number, pdf_url, data, captures):
    kind = TYPES[row["doc_type"]]
    fields = [("IsisScript", "iah.xis"), ("base", "legis"), ("lang", "pt"),
              ("form", "A"), ("hits", "10"), ("nextAction", "search")]
    for connector, value, index in (
        ("init", kind, "^nTn^LTipo de norma^x/5^yDATABASE"),
        ("and", number, "^nNn^LNúmero da norma^x/6^yDATABASE"),
        ("and", row["date"][:4], "^nDn^LAno da norma^x/10^yDATABASE"),
    ):
        fields.extend([("conectSearch", connector), ("exprSearch", value), ("indexSearch", index)])
    url = HOST + "/cgi-bin/wxis.bin/iah/scripts/?" + urlencode(fields)
    record = captures.read(url)
    links = OriginalLinks()
    try:
        html = record.decode("utf-8")
    except UnicodeDecodeError:
        html = record.decode("cp1252", errors="replace")
    links.feed(html)
    day = date.fromisoformat(row["date"]).strftime("%d/%m/%Y")
    identity = re.compile(rf"^{re.escape(kind)}\s+N[º°.]\s*([\d.]+)\s+{day}(?:\s|\()", re.I)
    for label, href in links.links:
        match = identity.match(label)
        if href == pdf_url and match and match[1].replace(".", "") == number:
            break
    else:
        raise ValueError("Câmara catalogue does not confirm the dated original PDF")
    from io import BytesIO
    from pypdf import PdfReader
    pages = len(PdfReader(BytesIO(data)).pages)
    if not pages:
        raise ValueError("No original PDF pages")
    source_key = hashlib.sha256(pdf_url.encode()).hexdigest()
    receipt = {"id": row["id"], "source_url": pdf_url, "media_type": "application/pdf",
               "pages": pages, "sha256": hashlib.sha256(data).hexdigest(),
               "capture_path": f"captures/{source_key[:2]}/{source_key}.gz",
               "catalogue_url": url, "catalogue_sha256": hashlib.sha256(record).hexdigest()}
    key = hashlib.sha256(row["id"].encode()).hexdigest()
    directory = captures.directory.parent / "facsimiles" / key[:2]
    directory.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(mode="w", dir=directory, delete=False) as tmp:
        json.dump(receipt, tmp)
    Path(tmp.name).replace(directory / (key + ".json"))
    return receipt
