"""Reconcile each CVM act with its publisher page, source bytes and non-text material."""
import argparse
import hashlib
import json
import re
import subprocess
import tempfile
import zipfile
from collections import Counter
from pathlib import Path
from urllib.parse import urljoin, urlsplit
from xml.etree import ElementTree

from . import cvm_sources

# Visually verified Brazil coat of arms from CVM Resolution 175 Annex I, page 1.
CVM_CREST = "5b12cc436016c656c9437a4619e98ba14ab58d2b1d79b4bbaa7aeb448f21501e"

# Exact JPEG streams visually verified as the CVM publisher letterhead.
REVIEWED_JPEG = {
    ("141", "139"): CVM_CREST,
    ("725", "129"): "f52b3681785b3d78e39b661a5dbfcb175c0ad2f4e27140f55d99b77e2ef882bd",
    ("726", "129"): "e32182f7f4efeb9f8340597e05e407b9a7ce7c00caf391476f45bcdcdf6d3177",
    ("724", "128"): "edd838c0e41d9852c6e1697e87d083f4cf384ca1609ac2b27bc751d45c9b0e5e",
    ("726", "128"): "de479d4fcff44b87100fcad8b64dde22ece8f20916b68a124e152d552eb81203",
    ("965", "171"): "a230231f01b972fb3b8dfcab41831f2842fefc713526fadad0e333412a354b52",
}

ANNEX = re.compile(r"\b(?:anex[oa]s?|apêndices?|suplementos?|formulários?)\b", re.I)


def sha(path):
    with path.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def annex_links(wrapper, source_url):
    parsed = cvm_sources.parse_html_structure(cvm_sources._decode_act_html(wrapper))
    found = {}
    for href, label, _ in parsed.links:
        url = urljoin(source_url, href)
        address = urlsplit(url)
        if address.scheme not in {"http", "https"} or not address.path:
            continue
        filename = Path(address.path).name
        if ANNEX.search(label) or re.search(r"(?:anex[oas]*|suplemento|apendice)\d+", filename, re.I):
            found.setdefault(url, label)
    return found


def primary_gaps(source, published_text=None):
    if source.suffix.lower() == ".pdf":
        # Image objects can contain operative diagrams, signatures or letterhead.
        result = subprocess.run(["pdfimages", "-list", str(source)], check=True,
                                capture_output=True, text=True)
        from pypdf import PdfReader
        from pypdf.generic import ContentStream, IndirectObject

        gaps = []
        with source.open("rb") as stream:
            reader = PdfReader(stream)
            pending = set()
            known = set()
            for row in result.stdout.splitlines():
                fields = row.split()
                if not fields or not fields[0].isdigit():
                    continue
                number = int(fields[0])
                expected = REVIEWED_JPEG.get(tuple(fields[3:5]))
                if expected and fields[2] == "image" and fields[8] == "jpeg" and fields[10].isdigit():
                    ref = IndirectObject(int(fields[10]), int(fields[11]), reader)
                    if ref.idnum in known:
                        continue
                    obj = ref.get_object()
                    if (obj.get("/Filter") == "/DCTDecode" and not obj.get("/SMask") and not obj.get("/Mask")
                            and hashlib.sha256(obj.get_data()).hexdigest() == expected):
                        known.add(ref.idnum)
                        continue
                pending.add(number)
            if pending:
                return [{"reason": "pdf_images_require_review", "pages": sorted(pending)}]
            for number, page in enumerate(reader.pages, 1):
                content = page.get_contents()
                if content is None:
                    continue
                graphics = {b"S", b"s", b"f", b"F", b"f*", b"B", b"B*", b"b", b"b*", b"sh"}
                resources = page.get("/Resources", {})
                xobjects = resources.get_object().get("/XObject", {}) if resources else {}
                for operands, op in ContentStream(content, reader).operations:
                    if op == b"Do":
                        target = xobjects.get_object().get(operands[0]) if xobjects else None
                        if target is not None and getattr(target, "idnum", None) in known:
                            continue
                    if op in graphics or op in {b"Do", b"INLINE IMAGE"}:
                        gaps.append({"reason": "pdf_graphics_require_review", "page": number})
                        break
                if page.get("/Annots"):
                    gaps.append({"reason": "pdf_annotations_require_review", "page": number})
        return gaps
    if source.suffix.lower() == ".docx":
        with zipfile.ZipFile(source) as zf:
            body = ElementTree.fromstring(zf.read("word/document.xml"))
            objects = {node.tag.rsplit("}", 1)[-1] for node in body.iter()}
            gaps = [{"reason": "word_body_object", "kind": kind}
                    for kind in sorted(objects & {"drawing", "pict", "object", "altChunk"})]
            extracted = None
            word = "{http://schemas.openxmlformats.org/wordprocessingml/2006/main}"
            for part in ("word/footnotes.xml", "word/endnotes.xml"):
                if part in zf.namelist():
                    tree = ElementTree.fromstring(zf.read(part))
                    if any(node.tag.endswith("}t") and (node.text or "").strip() for node in tree.iter()):
                        if published_text and extracted is None:
                            extracted = cvm_sources.extract_text_from_docx_bytes(source.read_bytes())
                        kind = "footnote" if part.endswith("/footnotes.xml") else "endnote"
                        label = "nota de rodapé" if kind == "footnote" else "nota de fim"
                        notes = [node for node in tree.findall(word + kind)
                                 if any((text.text or "").strip() for text in node.iter(word + "t"))]
                        covered = bool(notes) and extracted == published_text and all(
                            f"[{label} {node.get(word + 'id')}: " in published_text for node in notes
                        )
                        if not covered:
                            gaps.append({"reason": "word_note_text_requires_reconciliation", "part": part})
                    if any(node.tag.rsplit("}", 1)[-1] in {"drawing", "pict", "object", "altChunk"}
                           for node in tree.iter()):
                        gaps.append({"reason": "word_note_object", "part": part})
            return gaps
    if source.suffix.lower() in {".htm", ".html"}:
        if re.search(rb"<(?:img|object|embed|iframe|svg)\b", source.read_bytes(), re.I):
            return [{"reason": "html_media_requires_review"}]
        return []
    return [{"reason": "unsupported_primary_format"}]


