"""Resume official acquisition workers and assemble immutable four-source corpus snapshots."""
import argparse
from collections import Counter
from contextlib import closing, contextmanager
from datetime import datetime, timezone
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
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


def municipal_rows(root):
    inventory = root / "inventory.jsonl"
    path = root / "acquisition/state.sqlite"
    with closing(sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=60)) as db:
        db.execute("BEGIN")
        if db.execute("SELECT digest FROM snapshot").fetchone() != (digest(inventory),):
            raise ValueError("Municipal checkpoint inventory digest mismatch")
        for identifier, item, status, body, error in db.execute("SELECT id,item,status,body,error FROM acts ORDER BY rowid"):
            doc = json.loads(zlib.decompress(body) if status == "full_text" else item)
            if doc["id"] != identifier:
                raise ValueError(f"Municipal checkpoint identity mismatch: {identifier}")
            if status != "full_text":
                doc["acquisition_status"] = status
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
                   "--workers", str(args.workers)]
        return [command + (["--retry-failed"] if args.retry else [])]
    if source == "sp_estadual":
        return [[ingest + "sp_estadual.acquire", args.state, "--workers", str(args.workers),
                 *(["--retry-errors"] if args.retry else [])],
                [ingest + "sp_estadual.assets", args.state, "--workers", str(min(8, args.workers))],
                [ingest + "sp_estadual.normalize", args.state, args.state / "inventory/sp_estadual.jsonl",
                 args.state / "current/sp_estadual.jsonl"]]
    return [["overlay.ingest.core", "--source", source, "--store-dir", args.root / "workers" / source, "--resume"]]


def refresh(args):
    failures = {}
    for source in args.source or SOURCES:
        folder = args.root / "workers" / source
        folder.mkdir(parents=True, exist_ok=True)
        try:
            with lock(folder / "update.lock"):
                for command in worker_commands(args, source):
                    result = subprocess.run([sys.executable, "-m", *map(str, command)], check=False)
                    if result.returncode:
                        raise RuntimeError(f"{command[0]} exited {result.returncode}")
        except (OSError, RuntimeError) as exc:
            failures[source] = str(exc)
    return failures


def source_rows(args, source):
    if source == "sp_municipal" and (args.city / "acquisition/state.sqlite").is_file():
        return municipal_rows(args.city), str(args.city / "acquisition/state.sqlite")
    if source == "sp_estadual" and (args.state / "current/sp_estadual.jsonl").is_file():
        path = args.state / "current/sp_estadual.jsonl"
    elif (args.root / "workers" / source / f"{source}.jsonl").is_file():
        path = args.root / "workers" / source / f"{source}.jsonl"
    else:
        path = args.accepted / f"{source}.jsonl"
    return json_rows(path), str(path)


def materialize_source(args, stage, source):
    prior = json.loads((args.baseline / "reports" / f"{source}.json").read_text())
    manifest = yaml.safe_load((MANIFESTS / f"{source}.yaml").read_text())
    core = set(manifest.get("core_set") or [])
    rows, origin = source_rows(args, source)
    distinct, states, reasons = set(), Counter(), Counter()
    full = count = 0
    path = stage / f"{source}.jsonl"
    with path.open("x", encoding="utf-8") as out:
        for doc in rows:
            identifier = doc["id"]
            if identifier in distinct or doc.get("source_id") != source:
                raise ValueError(f"{source}: duplicate or wrong-source identity {identifier}")
            distinct.add(identifier)
            count += 1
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
                  content_gaps=dict(reasons), baseline_sha256=digest(args.baseline / f"{source}.jsonl"),
                  snapshot_sha256=digest(path), input=origin)
    if source == "sp_municipal" and Path(origin).suffix == ".sqlite":
        report["inventory_sha256"] = digest(args.city / "inventory.jsonl")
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
        reports, audits = {}, {}
        with (stage / "gaps.jsonl").open("x", encoding="utf-8") as gaps:
            for source in SOURCES:
                reports[source] = materialize_source(args, stage, source)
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
    parser.add_argument("--retry", action="store_true")
    args = parser.parse_args(argv)
    args.root.mkdir(parents=True, exist_ok=True)
    failures = refresh(args) if args.action == "update" else {}
    result = assemble(args, failures)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0 if result["complete"] else 1


if __name__ == "__main__":
    sys.exit(main())
