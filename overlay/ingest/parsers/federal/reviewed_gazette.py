"""Restore reviewed, physically bounded annexes from digest-pinned gazette issues."""
import json
from pathlib import Path
import re
import subprocess

from .gazette_columns import extract as extract_columns


def supplement(doc, archive, gaps, assets, fetch, blob, digest):
    registry = Path(__file__).with_name("reviewed") / "gazettes.json"
    item = json.loads(registry.read_text()).get(doc["id"])
    if not item or doc["capture"]["sha256"] != item["parent_sha256"]:
        return
    try:
        sha = item["sha256"]
        path = archive / "blobs" / sha[:2] / sha
        raw = path.read_bytes() if path.exists() else fetch(item["source_url"])[0]
        if digest(raw) != sha:
            raise ValueError("reviewed_gazette_digest_changed")
        evidence = blob(archive, raw)
        for region in item["regions"]:
            if "reviewed_table" in region:
                tables = json.loads(registry.with_name("july-1988-tables.json").read_text())
                text = tables[region["reviewed_table"]]
                assets.append(dict(evidence, source_url=item["source_url"], role="gazette_annex",
                                   media_type="application/pdf", label=region["label"], image_region={
                                       key:region[key] for key in ("page","printed_page","pixel_box","pixel_dimensions")
                                   }, transcriptions=[blob(archive, text.encode())]))
                continue
            if "spans" in region:
                text = extract_columns(path, region)
                assets.append(dict(evidence, source_url=item["source_url"], role="gazette_annex",
                                   media_type="application/pdf", label=region["label"], page_spans=region["spans"],
                                   transcriptions=[blob(archive, text.encode())]))
                continue
            x, y, width, height = map(str, region["box"])
            page = str(item["page"])
            output = subprocess.run(["pdftotext", "-layout", "-r", "72", "-f", page, "-l", page,
                                     "-x", x, "-y", y, "-W", width, "-H", height, str(path), "-"],
                                    capture_output=True, timeout=90, check=True).stdout.decode()
            # The diagonal Imprensa Nacional watermark crosses the second table.
            # The verified crop keeps the monetary figure on its original line.
            lines = []
            for line in output.strip("\f\n").splitlines():
                line = re.sub(r"(?<!\S)(?:A L|N|O|CI|NA|SA)(?=\s{2,}|\s*$)", " ", line)
                if line.strip():
                    lines.append(line.rstrip())
            text = "\n".join(lines)
            if any(token not in text for token in region["required"]) or "TOTAL - GERAL" not in text:
                raise ValueError("reviewed_table_structure_changed")
            fragment = dict(evidence, source_url=item["source_url"], role="gazette_annex", media_type="application/pdf",
                            page=item["page"], box_points=region["box"], label=region["label"],
                            transcriptions=[blob(archive, text.encode())])
            assets.append(fragment)
            gaps[:] = [g for g in gaps if g != {"reason":"referenced_annex_absent_after_signature",
                                                "label":region["label"]}]
        gaps[:] = [gap for gap in gaps if gap not in item.get("resolved_labels", [])]
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        gaps.append({"reason": str(error), "source_url": item["source_url"]})
