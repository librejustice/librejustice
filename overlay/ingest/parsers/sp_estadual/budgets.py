"""Recover budget laws absent from Baleg using the state Finance Secretariat archive."""
import argparse
from datetime import datetime, timezone
import gzip
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
import time
from urllib.parse import quote, urljoin
import xml.etree.ElementTree as ET

from .acquire import atomic_gzip, database_path, fetch_bytes
from .normalize import fold

HOST = "https://portal.fazenda.sp.gov.br"
MONTHS = "janeiro fevereiro marco abril maio junho julho agosto setembro outubro novembro dezembro".split()


def catalogs(root):
    found = {}
    for kind in ("LOA", "LDO"):
        path = root / "finance" / (kind + ".xml.gz")
        if not path.exists():
            base = f"/servicos/orcamento/Documents/{kind}"
            url = HOST + "/servicos/orcamento/_api/web/GetFolderByServerRelativeUrl('" + base + "')/Files?$select=Name,ServerRelativeUrl"
            atomic_gzip(path, fetch_bytes(url))
        with gzip.open(path) as raw:
            entries = ET.parse(raw)
        found[kind] = [(node.findtext("{*}Name"), urljoin(HOST, quote(node.findtext("{*}ServerRelativeUrl"))))
                       for node in entries.findall(".//{*}properties")]
        if not found[kind]:
            raise ValueError(f"Finance archive returned an empty {kind} catalog")
    return found


def candidates(record, catalogs):
    if record.get("tipo") != "Lei":
        return []
    number = str(record["nuNorma"])
    summary = fold(record.get("dsEmenta") or "")
    match = re.search(r"exercicio (?:financeiro )?de (\d{4})", summary)
    fiscal = match[1] if match else str(int(record["data"][-4:]) + 1)
    kind = "LDO" if "diretrizes orcamentarias" in summary else "LOA"
    if kind == "LOA" and not ("receita" in summary and "despesa" in summary):
        return []
    scored = []
    for name, url in catalogs[kind]:
        title = fold(name).replace(".", "")
        if not name.lower().endswith(".pdf") or any(word in title for word in ("projeto", "pldo", "ploa", "grafico")):
            continue
        if re.search(r"(?<!\d)" + number + r"(?!\d)", title):
            scored.append((0, url))
        elif fiscal in title:
            scored.append((1, url))
    return [url for _, url in sorted(scored)]


def check_identity(raw, record):
    if not raw.startswith(b"%PDF-"):
        return False
    dd, mm, yy = record["data"].split("/")
    with tempfile.NamedTemporaryFile(suffix=".pdf") as pdf:
        pdf.write(raw)
        pdf.flush()
        p = subprocess.run(["pdftotext", "-f", "1", "-l", "24", "-layout", pdf.name, "-"],
                           capture_output=True, timeout=45)
    if p.returncode:
        return False
    title = fold(p.stdout.decode()).replace(".", "")
    day = str(int(dd))
    return bool(re.search(r"\blei\s+(?:n\w*\s*)?" + re.escape(str(record["nuNorma"]))
                          + r"\s*,?\s*(?:de\s+)?0?" + day + r"\s+de\s+" + MONTHS[int(mm)-1]
                          + r"\s+de\s+" + yy + r"\b", title))


def recover(root, follow=False):
    db = sqlite3.connect(database_path(root), timeout=60)
    db.execute("CREATE TABLE IF NOT EXISTS finance_review(id TEXT PRIMARY KEY, status TEXT)")
    archive = catalogs(root)
    while True:
        rows = db.execute("""SELECT a.id,a.listing FROM acts a LEFT JOIN finance_review f ON a.id=f.id
                             WHERE a.state IN ('no_link','unavailable') AND f.id IS NULL""").fetchall()
        for id_, listed in rows:
            record = json.loads(listed)
            status = "no_matching_budget"
            for url in candidates(record, archive):
                raw = fetch_bytes(url)
                if not check_identity(raw, record):
                    status = "budget_identity_unverified"
                    continue
                sha = hashlib.sha256(raw).hexdigest()
                atomic_gzip(root / "blobs" / sha[:2] / (sha + ".gz"), raw)
                stamp = datetime.now(timezone.utc).isoformat()
                with db:
                    db.execute("UPDATE acts SET state='captured',url=?,sha=?,fetched=?,error=NULL WHERE id=?",
                               (url, sha, stamp, id_))
                status = "captured_budget"
                break
            with db:
                db.execute("INSERT OR REPLACE INTO finance_review VALUES(?,?)", (id_, status))
        if not follow:
            return
        time.sleep(30)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("--follow", action="store_true")
    args = cli.parse_args()
    recover(args.directory, args.follow)
