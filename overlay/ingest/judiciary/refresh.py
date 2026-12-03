"""Import available paired STJ deliveries from a configured starting date in publication order."""
import argparse
import fcntl
import os
import re
import subprocess
from datetime import date
from pathlib import Path
from urllib.parse import unquote, urlsplit

from .fetch import capture, catalogue


def available(resources, since):
    names = {r["url"].rsplit("/", 1)[-1] for r in resources}
    days = set()
    for name in names:
        match = re.fullmatch(r"metadados(\d{8})\.json", name)
        if match and f"textos{match[1]}.zip" in names:
            day = date.fromisoformat(match[1])
            if day >= since:
                days.add(day)
    return sorted(days)


def refresh(since, root, limit):
    connection = urlsplit(os.environ["LIBREJUSTICE_DB_URL"])
    pg_env = os.environ.copy()
    if connection.password is not None:
        pg_env["PGPASSWORD"] = unquote(connection.password)
        host = connection.netloc.rsplit("@", 1)[1]
        connection = connection._replace(netloc=f"{connection.username}@{host}")
    root.mkdir(parents=True, exist_ok=True)
    with (root / ".refresh.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        resources = catalogue()
        pending = (d for d in available(resources, since) if not (root / str(d) / ".loaded").exists())
        for _, day in zip(range(limit), pending):
            bundle = root / str(day)
            if not bundle.exists():
                capture(day, bundle, resources)
            subprocess.run(["psql", "-d", connection.geturl(), "-X", "-v", "ON_ERROR_STOP=1", "-f",
                            str(Path(__file__).with_name("load.sql").resolve())], cwd=bundle,
                           env=pg_env, check=True)
            subprocess.run(["lj-ingest", "load-stj", str(bundle / "stj.jsonl")], check=True)
            (bundle / ".loaded").touch()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("since", type=date.fromisoformat)
    parser.add_argument("root", type=Path)
    parser.add_argument("--limit", type=int, default=7)
    args = parser.parse_args()
    if args.limit < 1:
        parser.error("--limit must be positive")
    refresh(args.since, args.root.resolve(), args.limit)
