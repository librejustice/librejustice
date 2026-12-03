"""Integration checks against a freshly migrated, isolated native PostgreSQL database."""

import datetime as dt
import hashlib
import json
import os
import unittest
from io import BytesIO
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

if not os.environ.get("LIBREJUSTICE_DB_URL"):
    raise unittest.SkipTest("PNCP integration requires a migrated disposable PostgreSQL database")

import psycopg

from overlay.native import pncp

FIXTURES = Path(__file__).resolve().parents[1] / "fixtures/raw/pncp"


class PublicationReplay(unittest.TestCase):
    def test_native_rows_evidence_and_resume(self):
        day = dt.date(2026, 10, 1)
        body = (FIXTURES / "20261001-SP-6-1.json").read_bytes()
        args = SimpleNamespace(
            start=day, end=day, uf="SP", mode=6, capture=None, page=1, max_pages=1
        )
        with psycopg.connect(os.environ["LIBREJUSTICE_DB_URL"], autocommit=True) as db:
            with patch.object(
                pncp.urllib.request, "urlopen", return_value=BytesIO(body)
            ) as fetch:
                pncp.refresh(db, args)
                self.assertEqual(
                    fetch.call_args.args, (pncp.page_url(day, "SP", 6, 1),)
                )
            with patch.object(
                pncp.urllib.request, "urlopen", side_effect=TimeoutError
            ) as fetch:
                with self.assertRaises(TimeoutError):
                    pncp.refresh(db, args)
                self.assertEqual(
                    fetch.call_args.args, (pncp.page_url(day, "SP", 6, 2),)
                )
            for path in sorted(FIXTURES.glob("*.json")):
                raw = path.read_bytes()
                args.capture = path
                args.start = args.end = dt.datetime.strptime(
                    path.name[:8], "%Y%m%d"
                ).date()
                pncp.refresh(db, args)
                pncp.refresh(db, args)
                digest = hashlib.sha256(raw).hexdigest()
                self.assertEqual(
                    bytes(
                        db.execute(
                            "SELECT body FROM jl_pncp_capture WHERE digest=%s",
                            (digest,),
                        ).fetchone()[0]
                    ),
                    raw,
                )
                for row in json.loads(raw)["data"]:
                    source = "pncp:" + row["numeroControlePNCP"]
                    record = db.execute(
                        """
                        SELECT a.details, a.echeance, s.url_avis, e.entity_uid
                        FROM annonce_source s JOIN annonce a ON a.uid=s.annonce_uid
                        JOIN annonce_entity e ON a.uid=e.annonce_uid
                        WHERE s.source_uid=%s""",
                        (source,),
                    ).fetchall()
                    self.assertEqual(len(record), 1)
                    details, deadline, notice, entity = record[0]
                    self.assertEqual(details["pncp"], row)
                    self.assertEqual(details["capture_sha256"], digest)
                    self.assertEqual(
                        deadline, pncp.instant(row["dataEncerramentoProposta"])
                    )
                    self.assertEqual(entity, "cnpj:" + row["orgaoEntidade"]["cnpj"])
                    self.assertEqual(notice, details["liens"][0]["avis"])
                    if row["valorTotalEstimado"] is not None:
                        self.assertEqual(
                            details["montant_estime"],
                            {"valeur": row["valorTotalEstimado"], "devise": "BRL"},
                        )
