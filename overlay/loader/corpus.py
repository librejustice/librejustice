"""Publish Brazilian store records in the upstream load-legal-corpus wire format."""

import fcntl
import hashlib
import json
import os
import re
import unicodedata
import tempfile
from collections import Counter
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker

from .snapshot import query, snapshot

OVERLAY = Path(__file__).resolve().parents[1]
CONFIG = json.loads((OVERLAY / "config/defaults.json").read_text())
SCHEMA = json.loads((OVERLAY / "contracts/normalized-document.schema.json").read_text())
VALIDATOR = Draft202012Validator(SCHEMA, format_checker=FormatChecker())


def documents(
    store_dir=None, state_dir=None, *, words=None, number=None, jurisdiction=None, kind=None
):
    path = snapshot(store_dir, state_dir, VALIDATOR.validate)
    yield from query(path, words, number, jurisdiction, kind)


def export_versions(versions):
    if sum(v["effective_from"] is None for v in versions) > 1:
        raise ValueError("multiple versions with an open start")
    return [
        dict(
            date_debut=v["effective_from"],
            date_fin=v.get("effective_to"),
            status=v["status"],
            texte=v["text"],
        )
        for v in versions
    ]


def source_articles(doc):
    # Legacy 1.0 records can carry article bodies as strings. Never invent a
    # statutory number for unlabelled paragraphs.
    paragraphs = []
    for article in doc["articles"]:
        if isinstance(article, dict):
            yield article
            continue
        label = re.match(r"^\s*(?:art\.?|artigo)\s*(\d+(?:-[A-Za-z]+)?)", article, re.I)
        if label:
            yield {"number": label[1], "text": article}
        else:
            paragraphs.append(article)
    if paragraphs or not doc["articles"]:
        yield {"number": "body", "text": "\n".join(paragraphs) or doc["text"]}


def articles(doc):
    # The upstream index key is local to the document. As in its multi-piece
    # corpora, a bare number denotes the first (principal) provision. Annexes
    # and transitional parts often restart numbering at one.
    used = set()
    repeats = Counter()
    for article in source_articles(doc):
        number = (
            unicodedata.normalize("NFKD", article["number"])
            .encode("ascii", "ignore")
            .decode()
            .lower()
        )
        number = re.sub(r"[^a-z0-9()]+", "-", number).strip("-")
        if number in used:
            path = article.get("title_path", "")
            section = hashlib.sha256(path.encode()).hexdigest()[:16]
            key = f"jl-section-{section}-{number}"
            repeats[key] += 1
            if repeats[key] > 1:
                key += f"-{repeats[key]}"
            yield {**article, "article_key": key}
        else:
            used.add(number)
            yield article


def observed_topic(article):
    # Capture a descriptive noun phrase from the source's enumeration or
    # statement of scope, never the list of obligations that follows it.
    phrase = re.search(
        r"\b(?:seguintes|sujeit[oa]s? (?:aos?|às?|a)(?: seguintes)?|dispõe sobre|trata d[aeo]|estabelece regras para)\s+([^:;.\n]+)",
        article["text"],
        re.IGNORECASE,
    )
    if phrase:
        subject = re.split(
            r"[,()]|\b(?:aplicáveis|previst[oa]s?|disciplinad[oa]s?|que|deverá|será)\b",
            phrase[1],
            maxsplit=1,
            flags=re.IGNORECASE,
        )[0].strip()
        if 1 <= len(subject.split()) <= 8:
            return subject
    return None


def corpus_document(doc):
    output = []
    for article in articles(doc):
        entry = {"num": article["number"], "title_path": article.get("title_path", "")}
        if "article_key" in article:
            entry["num_key"] = article["article_key"]
        if article.get("versions"):
            entry["versions"] = export_versions(article["versions"])
        elif doc["status"] in {"revoked", "unknown"}:
            # A monoversion import implicitly becomes VIGUEUR in lj-ingest.
            # The retrieval date proves the observed status on that day only.
            entry["versions"] = [
                dict(
                    date_debut=doc["fetched_at"][:10],
                    date_fin=None,
                    status=doc["status"],
                    texte=article["text"],
                )
            ]
        else:
            entry["texte"] = article["text"]
        if not article.get("versions"):
            entry["nota"] = (
                f"Redação observada na fonte em {doc['fetched_at'][:10]}. "
                "O início do intervalo marca a observação. O histórico anterior é desconhecido."
            )
            if topic := observed_topic(article):
                entry["nota"] += f" A cópia consultada menciona {topic}."
        output.append(entry)
    return dict(
        text_uid=doc["id"],
        title=doc["title"],
        nature=doc["doc_type"],
        jurisdiction=CONFIG["jurisdiction"],
        source=doc["source_id"],
        language=CONFIG["locale"].split("-")[0],
        articles=output,
        date_texte=doc["date"],
        # lj-ingest uses this only for mono-version articles. The snapshot
        # is evidence of the wording on its fetch date, not on enactment.
        effect_date=doc["fetched_at"][:10],
        source_url=doc["source_url"],
        source_asof=doc["fetched_at"][:10],
    )


def export_corpus(store_dir=None, state_dir=None):
    """Validate the full snapshot before replacing any published documents."""
    state = Path(state_dir or os.environ["LIBREJUSTICE_STATE_DIR"])
    dest = state / "ingest/corpus"
    dest.mkdir(parents=True, exist_ok=True)
    with (dest.parent / ".jl-export.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with tempfile.TemporaryDirectory(dir=dest.parent) as temp:
            staged = Path(temp)
            for doc in documents(store_dir, state):
                name = "jl-" + hashlib.sha256(doc["id"].encode()).hexdigest() + ".json"
                (staged / name).write_text(
                    json.dumps(corpus_document(doc), ensure_ascii=False)
                )
            names = sorted(p.name for p in staged.iterdir())
            for name in names:
                (staged / name).replace(dest / name)
            for stale in set(dest.glob("jl-*.json")) - {dest / name for name in names}:
                stale.unlink()
    return [dest / name for name in names]
