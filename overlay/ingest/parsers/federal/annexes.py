"""Inventory publisher annex references and retain source-bound evidence."""
import argparse
import base64
from collections import defaultdict
import hashlib
from html.parser import HTMLParser
import json
from pathlib import Path
from tempfile import NamedTemporaryFile
import re
import subprocess
from .annex_text import extract
from .reviewed_gazette import supplement
from urllib.parse import urljoin, urlsplit, urlunsplit
from urllib.request import urlopen
from xml.etree import ElementTree


def digest(data):
    return hashlib.sha256(data).hexdigest()


SEAL = "9c100ccc89a78f885e7a3509d583648c681106c08fba4a73038003492dc27424"
ANNEX = re.compile(r"\b(?:anex[oa]s?|mapas?|tabelas?|quadros?|figuras?)\b", re.I)


class References(HTMLParser):
    def __init__(self):
        super().__init__()
        self.assets = []
        self.link = None
        self.label = []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "a":
            self.link = attrs.get("href")
            self.label = [attrs.get("title") or ""]
        fields = {"img": "src", "v:imagedata": "src", "object": "data", "embed": "src", "iframe": "src", "image": "href"}
        if tag in fields:
            self.assets.append((tag, attrs.get(fields[tag]) or attrs.get("xlink:href") or ""))

    def handle_data(self, data):
        if self.link:
            self.label.append(data)

    def handle_endtag(self, tag):
        if tag == "a" and self.link:
            if not self.link.startswith("#") and ANNEX.search(" ".join(self.label) + " " + urlsplit(self.link).path):
                self.assets.append(("linked_annex", self.link))
            self.link = None


def blob(archive, data):
    sha = digest(data)
    relative = Path("blobs", sha[:2], sha)
    path = archive / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        with NamedTemporaryFile(dir=path.parent, delete=False) as handle:
            handle.write(data)
        Path(handle.name).replace(path)
    if digest(path.read_bytes()) != sha:
        raise ValueError(f"Archive digest mismatch: {path}")
    return {"sha256": sha, "capture_path": str(relative), "bytes": len(data)}


def official(url):
    parts = urlsplit(url)
    host = parts.hostname or ""
    return parts.scheme == "https" and host.endswith((".gov.br", ".leg.br", ".jus.br", ".mp.br"))