def audit_doc(doc, cache, originals, attachments):
    digest = doc["capture"]["sha256"]
    url = doc["source_url"]
    key = hashlib.sha256(url.encode()).hexdigest()[:24]
    wrapper = cache / f"cvm_{key}.html"
    source = originals.get(digest)
    gaps = primary_gaps(source, doc.get("text")) if source else [{"reason": "primary_bytes_missing"}]
    assets = []
    receipt = dict(id=doc["id"], publication_sha256=digest, assets=assets, gaps=gaps)
    if wrapper.is_file():
        receipt["publisher_page_sha256"] = sha(wrapper)
        for href, label in annex_links(wrapper.read_bytes(), url).items():
            saved = attachments.get((doc["id"], href))
            if saved and saved.get("publisher_page_sha256") != receipt["publisher_page_sha256"]:
                gaps.append({"reason": "annex_capture_page_unverified", "url": href})
            if saved:
                assets.append(saved)
            else:
                assets.append({"url": href, "label": label})
            gaps.append({"reason": "annex_text_requires_reconciliation" if saved else "annex_bytes_missing",
                         "url": href})
    else:
        gaps.append({"reason": "publisher_page_missing"})
    receipt["status"] = "unresolved" if gaps else "complete"
    return receipt


def audit(inventory, cache, output, archive=None, report_template=None):
    originals = {sha(path): path for path in cache.glob("cvm_*") if path.is_file()}
    attachments = {}
    if archive:
        for record in json.loads((archive / "receipts.json").read_text()):
            filename = record["filename"]
            if Path(filename).name != filename or sha(archive / filename) != record["sha256"]:
                raise ValueError(f"Invalid archived annex: {filename}")
            if record.get("text_sha256") != sha((archive / filename).with_suffix(".txt")):
                raise ValueError(f"Invalid extracted annex text: {filename}")
            attachments[(record["uid"], record["url"])] = record
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        receipts = Path(tmp) / output.name
        statuses = Counter()
        with inventory.open(encoding="utf-8") as rows, receipts.open("w", encoding="utf-8") as out:
            for row in rows:
                record = audit_doc(json.loads(row), cache, originals, attachments)
                statuses[record["status"]] += 1
                print(json.dumps(record, ensure_ascii=False), file=out)
        receipts.replace(output)
        summary = dict(receipts=output.name, sha256=sha(output), inspected=statuses.total(),
                       complete_acts=statuses["complete"], unresolved_acts=statuses["unresolved"])
        if report_template:
            report = json.loads(report_template.read_text())
            if report.get("source_id") != "cvm":
                raise ValueError("Expected a CVM publisher report")
            report["annex_inventory"] = summary
            staged_report = Path(tmp) / "cvm.json"
            staged_report.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
            staged_report.replace(output.parent / "cvm.json")
        return summary


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inventory", type=Path)
    parser.add_argument("cache", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--report-template", type=Path)
    args = parser.parse_args()
    print(json.dumps(audit(args.inventory, args.cache, args.output, args.archive, args.report_template)))
