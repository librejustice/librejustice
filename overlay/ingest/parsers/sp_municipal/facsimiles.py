"""Fetch catalogue-identified municipal PDFs independently of transcription."""
import argparse
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from contextlib import closing
import fcntl
import hashlib
import json
from pathlib import Path
import sqlite3

from overlay.ingest.parsers.sp_municipal import archive, full_text, parser, pdf_text


def printed_original(row, detail, captures):
    url = full_text.archive_url(row)
    if not url:
        raise ValueError("No official original PDF candidate")
    data = captures.read(url)
    if not data.startswith(b"%PDF-"):
        raise ValueError("Original candidate does not supply PDF bytes")
    embedded = pdf_text.embedded(data)
    cached = pdf_text.cached_scan(data, captures.directory.parent / "transcriptions")
    for method, pages in (("embedded_text", embedded), ("Portuguese OCR", cached)):
        if not pages:
            continue
        printed = full_text.pdf_heading(pages[0])
        evidence = {}
        if not printed:
            derived = full_text.printed_number_and_closing(pages, embedded[0] if embedded else "")
            if derived:
                printed, evidence = derived
        try:
            receipt = full_text.confirm_printed(row, url, data, pages, printed, detail, captures, method, evidence)
        except ValueError:
            continue
        if receipt:
            if evidence:
                receipt.update(evidence)
                archive.save_receipt(captures, "facsimiles", receipt)
            return receipt
    raise ValueError("No independently matching original title and date")


def original(row, captures):
    number = full_text.published_number(row)
    if row["doc_type"] not in archive.TYPES or not number.isdigit():
        raise ValueError("No separate Câmara series identified for this act")
    _, detail_url = full_text.prefeitura_urls(row)
    try:
        url, evidence = archive.lookup(row, number, captures)
    except ValueError:
        detail = (detail_url, captures.read(detail_url))
        try:
            url, evidence = archive.lookup(row, number, captures, detail=detail)
        except ValueError:
            try:
                url, evidence = archive.lookup(row, number, captures, detail=detail, any_year=True)
            except ValueError as catalogue_error:
                try:
                    return printed_original(row, detail, captures)
                except (OSError, ValueError, parser.IncompleteInventoryError) as printed_error:
                    archive.publication_locator(row, detail, captures)
                    raise ValueError(f"{catalogue_error}; {printed_error}") from printed_error
    data = captures.read(url)
    if not data.startswith(b"%PDF-"):
        raise ValueError(f"Officially catalogued URL did not supply a PDF: {url}")
    return archive.prove(row, number, url, data, captures, evidence=evidence)


def run(*, ledger, state, workers=2, limit=None, through_year=None, retry_unverified=False, fetch=parser._fetch_bytes):
    if not 1 <= workers <= 6 or (limit is not None and limit <= 0):
        raise ValueError("Use 1 to 6 workers and a positive limit")
    state = Path(state)
    state.mkdir(parents=True, exist_ok=True)
    captures = full_text.Captures(state / "captures", fetch)
    report = {"attempted": 0, "captured": 0, "unverified": 0, "prior_unverified": 0, "limited": False}
    with (state / "facsimile-refresh.lock").open("a") as lock, \
            closing(sqlite3.connect(Path(ledger).resolve().as_uri() + "?mode=ro", uri=True)) as primary, \
            closing(sqlite3.connect(state / "facsimile-jobs.sqlite")) as db:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        db.execute("CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY, status TEXT NOT NULL, error TEXT)")
        db.execute("CREATE TABLE IF NOT EXISTS snapshot(digest TEXT PRIMARY KEY)")
        digest = primary.execute("SELECT digest FROM snapshot").fetchone()[0]
        existing = db.execute("SELECT digest FROM snapshot").fetchone()
        if existing and existing[0] != digest:
            raise ValueError("Facsimile checkpoint belongs to another inventory")
        with db:
            db.execute("INSERT OR IGNORE INTO snapshot VALUES(?)", (digest,))
        previous = dict(db.execute("SELECT id,status FROM jobs"))
        # Close the inventory read transaction before any publisher requests so a long
        # acquisition cannot pin the transcription worker's SQLite WAL.
        records = primary.execute(
            "SELECT rowid,id FROM acts WHERE status!='full_text' AND "
            "(? IS NULL OR substr(json_extract(item,'$.date'),1,4)<=?) "
            "ORDER BY json_extract(item,'$.date'),id",
            (through_year, str(through_year)),
        ).fetchall()

        def pending():
            for position, key in records:
                hashed = hashlib.sha256(key.encode()).hexdigest()
                receipt = state / "facsimiles" / hashed[:2] / (hashed + ".json")
                if receipt.is_file():
                    if previous.get(key) == "unverified":
                        with db:
                            db.execute("UPDATE jobs SET status='captured',error=NULL WHERE id=?", (key,))
                    continue
                row = primary.execute("SELECT item FROM acts WHERE rowid=? AND status!='full_text'", (position,)).fetchone()
                if not row:
                    continue
                if previous.get(key) == "unverified" and not retry_unverified:
                    report["prior_unverified"] += 1
                    continue
                yield key, json.loads(row[0])

        items = pending()
        jobs = {}
        with ThreadPoolExecutor(max_workers=workers) as pool:
            while True:
                while len(jobs) < workers and not report["limited"]:
                    item = next(items, None)
                    if item is None:
                        break
                    if limit is not None and report["attempted"] == limit:
                        report["limited"] = True
                        break
                    key, row = item
                    jobs[pool.submit(original, row, captures)] = key
                    report["attempted"] += 1
                if not jobs:
                    break
                done, _ = wait(jobs, return_when=FIRST_COMPLETED)
                for job in done:
                    key = jobs.pop(job)
                    try:
                        job.result()
                        status, error = "captured", None
                    except Exception as exc:
                        status, error = "unverified", str(exc)
                    with db:
                        db.execute("INSERT OR REPLACE INTO jobs VALUES(?,?,?)", (key, status, error))
                    report[status] += 1
    return report


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--ledger", type=Path, required=True)
    cli.add_argument("--state", type=Path, required=True)
    cli.add_argument("--workers", type=int, default=2)
    cli.add_argument("--through-year", type=int)
    cli.add_argument("--limit", type=int)
    cli.add_argument("--retry-unverified", action="store_true")
    report = run(**vars(cli.parse_args()))
    print(json.dumps(report, sort_keys=True))
    return int(bool(report["unverified"] or report["prior_unverified"] or report["limited"]))


if __name__ == "__main__":
    raise SystemExit(main())
