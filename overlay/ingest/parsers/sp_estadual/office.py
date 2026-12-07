"""Read source-bound office annexes in document and worksheet order."""
import csv
import io
import posixpath
import re
import xml.etree.ElementTree as ET
from zipfile import BadZipFile, ZipFile


def office_text(raw, name):
    if name.lower().endswith(".csv"):
        try:
            value = raw.decode("utf-8-sig")
        except UnicodeDecodeError:
            value = raw.decode("cp1252")
        if "\x00" in value:
            raise ValueError("invalid_csv")
        rows = list(csv.reader(io.StringIO(value), delimiter=";" if value.count(";") > value.count(",") else ","))
        return "\n".join("\t".join(row) for row in rows), "csv"
    try:
        archive = ZipFile(io.BytesIO(raw))
    except BadZipFile as exc:
        raise ValueError("unsupported_office_format") from exc
    with archive:
        names = set(archive.namelist())
        if sum(entry.file_size for entry in archive.infolist()) > 256 * 1024 * 1024:
            raise ValueError("office_package_requires_review")
        if any(re.search(r"/(media|embeddings|charts)/", part) for part in names):
            raise ValueError("office_embedded_content_requires_review")
        if "word/document.xml" in names:
            doc = ET.fromstring(archive.read("word/document.xml"))
            if any(part.startswith(("word/footnotes", "word/endnotes", "word/header", "word/footer")) for part in names):
                raise ValueError("office_supplementary_content_requires_review")
            text = ["".join(n.text or "" for n in p.iter() if n.tag.endswith("}t"))
                    for p in doc.findall(".//{*}p")]
            return "\n".join(text), "docx"
        if "xl/workbook.xml" not in names:
            raise ValueError("unsupported_office_format")
        shared = []
        if "xl/sharedStrings.xml" in names:
            table = ET.fromstring(archive.read("xl/sharedStrings.xml"))
            shared = ["".join(t.text or "" for t in node.findall(".//{*}t")) for node in table]
        workbook = ET.fromstring(archive.read("xl/workbook.xml"))
        rels = ET.fromstring(archive.read("xl/_rels/workbook.xml.rels"))
        targets = {r.get("Id"): r.get("Target", "") for r in rels}
        sections = []
        for sheet in workbook.findall(".//{*}sheet"):
            rid = next((v for k, v in sheet.attrib.items() if k.endswith("}id")), None)
            target = targets.get(rid, "")
            path = target.lstrip("/") if target.startswith("/") else posixpath.join("xl", target)
            root = ET.fromstring(archive.read(path))
            sections.append(sheet.get("name", ""))
            for row in root.findall(".//{*}sheetData/{*}row"):
                cells = []
                for cell in row.findall("{*}c"):
                    v = cell.findtext("{*}v")
                    if cell.find("{*}f") is not None or (cell.get("s") not in (None, "0") and cell.get("t", "n") == "n"):
                        raise ValueError("spreadsheet_display_requires_review")
                    kind = cell.get("t", "n")
                    if kind == "s":
                        v = shared[int(v)]
                    elif kind == "inlineStr":
                        v = "".join(t.text or "" for t in cell.findall(".//{*}t"))
                    elif kind == "b":
                        v = {"0": "FALSE", "1": "TRUE"}.get(v, v)
                    cells.append(f"{cell.get('r', '')}: {v or ''}")
                sections.append("\t".join(cells))
        return "\n".join(sections), "xlsx"
