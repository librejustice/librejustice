"""Discover alternate Câmara annexes using links in the act's canonical LexML record."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from html.parser import HTMLParser
import json
from pathlib import Path
import re
from urllib.parse import urljoin, urlsplit

from .annexes import acquire, blob, digest
from .annex_text import extract


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []

    def handle_starttag(self, name, attrs):
        href = dict(attrs).get("href")
        if name == "a" and href:
            self.links.append(href)


def links(raw):
    parser = Links()
    parser.feed(raw.decode("utf-8", errors="replace"))
    return parser.links


def camara(link):
    path = urlsplit(link)
    if path.hostname in {"www2.camara.gov.br", "www2.camara.leg.br"} and path.path.startswith("/legin/fed/"):
        return "https://www2.camara.leg.br" + path.path
    return None


def collect(archive, identifier):
    body = {"id": identifier, "sources": [], "assets": [], "errors": []}

    def visit(url):
        raw, media = acquire(url)
        body["sources"].append(dict(source_url=url, media_type=media, **blob(archive, raw)))
        return raw

    try:
        lexml = visit("https://www.lexml.gov.br/urn/" + identifier)
        catalogues = {camara(url) for url in links(lexml) if camara(url) and "-norma-" in url}
        if not catalogues:
            body["errors"].append("no_camara_catalogue")
        for catalogue in sorted(catalogues):
            evidence = visit(catalogue)
            # Câmara names attachment files after the act, preserving its record key.
            prefix = catalogue.rsplit("-norma-", 1)[0] + "-"
            for href in links(evidence):
                asset_url = urljoin(catalogue, href)
                if not asset_url.startswith(prefix) or not re.search(r"anex[oa]|tabela|mapa", asset_url[len(prefix):], re.I):
                    continue
                raw, media = acquire(asset_url)
                item = dict(source_url=asset_url, media_type=media, **blob(archive, raw))
                body["assets"].append(item)
                machine = extract(raw, media)
                if machine:
                    item["machine_transcription"] = blob(archive, machine.encode())
    except Exception as error:
        body["errors"].append(str(error))
    return body


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipts", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--retry", action="store_true")
    args = parser.parse_args()
    state = args.archive / "alternative-sources"
    state.mkdir(parents=True, exist_ok=True)

    def capture(identifier):
        path = state / (digest(identifier.encode()) + ".json")
        if path.exists() and not args.retry:
            return
        result = collect(args.archive, identifier)
        temp = path.with_suffix(".tmp")
        temp.write_text(json.dumps(result, ensure_ascii=False))
        temp.replace(path)

    with args.receipts.open() as src, ThreadPoolExecutor(max_workers=args.workers) as pool:
        identifiers = [r["id"] for r in map(json.loads, src) if r["status"] == "unresolved"]
        list(pool.map(capture, identifiers))


if __name__ == "__main__":
    main()