def inspect(doc, cache, archive, fetch):
    url = doc["source_url"]
    senate = re.fullmatch(r"https://legis\.senado\.leg\.br/norma/(\d+)/publicacao/(\d+)", url)
    file = ("senado_pub_%s_%s.html" % senate.groups()) if senate else f"camara_{digest(url.encode())[:16]}.html"
    raw = (cache / file).read_bytes()
    if digest(raw) != doc["capture"]["sha256"]:
        raise ValueError(f"Publication digest mismatch: {url}")
    html = raw.decode("utf-8", errors="replace")
    roots = list(re.finditer(r"<html\b", html, re.I))
    if len(roots) == 2:
        html = re.split(r"</html\s*>", html[roots[1].start():], maxsplit=1, flags=re.I)[0]
    parser = References()
    parser.feed(html)
    parser.close()
    assets, gaps = [], []
    text = doc["text"].strip()
    for match in sorted(set(re.findall(r"<<[^<>\n]{1,160}>>", text))):
        gaps.append({"reason": "publisher_placeholder", "label": match})
    last = text.splitlines()[-1].strip()
    if re.fullmatch(r"(?:ANEX[OA]S?|TABELAS?|MAPAS?|QUADROS?|FIGURAS?)(?:\s+[IVXLCDM\d]+)?[. :]*", last, re.I):
        gaps.append({"reason": "heading_without_content", "label": last})
    # An act may name its own annexes in an article yet stop at the signatures.
    # Count a printed heading or body after signature as evidence to inspect.
    split = re.split(r"(?im)^Brasília, [^\n]{1,150}(?:República|Republica)\.", text)
    if len(split) > 1 and len([line for line in split[-1].splitlines() if line.strip()]) <= 4:
        matches = re.findall(r"(?i)\b(?:anexo\s+[IVXLCDM]+\s+(?:a este|deste)\s+decreto|tabela anexa(?=, organizada))", text)
        for label in sorted(set(matches)):
            gaps.append({"reason": "referenced_annex_absent_after_signature", "label": label})
    for i, (role, ref) in enumerate(parser.assets, 1):
        link = urljoin(url, ref) if ref else ""
        item = {"role": role, "source_url": link if not ref.startswith("data:") else f"{url}#embedded-{i}"}
        try:
            if ref.startswith("data:"):
                header, encoded = ref.split(",", 1)
                if not header.lower().endswith(";base64"):
                    raise ValueError("unsupported_data_encoding")
                data = base64.b64decode(re.sub(r"\s", "", encoded), validate=True)
                media = header[5:].split(";")[0]
            else:
                parts = urlsplit(link)
                if parts.scheme == "http" and parts.hostname in {"www2.camara.leg.br", "legis.senado.leg.br"}:
                    link = urlunsplit(parts._replace(scheme="https"))
                    item["source_url"] = link
                if not official(link):
                    raise ValueError("unsupported_source")
                # The parent fingerprint scopes retries to the same published edition.
                key = digest((doc["capture"]["sha256"] + "\n" + link).encode())
                reference = archive / "references" / (key + ".json")
                if reference.is_file():
                    cached = json.loads(reference.read_text())
                    data = (archive / cached["capture_path"]).read_bytes()
                    if cached["source_url"] != link or digest(data) != cached["sha256"]:
                        raise ValueError("linked_capture_digest_mismatch")
                    media = cached["media_type"]
                else:
                    data, media = fetch(link)
                    reference.parent.mkdir(parents=True, exist_ok=True)
                    ref_data = dict(source_url=link, media_type=media, **blob(archive, data))
                    with NamedTemporaryFile(dir=reference.parent, mode="w", delete=False) as handle:
                        json.dump(ref_data, handle)
                    Path(handle.name).replace(reference)
            if digest(data) in {SEAL, "3b55666043cb13efec43565bf2815ca8e64de431f96564f09ae4d6ec65eb43f2"}:
                continue
            item.update(blob(archive, data), media_type=media)
            reviewed = Path(__file__).with_name("reviewed")
            manifest = json.loads((reviewed / "manifest.json").read_text())
            parts = manifest["assets"].get(item["sha256"])
            if parts:
                item["transcriptions"] = [blob(archive, (reviewed / part).read_bytes()) for part in parts]
                item["transcription_source"] = manifest["source_url"]
                item["transcription_method"] = manifest["method"]
                assets.append(item)
                continue
            transcript = archive / "reviewed" / (item["sha256"] + ".txt")
            if not transcript.is_file() or not transcript.read_text().strip():
                machine = archive / "machine" / (item["sha256"] + ".txt")
                if not machine.exists():
                    machine.parent.mkdir(parents=True, exist_ok=True)
                    txt = extract(data, media)
                    if txt:
                        machine.write_text(txt)
                if machine.exists():
                    item["machine_transcription"] = blob(archive, machine.read_bytes())
                raise ValueError("transcription_unverified")
            item["transcriptions"] = [blob(archive, transcript.read_bytes())]
        except (OSError, ValueError, subprocess.SubprocessError) as exc:
            gaps.append({"source_url": item["source_url"], "reason": str(exc)})
        assets.append(item)
    supplement(doc, archive, gaps, assets, fetch, blob, digest)
    receipt = {"id": doc["id"], "publication_sha256": digest(raw), "assets": assets, "gaps": gaps,
               "status": "unresolved" if gaps else "complete"}
    if gaps:
        catalogue = cache / ("senado_urn_" + digest(doc["id"].encode())[:16] + ".xml")
        if catalogue.is_file():
            xml = catalogue.read_bytes()
            record = ElementTree.fromstring(xml)
            receipt["gazette_catalogue"] = {
                **blob(archive, xml),
                "source_url": "https://legis.senado.leg.br/dadosabertos/legislacao/urn?urn=" + doc["id"],
                "publications": [
                    {key: part.findtext(key) for key in ("tipo", "fonte", "data", "pagina", "coluna", "dispositivo")}
                    for part in record.findall(".//publicacoes/publicacao") if part.findtext("tipo") == "PUB"
                ],
            }
    alternative = archive / "alternative-sources" / (digest(doc["id"].encode()) + ".json")
    if alternative.is_file():
        candidate = json.loads(alternative.read_text())
        if candidate.get("id") != doc["id"]:
            raise ValueError("Alternate annex identity mismatch")
        receipt["alternate_sources"] = candidate
    section_file = archive / "official-collection" / "acts" / (digest(doc["id"].encode()) + ".json")
    if section_file.is_file():
        sections = json.loads(section_file.read_text())
        if any(part["id"] != doc["id"] for part in sections):
            raise ValueError("Bound collection identity mismatch")
        receipt["collection_sections"] = sections
    return receipt


