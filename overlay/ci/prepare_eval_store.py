"""Build an isolated, offline benchmark store from verified publisher captures."""
import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import yaml

from overlay.contracts.tests.check_captures import verify_captures
from overlay.ingest.core.runner import resolve_parser
from overlay.ingest.parsers.federal.official_sources import parse_senado_document

ROOT = Path(__file__).resolve().parents[2]
SAMPLES = {
    "federal": ("sample.json", "lgpd_camara_updated.html"),
    "sp_estadual": ("sample.json", "lc863_1999_versioned.html"),
    "sp_municipal": ("sample.json", "lei13392_2002_consolidated.html"),
    "cvm": ("sample.json",),
}


def _parse_capture(path, parser, manifest, capture):
    senate_record = path.with_suffix(".xml")
    if manifest["source_id"] == "federal" and senate_record.is_file():
        raw = path.read_bytes()
        yield parse_senado_document(
            {"senado_xml": senate_record.read_text(), "url": capture["url"], "fetched_at": capture["fetched_at"]},
            manifest, html_override=raw.decode("utf-8"),
            consolidated_override=capture["role"] == "consolidated_text", capture_bytes=raw,
            capture_media_type=capture["media_type"], capture_role=capture["role"],
        )
    else:
        yield from parser.parse(path, manifest)


def prepare(destination):
    errors = verify_captures(ROOT)
    if errors:
        raise ValueError("\n".join(errors))
    captures = yaml.safe_load((ROOT / "overlay/fixtures/captures.yaml").read_text())["captures"]
    provenance = {row["path"]: row for row in captures}
    destination = destination.resolve()
    if destination.exists():
        raise FileExistsError(f"Benchmark store already exists: {destination}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=destination.parent) as tmp:
        store = Path(tmp) / "store"
        store.mkdir()
        for source, names in SAMPLES.items():
            raw = ROOT / "overlay/fixtures/raw" / source
            manifest = yaml.safe_load((ROOT / f"overlay/manifests/{source}.yaml").read_text())
            parser = resolve_parser(manifest["parser"])
            documents = {}
            inputs = [raw / n for n in names]
            inputs.extend(sorted(p for p in raw.glob("eval-*") if p.suffix != ".xml"))
            for path in inputs:
                capture = provenance[path.relative_to(ROOT).as_posix()]
                for doc in _parse_capture(path, parser, manifest, capture):
                    if path.suffix != ".json":
                        doc["source_url"] = capture["url"]
                        doc["fetched_at"] = capture["fetched_at"]
                        if "capture" in doc:
                            doc["capture"]["retrieved_at"] = capture["fetched_at"]
                    if doc["id"] in documents:
                        raise ValueError(f"Ambiguous benchmark input for {doc['id']}")
                    documents[doc["id"]] = doc
            with (store / f"{source}.jsonl").open("w", encoding="utf-8") as output:
                for key in sorted(documents):
                    output.write(json.dumps(documents[key], ensure_ascii=False) + "\n")
            print(f"{source}: {len(documents)} parsed records")
        store.rename(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory to create")
    prepare(parser.parse_args().destination)
