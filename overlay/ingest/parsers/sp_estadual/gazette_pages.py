"""Archive the original pages offered by the São Paulo gazette issue viewer."""
from datetime import datetime, timezone
import gzip
import hashlib
from html.parser import HTMLParser
import json
from urllib.parse import urljoin, urlsplit

from .acquire import atomic_gzip, fetch_bytes

VIEWER = "dobuscadireta.imprensaoficial.com.br"
PUBLISHER = "www.imprensaoficial.com.br"


class PublicationPage(HTMLParser):
    def __init__(self, base):
        super().__init__()
        self.base = base
        self.links = []
        self.multiple = None
        self.cells = []
        self.cell = None

    def handle_starttag(self, tag, attrs):
        if tag == "tr":
            self.cells = []
        if tag == "td":
            self.cell = []
        if tag != "iframe":
            return
        address = urlsplit(urljoin(self.base, dict(attrs).get("src", "")))
        path = address.path.lower()
        url = address._replace(scheme="https").geturl()
        if address.hostname == VIEWER and path == "/multiplosresultados.aspx":
            self.multiple = url
        elif ((address.hostname == PUBLISHER and path.endswith("/gatewaypdf.aspx"))
              or (address.hostname == VIEWER and path == "/pdf/renderizadorpdf.aspx")):
            self.links.append((self.cells[0] if self.cells else None, url))

    def handle_data(self, text):
        if self.cell is not None:
            self.cell.append(text)

    def handle_endtag(self, tag):
        if tag == "td" and self.cell is not None:
            self.cells.append(" ".join("".join(self.cell).split()))
            self.cell = None


def get_publications(root, url, fetch=fetch_bytes):
    viewer = urlsplit(url)
    if viewer.hostname != VIEWER:
        raise ValueError("unsupported_gazette_viewer")
    url = viewer._replace(scheme="https").geturl()
    key = hashlib.sha256(url.encode()).hexdigest()
    meta = root / "gazette" / key[:2] / (key + ".json.gz")
    if meta.exists():
        with gzip.open(meta) as f:
            previous = json.load(f)
        return [(item, gzip.decompress((root / "blobs" / item["sha"][:2] / (item["sha"] + ".gz")).read_bytes()))
                for item in previous.get("candidates", [previous])]
    landing = fetch(url)
    page = PublicationPage(url)
    page.feed(landing.decode("utf-8", "replace"))
    atomic_gzip(meta.with_suffix(".html.gz"), landing)
    selector_sha = None
    selector_url = page.multiple
    if selector_url:
        selector = fetch(selector_url)
        selector_sha = hashlib.sha256(selector).hexdigest()
        atomic_gzip(meta.with_suffix(".editions.html.gz"), selector)
        page = PublicationPage(selector_url)
        page.feed(selector.decode("utf-8", "replace"))
    if not page.links:
        raise ValueError("gazette_page_has_no_pdf")
    result = []
    for sequence, (edition, link) in enumerate(page.links):
        link_id = hashlib.sha256(link.encode()).hexdigest()
        receipt = root / "gazette" / "downloads" / link_id[:2] / (link_id + ".json.gz")
        if receipt.exists():
            saved = json.loads(gzip.decompress(receipt.read_bytes()))
            sha, fetched = saved["sha"], saved["fetched"]
            raw = gzip.decompress((root / "blobs" / sha[:2] / (sha + ".gz")).read_bytes())
        else:
            raw = fetch(link)
            if not raw.startswith(b"%PDF-"):
                raise ValueError("gazette_response_is_not_pdf")
            sha = hashlib.sha256(raw).hexdigest()
            fetched = datetime.now(timezone.utc).isoformat()
            atomic_gzip(root / "blobs" / sha[:2] / (sha + ".gz"), raw)
            atomic_gzip(receipt, json.dumps({"url": link, "sha": sha, "fetched": fetched}).encode())
        item = {"viewer_url": url, "pdf_url": link, "sha": sha, "fetched": fetched,
                "viewer_sha": hashlib.sha256(landing).hexdigest(), "edition": edition, "sequence": sequence}
        if selector_url:
            item.update(selector_url=selector_url, selector_sha=selector_sha)
        result.append((item, raw))
    atomic_gzip(meta, json.dumps({"candidates": [item for item, _ in result]}).encode())
    return result


def candidate_files(db, act_id):
    row = db.execute("SELECT sources FROM gazette_candidates WHERE id=?", (act_id,)).fetchone()
    if not row:
        return []
    return [{"url": item["pdf_url"], "sha256": item["sha"], "retrieved_at": item["fetched"],
             "media_type": "application/pdf", "file": f"blobs/{item['sha'][:2]}/{item['sha']}.gz",
             "sequence": item["sequence"], "edition": item["edition"], "viewer_url": item["viewer_url"],
             "selector_url": item.get("selector_url"), "scope": "gazette_candidate_page", "status": "archived_candidate"}
            for item in json.loads(row[0])]
