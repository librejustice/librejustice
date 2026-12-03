"""Archive municipality-hosted annexes linked by the official act and PDE index."""
import argparse
import hashlib
from html.parser import HTMLParser
import json
import mimetypes
from pathlib import Path
import re
from tempfile import NamedTemporaryFile
from urllib.parse import quote, unquote, urljoin, urlsplit, urlunsplit

from overlay.ingest.parsers.sp_municipal import full_text, parser

PDE_INDEX = "https://gestaourbana.prefeitura.sp.gov.br/marco-regulatorio/plano-diretor/arquivos/"
EXT = {".pdf", ".doc", ".docx", ".xls", ".xlsx", ".zip", ".jpg", ".jpeg", ".png", ".kmz"}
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
        if Path(path).suffix.lower() not in EXT:
            continue
        if pde_index:
            if not ("/PDE_lei_final_aprovada/MAPAS/MAPAS ASSINADOS/" in path
                    or "/PDE_lei_final_aprovada/QUADROS/PDF/" in path or re.search(r"/Mapa04_ZEIS\d*\.pdf$", path, re.I)):
                continue
        elif "/anexo/" not in path.lower() and not ANEXO.search(path + " " + title):
            continue
        out.setdefault(url, title or Path(path).name)
    return out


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
            data = captures.read(target)
            path = unquote(urlsplit(target).path)
            mime = mimetypes.guess_type(path)[0]
            if not data or data.lstrip()[:20].lower().startswith((b"<html", b"<!doctype")):
                raise ValueError("Expected attachment, received empty bytes or HTML")
            if mime == "application/pdf" and not data.startswith(b"%PDF-"):
                raise ValueError("Expected PDF")
            items.append({"source_url": target, "title": title, "media_type": mime,
                          "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data),
                          "capture_path": str(captures.path(target).relative_to(captures.directory.parent))})
        except Exception as exc:
            failures.append({"source_url": target, "error": str(exc)})
    return {"id": doc["id"], "source_url": url, "source_sha256": doc["capture"]["sha256"],
            "attachments": items, "failures": failures}


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--inventory", type=Path, required=True)
    cli.add_argument("--state", type=Path, required=True)
    cli.add_argument("--act", action="append", help="Process only this normalized ID")
    args = cli.parse_args()
    captures = full_text.Captures(args.state / "captures", parser._fetch_bytes)
    missing = set(args.act or ())
    failed = False
    for line in args.inventory.open():
        doc = json.loads(line)
        if args.act and doc["id"] not in missing:
            continue
        if doc.get("availability") != "full_text" or doc.get("capture", {}).get("media_type") != "text/html":
            continue
        missing.discard(doc["id"])
        key = hashlib.sha256(doc["id"].encode()).hexdigest()
        receipt = args.state / "attachments" / key[:2] / (key + ".json")
        if receipt.is_file():
            previous = json.loads(receipt.read_text())
            if previous["source_sha256"] == doc["capture"]["sha256"] and not previous["failures"]:
                continue
        try:
            result = capture_act(doc, captures)
        except Exception as exc:
            result = {"id": doc["id"], "source_url": doc["source_url"], "source_sha256": doc["capture"]["sha256"],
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
