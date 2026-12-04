"""Resume official acquisition workers and assemble immutable four-source corpus snapshots."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from datetime import datetime, timezone
import fcntl
import gzip
import hashlib
import json
import os
import re
import shutil
from pathlib import Path
import sqlite3
import subprocess
import sys
from tempfile import TemporaryDirectory
from uuid import uuid4
import zlib

import yaml

from overlay.ci.full_content import SOURCES, audit_source, content_gap

MANIFESTS = Path(__file__).resolve().parents[1] / "manifests"


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, value):
    temp = path.with_name(f".{path.name}.{uuid4().hex}.tmp")
    temp.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(temp, path)


def json_rows(path):
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            yield json.loads(line)


def verified_gzip(state, receipt):
    relative = Path(receipt["capture_path"])
    if relative.is_absolute() or ".." in relative.parts:
        raise ValueError(f"Invalid relative capture path: {relative}")
    with gzip.open(state / relative, "rb") as raw:
        if hashlib.file_digest(raw, "sha256").hexdigest() != receipt["sha256"]:
            raise ValueError(f"Publication digest mismatch: {relative}")


def verify_facsimile(state, receipt, identifier):
    relative = Path(receipt["capture_path"])
    if (relative.is_absolute() or ".." in relative.parts or receipt["id"] != identifier
            or receipt["media_type"] != "application/pdf" or receipt["pages"] < 1):
        raise ValueError(f"Invalid municipal facsimile receipt: {identifier}")
    source_key = hashlib.sha256(receipt["source_url"].encode()).hexdigest()
    if relative != Path("captures") / source_key[:2] / (source_key + ".gz"):
        raise ValueError(f"Municipal facsimile capture URL mismatch: {identifier}")
    if receipt.get("identity_method") != "official_pdf_heading" or receipt.get("catalogue_url"):
        if not receipt.get("catalogue_url") or not re.fullmatch("[a-f0-9]{64}", receipt.get("catalogue_sha256", "")):
            raise ValueError(f"Missing facsimile identity evidence: {identifier}")
        catalogue_key = hashlib.sha256(receipt["catalogue_url"].encode()).hexdigest()
        verified_gzip(state, {"capture_path": f"captures/{catalogue_key[:2]}/{catalogue_key}.gz",
                              "sha256": receipt["catalogue_sha256"]})
    verified_gzip(state, receipt)


def municipal_rows(root, *, include_receipts=True):
    inventory = root / "inventory.jsonl"
    path = root / "acquisition/state.sqlite"
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=60)) as db:
        db.execute("BEGIN")
        if db.execute("SELECT digest FROM snapshot").fetchone() != (digest(inventory),):
            raise ValueError("Municipal checkpoint inventory digest mismatch")
        annexes = {path.stem: path for path in (root / "acquisition/attachments").glob("*/*.json")}
        receipts = {path.stem: path for path in (root / "acquisition/facsimiles").glob("*/*.json")}
        for identifier, item, status, body, error in db.execute("SELECT id,item,status,body,error FROM acts ORDER BY rowid"):
            doc = json.loads(zlib.decompress(body) if status == "full_text" else item)
            if doc["id"] != identifier:
                raise ValueError(f"Municipal checkpoint identity mismatch: {identifier}")
            key = hashlib.sha256(identifier.encode()).hexdigest()
            if include_receipts and key in annexes:
                annex = json.loads(annexes[key].read_text())
                if annex["id"] != identifier or annex["source_sha256"] != doc["capture"]["sha256"]:
                    raise ValueError(f"Municipal attachment identity mismatch: {identifier}")
                for attachment in annex["attachments"]:
                    verified_gzip(root / "acquisition", attachment)
                doc["annex_receipt"] = annex
            if status != "full_text":
                doc["acquisition_status"] = status
                receipt_path = receipts.get(key)
                if include_receipts and receipt_path:
                    receipt = json.loads(receipt_path.read_text())
                    verify_facsimile(root / "acquisition", receipt, identifier)
                    doc["facsimile"] = receipt
                if error:
                    doc["text_acquisition_error"] = error
            yield doc


@contextmanager
def lock(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a+") as stream:
        fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def worker_commands(args, source):
    ingest = "overlay.ingest.parsers."
    if source == "sp_municipal":
        command = [ingest + "sp_municipal.acquire", "--inventory", args.city / "inventory.jsonl",
                   "--state", args.city / "acquisition", "--output", args.city / "full.jsonl",
                   "--workers", str(min(12, args.workers))]
        if args.limit:
            command += ["--limit", str(args.limit)]
        return [command + (["--retry-failed"] if args.retry else [])]
    if source == "sp_estadual":
        return [[ingest + "sp_estadual.acquire", args.state, "--workers", str(args.workers),
                 *(["--retry-errors"] if args.retry else []), *(["--limit", str(args.limit)] if args.limit else [])],
                [ingest + "sp_estadual.budgets", args.state],
                [ingest + "sp_estadual.gazette", args.state],
                [ingest + "sp_estadual.assets", args.state, "--workers", str(min(8, args.workers))],
                [ingest + "sp_estadual.normalize", args.state, args.state / "inventory/sp_estadual.jsonl",
                 args.state / "current/sp_estadual.jsonl"]]
    return [["overlay.ingest.core", "--source", source, "--store-dir", args.root / "workers" / source, "--resume"]]


def municipal_annexes(args, work):
    inventory = work / "accepted.jsonl"
    with inventory.open("w", encoding="utf-8") as out:
        for doc in municipal_rows(args.city, include_receipts=False):
            if doc.get("availability") == "full_text":
                print(json.dumps(doc, ensure_ascii=False), file=out)
    command = ["overlay.ingest.parsers.sp_municipal.attachments", "--inventory",
               str(inventory), "--state", str(args.city / "acquisition")]
    result = subprocess.run([sys.executable, "-m", *command], check=False)
    return {"command": command, "exit": result.returncode}


def refresh_source(args, source):
    folder = args.root / "workers" / source
    folder.mkdir(parents=True, exist_ok=True)
    with lock(folder / "update.lock"):
        receipt = {"source": source, "state": "running", "steps": []}
        write_json(folder / "worker.json", receipt)
        env = os.environ.copy()
        if source == "cvm" and not env.get("JL_CACHE_DIR"):
            env["JL_CACHE_DIR"] = str(folder / "raw-cache")
        if source == "sp_estadual":
            env.setdefault("JL_ALESP_NORMALIZATION_CACHE", str(args.root / ".cache/alesp-normalized"))
            if args.state_ledger:
                env["JL_ALESP_DATABASE"] = str(args.state_ledger)
        try:
            for command in worker_commands(args, source):
                command = list(map(str, command))
                result = subprocess.run([sys.executable, "-m", *command], check=False, env=env)
                receipt["steps"].append({"command": command, "exit": result.returncode})
                if source == "sp_municipal" and (args.city / "acquisition/state.sqlite").exists():
                    with TemporaryDirectory(dir=folder) as temporary:
                        receipt["steps"].append(municipal_annexes(args, Path(temporary)))
                if any(step["exit"] for step in receipt["steps"]):
                    raise RuntimeError(f"Unfinished acquisition for {source}")
            if source == "federal":
                cache = Path(env.get("JL_CACHE_DIR") or "/tmp/jl_cache") / "federal"
                archive = folder / "annex-archive"
                output = folder / ("annex-snapshot-" + uuid4().hex)
                with TemporaryDirectory(dir=folder) as temporary:
                    inventory = Path(temporary) / "initial"
                    scan = ["overlay.ingest.parsers.federal.annexes", str(folder), str(cache), str(archive)]
                    alternates = ["overlay.ingest.parsers.federal.annex_sources",
                                  str(inventory / "reports/federal-annexes.jsonl"), str(archive),
                                  "--workers", str(min(6, args.workers))]
                    if args.retry:
                        alternates.append("--retry")
                    collection = ["overlay.ingest.parsers.federal.collection", str(inventory), str(archive)]
                    verify_files = ["overlay.ingest.parsers.federal.verify_annexes",
                                    str(args.baseline / "federal.jsonl"), str(output), str(archive), str(cache)]
                    for command in [scan + [str(inventory)], alternates, collection, scan + [str(output)], verify_files]:
                        result = subprocess.run([sys.executable, "-m", *command], check=False, env=env)
                        receipt["steps"].append({"command": command, "exit": result.returncode})
                        if result.returncode:
                            raise RuntimeError("Unfinished federal annex inventory")
                pointer(folder, "with-annexes", output)
            if source == "cvm":
                from overlay.ingest.parsers.cvm.annexes import audit
                from overlay.ingest.parsers.cvm.archive_annexes import collect

                cache = Path(env["JL_CACHE_DIR"]) / "cvm"
                archive = folder / "annex-archive"
                output = folder / ("annex-snapshot-" + uuid4().hex)
                output.mkdir()
                inventory = output / "cvm.jsonl"
                shutil.copyfile(folder / "cvm.jsonl", inventory)
                collect(inventory, cache, archive)
                summary = audit(inventory, cache, output / "reports/cvm-annexes.jsonl",
                                archive, folder / "reports/cvm.json")
                receipt["steps"].append({"cvm_annex_inventory": summary, "exit": 0})
                pointer(folder, "with-annexes", output)
            receipt["state"] = "finished"
        except Exception as error:
            receipt.update(state="failed", error=str(error))
            raise
        finally:
            write_json(folder / "worker.json", receipt)


def refresh(args):
    failures = {}
    with ThreadPoolExecutor(max_workers=len(SOURCES)) as pool:
        jobs = {source: pool.submit(refresh_source, args, source)
                for source in dict.fromkeys(args.source or SOURCES)}
        for source, job in jobs.items():
            try:
                job.result()
            except Exception as error:
                failures[source] = str(error)
    return failures


def state_rows(args, stage):
    # Snapshot the ledger inside Docker, where its WAL and SHM are accessible.
    with TemporaryDirectory(dir=stage) as temp:
        database = Path(temp) / "ledger.sqlite"
        with closing(sqlite3.connect(args.state_ledger.resolve().as_uri() + "?mode=ro", uri=True)) as live:
            live.execute("BEGIN")
            live.execute("SELECT COUNT(*) FROM sqlite_master").fetchone()
            with closing(sqlite3.connect(database)) as frozen:
                live.backup(frozen)
        env = {**os.environ, "JL_ALESP_DATABASE": str(database)}
        env.setdefault("JL_ALESP_NORMALIZATION_CACHE", str(args.root / ".cache/alesp-normalized"))
        with (stage / "reports/sp_estadual-assets.json").open("x", encoding="utf-8") as evidence:
            subprocess.run([sys.executable, "-m", "overlay.ingest.parsers.sp_estadual.status",
                            str(args.state)], check=True, env=env, stdout=evidence)
        normalized = Path(temp) / "normalized.jsonl"
        subprocess.run([sys.executable, "-m", "overlay.ingest.parsers.sp_estadual.normalize",
                        str(args.state), str(args.state / "inventory/sp_estadual.jsonl"),
                        str(normalized)], check=True, env=env, stdout=sys.stderr)
        yield from json_rows(normalized)


def source_rows(args, source, stage):
    if source == "sp_estadual" and args.state_ledger:
        return state_rows(args, stage), str(args.state_ledger)
    if source == "sp_municipal" and (args.city / "acquisition/state.sqlite").is_file():
        return municipal_rows(args.city), str(args.city / "acquisition/state.sqlite")
    if source == "sp_estadual" and (args.state / "current/sp_estadual.jsonl").is_file():
        path = args.state / "current/sp_estadual.jsonl"
        previous = args.root / "latest" / "reports/sp_estadual.json"
        if previous.is_file() and path.stat().st_mtime_ns <= previous.stat().st_mtime_ns:
            previous_report = json.loads(previous.read_text())
            if previous_report.get("baseline_sha256") == digest(args.baseline / "sp_estadual.jsonl"):
                path = (args.root / "latest/sp_estadual.jsonl").resolve()
    elif source in {"federal", "cvm"} and (args.root / "workers" / source / "with-annexes" / f"{source}.jsonl").is_file():
        path = (args.root / "workers" / source / "with-annexes" / f"{source}.jsonl").resolve()
    elif (args.root / "workers" / source / f"{source}.jsonl").is_file():
        path = args.root / "workers" / source / f"{source}.jsonl"
    else:
        path = args.accepted / f"{source}.jsonl"
    return json_rows(path), str(path)


def materialize_source(args, stage, source):
    prior = json.loads((args.baseline / "reports" / f"{source}.json").read_text())
    manifest = yaml.safe_load((MANIFESTS / f"{source}.yaml").read_text())
    core = set(manifest.get("core_set") or [])
    rows, origin = source_rows(args, source, stage)
    distinct, states, reasons = set(), Counter(), Counter()
    full = count = facsimiles = archived_parts = pending_annex_checks = failed_annex_checks = 0
    path = stage / f"{source}.jsonl"
    with path.open("x", encoding="utf-8") as out:
        for doc in rows:
            identifier = doc["id"]
            if identifier in distinct or doc.get("source_id") != source:
                raise ValueError(f"{source}: duplicate or wrong-source identity {identifier}")
            distinct.add(identifier)
            count += 1
            if doc.get("facsimile"):
                facsimiles += 1
            if source == "sp_municipal" and doc.get("availability") == "full_text" and doc.get("capture", {}).get("media_type") == "text/html":
                receipt = doc.get("annex_receipt")
                if receipt is None:
                    pending_annex_checks += 1
                else:
                    archived_parts += len(receipt["attachments"])
                    failed_annex_checks += len(receipt["failures"])
            reason = content_gap(doc)
            if reason:
                reasons[reason] += 1
            else:
                full += 1
            states[doc.get("acquisition_status") or ("verified" if not reason else reason)] += 1
            out.write(json.dumps(doc, ensure_ascii=False, separators=(",", ":")) + "\n")
    evidence = prior
    source_report = Path(origin).parent / "reports" / f"{source}.json"
    if source_report.is_file():
        evidence = json.loads(source_report.read_text())
    raw = evidence["inventory_count"]
    report = dict(source_id=source, status=evidence["status"], inventory_count=raw,
                  store_count=count, full_text=full, metadata_only=count-full,
                  missing_core_set=sorted(core - distinct), failed=evidence.get("failed", 0),
                  invalid=evidence.get("invalid", 0), duplicate=evidence.get("duplicate", 0),
                  updated=evidence.get("updated", 0), acquisition_states=dict(states),
                  content_gaps=dict(reasons), facsimiles_without_full_text=facsimiles,
                  archived_annexes=archived_parts, pending_annex_checks=pending_annex_checks,
                  failed_annex_checks=failed_annex_checks, baseline_sha256=digest(args.baseline / f"{source}.jsonl"),
                  snapshot_sha256=digest(path), input=origin)
    if source == "sp_municipal" and Path(origin).suffix == ".sqlite":
        report["inventory_sha256"] = digest(args.city / "inventory.jsonl")
    if source in {"federal", "cvm"} and evidence.get("annex_inventory"):
        sidecar = source_report.parent / f"{source}-annexes.jsonl"
        if sidecar.is_file():
            shutil.copyfile(sidecar, stage / "reports" / sidecar.name)
            report["annex_inventory"] = evidence["annex_inventory"]
            recovery = source_report.parent / "federal-gazette-recovery.json"
            if source == "federal" and recovery.is_file():
                shutil.copyfile(recovery, stage / "reports" / recovery.name)
    write_json(stage / "reports" / f"{source}.json", report)
    return report


def pointer(root, name, target):
    path = root / name
    if path.exists() and not path.is_symlink():
        raise FileExistsError(f"Refusing to replace existing file {path}")
    tmp = root / f".{name}.{uuid4().hex}.tmp"
    tmp.symlink_to(target.relative_to(root), target_is_directory=True)
    os.replace(tmp, path)


def assemble(args, failures):
    snapshots = args.root / "snapshots"
    snapshots.mkdir(parents=True, exist_ok=True)
    name = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ") + "-" + uuid4().hex[:12]
    with lock(args.root / "snapshot.lock"), TemporaryDirectory(dir=snapshots) as temporary:
        stage = Path(temporary) / "store"
        (stage / "reports").mkdir(parents=True)
        audits = {}
        failures = dict(failures)
        for source in SOURCES:
            receipt = args.root / "workers" / source / "worker.json"
            if receipt.is_file():
                worker = json.loads(receipt.read_text())
                if worker["state"] != "finished":
                    failures.setdefault(source, worker)

        with (stage / "reports/gaps.jsonl").open("x", encoding="utf-8") as gaps:
            for source in SOURCES:
                materialize_source(args, stage, source)
                audits[source] = audit_source(source, stage, args.baseline, gaps)
        complete = not failures and all(a["complete"] for a in audits.values())
        result = dict(complete=complete, snapshot=name, worker_failures=failures, sources=audits)
        write_json(stage / "audit.json", result)
        destination = snapshots / name
        os.rename(stage, destination)
        pointer(args.root, "latest", destination)
        if complete:
            pointer(args.root, "complete", destination)
        return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("snapshot", "update"))
    for name in ("root", "baseline", "accepted", "city", "state"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--source", choices=SOURCES, action="append")
    parser.add_argument("--workers", type=int, choices=range(1, 17), default=4)
    parser.add_argument("--state-ledger", type=Path, help="Read a consistent live ALESP SQLite backup, including its WAL")
    parser.add_argument("--limit", type=int, help="Bound newly attempted state/city acts")
    parser.add_argument("--retry", action="store_true")
    args = parser.parse_args(argv)
    if args.limit is not None and args.limit < 1:
        parser.error("--limit must be positive")
    args.root.mkdir(parents=True, exist_ok=True)
    failures = refresh(args) if args.action == "update" else {}
    result = assemble(args, failures)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if result["complete"] else 1


if __name__ == "__main__":
    sys.exit(main())
