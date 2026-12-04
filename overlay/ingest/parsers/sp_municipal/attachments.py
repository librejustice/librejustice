"""Archive municipality-hosted annexes linked by the official act and PDE index."""
import argparse
from contextlib import closing
import hashlib
from html.parser import HTMLParser
import json
import mimetypes
from pathlib import Path
import re
import sqlite3
import time
import zlib
from tempfile import NamedTemporaryFile
from urllib.parse import quote, unquote, urljoin, urlsplit, urlunsplit

from overlay.ingest.parsers.sp_municipal import full_text, parser

PDE_INDEX = "https://gestaourbana.prefeitura.sp.gov.br/marco-regulatorio/plano-diretor/arquivos/"
ZONE_INDEX = "https://gestaourbana.prefeitura.sp.gov.br/marco-regulatorio/zoneamento/arquivos/"
ZONE_2A = "https://legislacao.prefeitura.sp.gov.br/wp-content/uploads/2016/05/QUADRO_2A.pdf"
ATTACHMENT_VERSION = 2
MIME = {
    ".pdf": "application/pdf", ".doc": "application/msword", ".xls": "application/vnd.ms-excel",
    ".docx": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ".pptx": "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ".odt": "application/vnd.oasis.opendocument.text", ".ods": "application/vnd.oasis.opendocument.spreadsheet",
    ".kmz": "application/vnd.google-earth.kmz", ".kml": "application/vnd.google-earth.kml+xml",
    ".zip": "application/zip", ".7z": "application/x-7z-compressed", ".rar": "application/vnd.rar",
    ".rtf": "application/rtf", ".dwg": "image/vnd.dwg", ".tiff": "image/tiff", ".tif": "image/tiff",
    ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".png": "image/png", ".csv": "text/csv",
}
ANEXO = re.compile(r"anexo|quadro|mapa|planta", re.I)


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.href = None
        self.label = []
        self.links = []

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            self.href = dict(attrs).get("href")
            self.label = []

    def handle_data(self, data):
        if self.href:
            self.label.append(data)

    def handle_endtag(self, tag):
        if tag == "a" and self.href:
            self.links.append((self.href, " ".join("".join(self.label).split())))
            self.href = None


def files(data, base, *, pde_index=False):
    links = Links()
    links.feed(data.decode("utf-8", errors="replace"))
    out = {}
    for href, title in links.links:
        u = urlsplit(urljoin(base, href.strip()))
        host = u.hostname or ""
        if u.scheme not in {"https", "http"} or not (host == "prefeitura.sp.gov.br" or host.endswith(".prefeitura.sp.gov.br")):
            continue
        path = unquote(u.path)
        url = urlunsplit(("https", host, quote(path, safe="/"), u.query, ""))
        if url == PDE_INDEX and not pde_index:
            out[url] = title
            continue
        explicit_annex = host == "legislacao.prefeitura.sp.gov.br" and "/anexo/" in path.lower()
        if not explicit_annex and Path(path).suffix.lower() not in MIME:
            continue
        if pde_index:
            if not ("/PDE_lei_final_aprovada/MAPAS/MAPAS ASSINADOS/" in path
                    or "/PDE_lei_final_aprovada/QUADROS/PDF/" in path or re.search(r"/Mapa04_ZEIS\d*\.pdf$", path, re.I)):
                continue
        elif "/anexo/" not in path.lower() and not ANEXO.search(path + " " + title):
            continue
        out.setdefault(url, title or Path(path).name)
    return out


def zoning_schedule(captures):
    from overlay.ingest.parsers.sp_municipal import pdf_text
    index = captures.read(ZONE_INDEX)
    links = Links()
    links.feed(index.decode("utf-8", errors="replace"))
    hrefs = {urljoin(ZONE_INDEX, href) for href, label in links.links if label.upper() == "PDF"}
    target = "https://gestaourbana.prefeitura.sp.gov.br/wp-content/uploads/2016/03/003-QUADRO_2A_FINAL.pdf"
    if target not in hrefs:
        raise ValueError("Zoning index no longer identifies Quadro 2A")
    original = captures.read(target)
    first = " ".join(pdf_text.embedded(original)[0].upper().split())
    if not re.search(r"ANEXO INTEGRANTE DA LEI N[º°] 16\.402, DE 22 DE MARÇO DE 2016", first) or "QUADRO 2A" not in first:
        raise ValueError("Zoning PDF does not identify the law, edition and schedule")
    return target, original, {"replaces_missing_link": ZONE_2A, "publisher_index": ZONE_INDEX,
                              "index_sha256": hashlib.sha256(index).hexdigest()}


