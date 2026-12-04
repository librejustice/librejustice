"""Summarize the resumable ALESP archive without counting a scan as searchable text."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import sqlite3

from .acquire import database_path
from .assets import SCAN_REVISION, TRANSCRIPTION_REVISION


def report(root):
    db = sqlite3.connect(f"{database_path(root).resolve().as_uri()}?mode=ro", uri=True, timeout=60)
    try:
        db.execute("BEGIN")
        states = dict(db.execute("SELECT state,COUNT(*) FROM acts GROUP BY state"))
        tables = {r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        result = {"generated_at": datetime.now(timezone.utc).isoformat(), "inventory": sum(states.values()),
                  "act_responses": states}
        if "archives" in tables:
            result["attachment_urls_discovered"] = db.execute("SELECT COUNT(DISTINCT url) FROM source_assets").fetchone()[0]
            result["attachment_references"] = db.execute("SELECT COUNT(*) FROM source_assets").fetchone()[0]
            result["attachments_archived"] = db.execute("SELECT COUNT(*) FROM archives WHERE sha IS NOT NULL").fetchone()[0]
            result["attachments_transcribed"] = (db.execute("""
                SELECT COUNT(*) FROM assets a JOIN transcription_revision v ON v.url=a.url AND v.revision=?
                JOIN archives c ON c.url=a.url AND c.sha=a.sha WHERE a.text IS NOT NULL
            """, (TRANSCRIPTION_REVISION,)).fetchone()[0] if "transcription_revision" in tables else 0)
            result["transcription_errors"] = dict(db.execute("SELECT error,COUNT(*) FROM assets WHERE error IS NOT NULL GROUP BY error"))
            result["acts_examined_for_attachments"] = (db.execute("""
                SELECT COUNT(*) FROM acts a JOIN ordered_asset_scan s ON s.id=a.id AND s.sha=a.sha
                JOIN asset_scan_revision v ON v.id=a.id AND v.revision=? WHERE a.state='captured'
            """, (SCAN_REVISION,)).fetchone()[0] if "asset_scan_revision" in tables else 0)
            result["acts_with_all_discovered_files"] = (db.execute("""
                SELECT COUNT(*) FROM acts a JOIN ordered_asset_scan s ON s.id=a.id AND s.sha=a.sha
                JOIN asset_scan_revision v ON v.id=a.id AND v.revision=?
                WHERE a.state='captured' AND NOT EXISTS(
                    SELECT 1 FROM source_assets r LEFT JOIN archives c ON c.url=r.url
                    WHERE r.id=a.id AND c.sha IS NULL)
            """, (SCAN_REVISION,)).fetchone()[0] if "asset_scan_revision" in tables else 0)
        if "finance_review" in tables:
            result["finance_fallback"] = dict(db.execute("SELECT status,COUNT(*) FROM finance_review GROUP BY status"))
        return result
    finally:
        db.close()


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("directory", type=Path)
    args = cli.parse_args()
    print(json.dumps(report(args.directory), indent=2, ensure_ascii=False))
