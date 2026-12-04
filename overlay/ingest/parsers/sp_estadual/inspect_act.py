"""Export hash-verifiable source files and an ordered local reader for one state act."""
import argparse
import gzip
import hashlib
import html
import json
from pathlib import Path
import sqlite3
import tempfile

from .acquire import database_path
from .assets import attachments, asset_urls, media_type


def inspect(root, act_id, destination):
    if destination.exists():
        raise FileExistsError(f"Choose a new output directory: {destination}")
    with sqlite3.connect(f"{database_path(root).resolve().as_uri()}?mode=ro", uri=True) as db:
        row = db.execute("SELECT state,listing,url,sha,fetched FROM acts WHERE id=?", (act_id,)).fetchone()
        if not row:
            raise ValueError("Unknown ALESP idNorma")
        state, listing, url, sha, stamp = row
        tables = {r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        page = db.execute("SELECT url,sha,fetched,excerpt FROM gazette_records WHERE id=? AND sha IS NOT NULL",
                          (act_id,)).fetchone() if "gazette_records" in tables else None
        coverage = "act_source"
        excerpt = None
        candidates = []
        if state != "captured" and "gazette_candidates" in tables:
            from .gazette_pages import candidate_files
            candidates = candidate_files(db, act_id)
        if page and (state != "captured" or page[1] == sha):
            url, sha, stamp, excerpt = page
            coverage = "verified_gazette_excerpt" if excerpt else "gazette_page_only"
        elif candidates:
            url, sha, stamp = (candidates[0][key] for key in ("url", "sha256", "retrieved_at"))
            coverage = "gazette_page_candidates"
        elif state != "captured":
            raise ValueError(f"The official act response has not been captured: {state}")
        blob = f"blobs/{sha[:2]}/{sha}.gz"
        with gzip.open(root / blob) as source:
            raw = source.read()
        source = {"sequence": 0, "url": url, "sha256": sha, "retrieved_at": stamp,
                  "file": blob, "media_type": media_type(raw) if raw.startswith(b"%PDF-") else "text/html",
                  "status": "captured"}
        expected = asset_urls(raw, url)
        has_assets = db.execute("SELECT 1 FROM sqlite_master WHERE name='archives'").fetchone()
        _, existing = attachments(db, act_id) if has_assets else (None, [])
        by_url = {r["url"]: r for r in existing}
        ordered = candidates if coverage == "gazette_page_candidates" else [source]
        for n, link in enumerate(expected, 1):
            saved = by_url.get(link, {"url": link, "sha256": None, "retrieved_at": None,
                                      "status": "awaiting_download", "media_type": None, "file": None})
            ordered.append({**saved, "sequence": n})
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as folder:
        stage = Path(folder) / "act"
        stage.mkdir()
        view = []
        for row in ordered:
            archive = row.pop("file")
            link = html.escape(row["url"], quote=True)
            if not archive:
                view.append(f'<li><a href="{link}">Fonte oficial</a> — download pendente</li>')
                continue
            with gzip.open(root / archive) as saved:
                payload = saved.read()
            if hashlib.sha256(payload).hexdigest() != row["sha256"]:
                raise ValueError(f"Source integrity check failed: {archive}")
            suffix = {"text/html": "html", "application/pdf": "pdf", "image/jpeg": "jpg",
                      "image/png": "png", "image/tiff": "tiff", "image/gif": "gif", "text/csv": "csv",
                      "application/zip": "zip",
                      "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet": "xlsx",
                      "application/vnd.openxmlformats-officedocument.wordprocessingml.document": "docx",
                      "application/vnd.oasis.opendocument.spreadsheet": "ods"}.get(row["media_type"], "bin")
            name = f"{row['sequence']:04d}.{suffix}"
            (stage / name).write_bytes(payload)
            row["file"] = name
            review = root / "reviews" / row["sha256"][:2] / (row["sha256"] + ".json.gz")
            if row["status"] == "ocr_requires_review" and review.is_file():
                with gzip.open(review) as stored:
                    draft = json.load(stored)
                if draft["source_sha256"] != row["sha256"]:
                    raise ValueError("OCR draft has a different source digest")
                draft_name = f"{row['sequence']:04d}-ocr.json"
                (stage / draft_name).write_text(json.dumps(draft, ensure_ascii=False))
                row["unverified_ocr_draft"] = draft_name
            if row["sequence"] == 0 and coverage in ("gazette_page_only", "verified_gazette_excerpt"):
                row["scope"] = "gazette_page"
            preview = (f'<img loading="lazy" src="{name}" alt="Anexo {row["sequence"]}">'
                       if row["media_type"].startswith("image/") else "")
            if "unverified_ocr_draft" in row:
                preview += f'<p><a href="{row["unverified_ocr_draft"]}">Rascunho de OCR não verificado</a></p>'
            view.append(f'<li><a href="{name}">Arquivo {row["sequence"]}</a> · <a href="{link}">Fonte oficial</a>{preview}</li>')
        manifest = {"idNorma": act_id, "inventory_record": json.loads(listing), "coverage": coverage,
                    "all_source_files_archived": coverage == "act_source" and all(r.get("file") for r in ordered), "files": ordered}
        if excerpt:
            body = excerpt.encode()
            (stage / "ato.txt").write_bytes(body)
            manifest["verified_excerpt"] = {"file": "ato.txt", "sha256": hashlib.sha256(body).hexdigest(),
                                             "source_sequence": 0, "method": "bounded_gazette_segment"}
            view.insert(0, '<li><a href="ato.txt">Texto da decisão identificada</a></li>')
        (stage / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2))
        (stage / "index.html").write_text('<!doctype html><html lang="pt-BR"><meta charset="utf-8">'
            '<meta name="viewport" content="width=device-width"><style>img{display:block;max-width:100%;height:auto}'
            'li{margin-bottom:1em}</style><title>Arquivos oficiais</title><h1>Arquivos oficiais</h1>'
            '<a href="manifest.json">Manifesto de proveniência</a><ol>' + "".join(view) + '</ol></html>')
        stage.rename(destination)
    return manifest


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    cli.add_argument("id_norma")
    cli.add_argument("destination", type=Path)
    args = cli.parse_args()
    inspect(args.directory, args.id_norma, args.destination)