def capture_act(doc, captures):
    url = doc["source_url"]
    raw = captures.read(url)
    if hashlib.sha256(raw).hexdigest() != doc["capture"]["sha256"]:
        raise ValueError("Published act capture has changed")
    targets = files(raw, url)
    failures = []
    if PDE_INDEX in targets:
        del targets[PDE_INDEX]
        try:
            index_targets = files(captures.read(PDE_INDEX), PDE_INDEX, pde_index=True)
            if not index_targets:
                raise ValueError("Published PDE index contains no signed annex links")
            targets.update(index_targets)
        except Exception as exc:
            failures.append({"source_url": PDE_INDEX, "error": str(exc)})
    items = []
    for target, title in targets.items():
        try:
            provenance = {}
            try:
                data = captures.read(target)
            except parser.IncompleteInventoryError:
                if target != ZONE_2A or doc["id"] != "urn:jl:sp_municipal:lei:2016-03-22;16402":
                    raise
                target, data, provenance = zoning_schedule(captures)
            path = unquote(urlsplit(target).path)
            mime = MIME.get(Path(path).suffix.lower()) or mimetypes.guess_type(path)[0] or "application/octet-stream"
            if not data or data.lstrip()[:20].lower().startswith((b"<html", b"<!doctype")):
                raise ValueError("Expected attachment, received empty bytes or HTML")
            if mime == "application/pdf" and not data.startswith(b"%PDF-"):
                raise ValueError("Expected PDF")
            items.append({**provenance, "source_url": target, "title": title, "media_type": mime,
                          "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data),
                          "capture_path": str(captures.path(target).relative_to(captures.directory.parent))})
        except Exception as exc:
            failures.append({"source_url": target, "error": str(exc)})
    return {"resolver_version": ATTACHMENT_VERSION, "id": doc["id"], "source_url": url, "source_sha256": doc["capture"]["sha256"],
            "attachments": items, "failures": failures}


def ledger_docs(path, follow):
    seen = set()
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        while True:
            with db:
                db.execute("BEGIN")
                keys = db.execute("SELECT id FROM acts WHERE status='full_text'").fetchall()
                pending = db.execute("SELECT 1 FROM acts WHERE status='pending' LIMIT 1").fetchone()
            for (key,) in keys:
                if key in seen:
                    continue
                (body,) = db.execute("SELECT body FROM acts WHERE id=?", (key,)).fetchone()
                seen.add(key)
                yield json.loads(zlib.decompress(body))
            if not follow or not pending:
                break
            time.sleep(15)


def source_docs(args):
    if args.ledger:
        yield from ledger_docs(args.ledger, args.follow)
    else:
        with args.inventory.open() as stream:
            yield from map(json.loads, stream)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    inputs = cli.add_mutually_exclusive_group(required=True)
    inputs.add_argument("--inventory", type=Path)
    inputs.add_argument("--ledger", type=Path, help="Read completed full texts from acquisition SQLite")
    cli.add_argument("--follow", action="store_true", help="Read new ledger completions until no acts are pending")
    cli.add_argument("--state", type=Path, required=True)
    cli.add_argument("--act", action="append", help="Process only this normalized ID")
    args = cli.parse_args()
    if args.follow and not args.ledger:
        cli.error("--follow requires --ledger")
    captures = full_text.Captures(args.state / "captures", parser._fetch_bytes)
    missing = set(args.act or ())
    failed = False
    for doc in source_docs(args):
        if args.act and doc["id"] not in missing:
            continue
        if doc.get("availability") != "full_text" or doc.get("capture", {}).get("media_type") != "text/html":
            continue
        missing.discard(doc["id"])
        key = hashlib.sha256(doc["id"].encode()).hexdigest()
        receipt = args.state / "attachments" / key[:2] / (key + ".json")
        if receipt.is_file():
            previous = json.loads(receipt.read_text())
            if (previous.get("resolver_version") == ATTACHMENT_VERSION
                    and previous["source_sha256"] == doc["capture"]["sha256"] and not previous["failures"]):
                continue
        try:
            result = capture_act(doc, captures)
        except Exception as exc:
            result = {"resolver_version": ATTACHMENT_VERSION, "id": doc["id"], "source_url": doc["source_url"],
                      "source_sha256": doc["capture"]["sha256"],
                      "attachments": [], "failures": [{"source_url": doc["source_url"], "error": str(exc)}]}
        receipt.parent.mkdir(parents=True, exist_ok=True)
        with NamedTemporaryFile(mode="w", dir=receipt.parent, delete=False) as temp:
            json.dump(result, temp, ensure_ascii=False)
        Path(temp.name).replace(receipt)
        failed |= bool(result["failures"])
        print(doc["id"], len(result["attachments"]), "captured,", len(result["failures"]), "failed", flush=True)
    return int(failed or bool(missing))


if __name__ == "__main__":
    raise SystemExit(main())
