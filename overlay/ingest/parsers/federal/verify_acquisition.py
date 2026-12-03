"""Reconcile an acquired federal store against the baseline inventory and captured bytes."""
import argparse
import hashlib
import json
import re
from pathlib import Path
from urllib.parse import urlsplit


def _digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verify(baseline, acquired, cache):
    rows = [json.loads(line) for line in baseline.read_text().splitlines()]
    census = {row["id"]: row for row in rows}
    if not census or len(census) != len(rows):
        raise ValueError("Empty or duplicate baseline identity")
    seen, canonical = set(), set()
    aliases, articles = {}, 0
    for line in acquired.read_text().splitlines():
        doc = json.loads(line)
        urn = doc["id"]
        discovery = doc.get("discovery", {})
        old = discovery.get("id", urn)
        if old not in census or old in seen or urn in canonical:
            raise ValueError(f"Unexpected or duplicated identity: {old} -> {urn}")
        seen.add(old)
        canonical.add(urn)
        if discovery and discovery["capture"]["sha256"] != census[old]["capture"]["sha256"]:
            raise ValueError(f"Discovery capture differs from baseline: {old}")
        if old != urn:
            lookup = discovery["identity_lookup"]
            expected = f"https://legis.senado.leg.br/dadosabertos/legislacao/lista?numero={doc['number']}"
            if lookup["url"] != expected or lookup["sha256"] != _digest(cache / f"senado_numero_{doc['number']}.xml"):
                raise ValueError(f"Missing source evidence for correction: {urn}")
            aliases[old] = urn
        if (doc["availability"] != "full_text" or not doc["articles"] or not doc["text"].strip()
                or any(not article["text"].strip() for article in doc["articles"])):
            raise ValueError(f"Missing article text: {urn}")
        url = doc["source_url"]
        senate = re.fullmatch(r"https://legis\.senado\.leg\.br/norma/(\d+)/publicacao/(\d+)", url)
        if senate:
            path = cache / ("senado_pub_%s_%s.html" % senate.groups())
        elif urlsplit(url).hostname == "www2.camara.leg.br" and url.startswith("https://"):
            path = cache / f"camara_{hashlib.sha256(url.encode()).hexdigest()[:16]}.html"
        else:
            raise ValueError(f"Unexpected publication URL: {url}")
        if _digest(path) != doc["capture"]["sha256"] or doc["capture"]["media_type"] != "text/html":
            raise ValueError(f"Publication bytes disagree: {urn}")
        articles += len(doc["articles"])
    if set(census) != seen:
        raise ValueError(f"Missing baseline identities: {sorted(set(census) - seen)}")
    return {"baseline": len(census), "full_text": len(canonical), "articles": articles,
            "aliases": aliases, "store_sha256": _digest(acquired)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("baseline", "acquired", "cache"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    print(json.dumps(verify(args.baseline, args.acquired, args.cache), indent=2))


if __name__ == "__main__":
    main()