def acquire(url):
    with urlopen(url, timeout=25) as response:
        if not official(response.geturl()):
            raise ValueError("unexpected_final_source")
        return response.read(), response.headers.get_content_type()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("store", "cache", "archive", "output"):
        parser.add_argument(key, type=Path)
    args = parser.parse_args()
    reports = args.output / "reports"
    args.output.mkdir(parents=True, exist_ok=False)
    reports.mkdir()
    name = "federal-annexes.jsonl"
    inspected = complete = 0
    requests = defaultdict(list)
    with (args.store / "federal.jsonl").open() as src, (reports / name).open("w") as side, (args.output / "federal.jsonl").open("w") as out:
        for line in src:
            doc = json.loads(line)
            receipt = inspect(doc, args.cache, args.archive, acquire)
            if receipt["gaps"]:
                publications = receipt.get("gazette_catalogue", {}).get("publications") or [{}]
                for pub in publications:
                    requests[pub.get("fonte") or "sem referência confirmada"].append({
                        "id": doc["id"], "page": pub.get("pagina"), "column": pub.get("coluna"),
                        "known_gaps": receipt["gaps"], "publication_sha256": receipt["publication_sha256"],
                    })
            seen = set()
            for asset in receipt["assets"]:
                for transcription in asset.get("transcriptions", []):
                    if transcription["sha256"] in seen:
                        continue
                    seen.add(transcription["sha256"])
                    text = (args.archive / transcription["capture_path"]).read_text().strip()
                    article = {"number": f"anexo-fonte-{len(seen)}", "text": text, "history": "unavailable",
                               "source_url": asset["source_url"], "source_sha256": asset["sha256"],
                               "transcription_sha256": transcription["sha256"]}
                    if "page" in asset:
                        article["source_page"] = asset["page"]
                        article["source_box_points"] = asset["box_points"]
                    if "image_region" in asset:
                        article["source_image_region"] = asset["image_region"]
                    if "page_spans" in asset:
                        article["source_page_spans"] = asset["page_spans"]
                    doc["articles"].append(article)
                    doc["text"] += "\n\n" + text
            out.write(json.dumps(doc, ensure_ascii=False) + "\n")
            side.write(json.dumps(receipt, ensure_ascii=False) + "\n")
            inspected += 1
            complete += receipt["status"] == "complete"
    summary = {"receipts": name, "sha256": digest((reports / name).read_bytes()), "inspected": inspected,
               "complete_acts": complete, "unresolved_acts": inspected - complete}
    report = json.loads((args.store / "reports/federal.json").read_text())
    report["annex_inventory"] = summary
    (reports / "federal.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
    (reports / "federal-gazette-recovery.json").write_text(
        json.dumps(dict(sorted(requests.items())), ensure_ascii=False, indent=2) + "\n")
    print(json.dumps(summary))


if __name__ == "__main__":
    main()
