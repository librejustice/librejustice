"""Capture one publication date from STJ and the current CNJ court directory."""
import argparse
import hashlib
import json
import shutil
from datetime import date, datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from urllib.request import urlopen

from .replay import replay
from .stage import CNJ, stage

DATASET = "a2cd85cc-1391-4ebc-aeed-a45dd75a7987"
SITE = "https://dadosabertos.web.stj.jus.br"


def delivery(resources, filename):
    urls = {r["url"] for r in resources if r["url"].startswith(f"{SITE}/dataset/{DATASET}/resource/")
            and r["url"].endswith("/download/" + filename)}
    if len(urls) != 1:
        raise ValueError(f"{filename}: expected one official resource, found {len(urls)}")
    return urls.pop()


def catalogue():
    with urlopen(f"{SITE}/api/3/action/package_show?id={DATASET}", timeout=60) as reply:
        return json.load(reply)["result"]["resources"]


def capture(day, destination, resources=None):
    if destination.exists():
        raise FileExistsError(destination)
    stamp = day.strftime("%Y%m%d")
    if resources is None:
        resources = catalogue()
    metadata, texts = "metadados" + stamp + ".json", "textos" + stamp + ".zip"
    urls = {name: delivery(resources, name) for name in (metadata, texts)}
    urls["tribunais.html"] = CNJ
    with TemporaryDirectory(dir=destination.parent) as temporary:
        bundle = Path(temporary) / "delivery"
        bundle.mkdir()
        evidence = {}
        for name, url in urls.items():
            with urlopen(url, timeout=90) as source, (bundle / name).open("wb") as out:
                shutil.copyfileobj(source, out)
            with (bundle / name).open("rb") as raw:
                evidence[name] = {"url": url, "sha256": hashlib.file_digest(raw, "sha256").hexdigest(),
                                  "retrieved_at": datetime.now(timezone.utc).isoformat()}
        stage(bundle / "tribunais.html", bundle / metadata, urls[metadata], bundle)
        with (bundle / "stj.jsonl").open("w", encoding="utf-8") as output:
            replay(bundle / metadata, bundle / texts, urls[texts], output=output)
        (bundle / "sources.json").write_text(json.dumps(evidence, indent=2) + "\n")
        bundle.rename(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("day", type=date.fromisoformat)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    capture(args.day, args.destination)
