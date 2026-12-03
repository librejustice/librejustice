"""Integration regression for a disposable, migrated native PostgreSQL database.

Run inside the native cron container with JL_NATIVE_DISPOSABLE_DB=1 and the
usual database URL. Uses the packaged lj-ingest binary for load and precompute.
"""

import json
import os
import subprocess
import tempfile
import unittest
import uuid
from pathlib import Path


@unittest.skipUnless(
    os.environ.get("JL_NATIVE_DISPOSABLE_DB") == "1",
    "requires disposable migrated PostgreSQL",
)
class IncrementalImport(unittest.TestCase):
    def test_preserve_observations_and_retry_native_precompute(self):
        import psycopg

        from overlay.native.sync import synchronize

        suffix = uuid.uuid4().hex
        original = {
            "id": f"urn:jl:fixture_stub:lei:2024-01-15;{suffix}",
            "source_id": "fixture_stub",
            "jurisdiction": "br.federal",
            "doc_type": "lei",
            "number": suffix,
            "date": "2024-01-15",
            "title": "Teste de importação " + suffix,
            "text": "Primeira redação integral.",
            "articles": [],
            "consolidated": True,
            "status": "in_force",
            "licence": "Test fixture",
            "source_url": "https://example.org/test",
            "fetched_at": "2026-12-02T23:02:25Z",
            "schema_version": "1.0.0",
        }
        newer = {
            **original,
            "fetched_at": "2026-12-03T23:02:25Z",
            "text": "Segunda redação integral.",
        }
        url = os.environ["LIBREJUSTICE_DB_URL"]

        def fail_precompute(args, *, check, env):
            if args[-1] == "precompute":
                raise RuntimeError("injected failure after native load")
            return subprocess.run(args, check=check, env=env)

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            store = root / "store"
            store.mkdir()
            handoff = store / "source.jsonl"

            def sync(run=subprocess.run):
                with psycopg.connect(url, autocommit=True) as db:
                    synchronize(db, store, root, run)

            handoff.write_text(json.dumps(original) + "\n")
            sync()
            handoff.write_text(json.dumps(newer) + "\n")
            with self.assertRaisesRegex(RuntimeError, "injected failure"):
                sync(fail_precompute)
            with psycopg.connect(url) as db:
                observed = db.execute(
                    """SELECT o.payload->>'text' FROM jl_native_observation o
                    JOIN jl_native_applied a USING(uid,digest) WHERE o.uid=%s""",
                    (original["id"],),
                ).fetchone()
                self.assertEqual(observed, (original["text"],))
            sync()
            # An older replay or a metadata downgrade must preserve the observed revision.
            handoff.write_text(
                json.dumps(original)
                + "\n"
                + json.dumps({**newer, "availability": "metadata_only"})
                + "\n"
            )
            sync(lambda *args, **kwargs: self.fail("older handoff triggered reimport"))
            handoff.write_text(
                json.dumps({**newer, "text": "Conflicting simultaneous capture."})
                + "\n"
            )
            with self.assertRaises(psycopg.errors.UniqueViolation):
                sync()
            with psycopg.connect(url) as db:
                uid = (original["id"],)
                self.assertEqual(
                    db.execute(
                        "SELECT count(*) FROM jl_native_observation WHERE uid=%s", uid
                    ).fetchone(),
                    (2,),
                )
                self.assertEqual(
                    db.execute(
                        "SELECT texte FROM legal_article WHERE text_uid=%s AND num_key='body'",
                        uid,
                    ).fetchone(),
                    (newer["text"],),
                )


if __name__ == "__main__":
    unittest.main()
