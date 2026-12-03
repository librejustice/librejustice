"""Write CNJ directory and STJ journal records as CSVs for load.sql."""
import argparse
import csv
import gzip
import json
import re
from html.parser import HTMLParser
from pathlib import Path

CNJ = "https://www.cnj.jus.br/poder-judiciario/tribunais/"


class Courts(HTMLParser):
    def __init__(self):
        super().__init__()
        self.rows = {}
        self.slug = None
        self.label = []

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            url = dict(attrs).get("href", "")
            match = re.fullmatch(re.escape(CNJ) + r"([a-z0-9-]+)/?", url)
            self.slug = match[1] if match else None
            self.label = []

    def handle_data(self, text):
        if self.slug:
            self.label.append(text)

    def handle_endtag(self, tag):
        if tag == "a" and self.slug:
            label = " ".join("".join(self.label).split())
            if label:
                self.rows[self.slug] = label
            self.slug = None


def read(path):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8-sig") as source:
        return source.read()


def stage(directory, metadata, url, output):
    parser = Courts()
    parser.feed(read(directory))
    if not parser.rows:
        raise ValueError("CNJ page has no court detail links")
    with (output / "cnj.csv").open("w", newline="", encoding="utf-8") as stream:
        writer = csv.writer(stream)
        for slug, name in sorted(parser.rows.items()):
            writer.writerow(["cnj:" + slug, name, CNJ + slug + "/"])
    with (output / "stj.csv").open("w", newline="", encoding="utf-8") as stream:
        writer = csv.writer(stream)
        for row in json.loads(read(metadata)):
            writer.writerow([f"stj-br-{int(row['SeqDocumento'])}", row["tipoDocumento"],
                             row["processo"], row["dataPublicacao"], url])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("metadata", type=Path)
    parser.add_argument("metadata_url")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    stage(args.directory, args.metadata, args.metadata_url, args.output)
