import io
import tarfile
from pathlib import Path

import pytest
import yaml

from overlay.ingest.parsers.federal import parser

OVERLAY = Path(__file__).resolve().parents[4]
URN = "urn:lex:br:federal:decreto:1988-04-28;95985"


@pytest.fixture
def inventory(tmp_path):
    manifest = yaml.safe_load((OVERLAY / "manifests/federal.yaml").read_text())
    manifest["core_set"] = []
    data = (OVERLAY / "fixtures/raw/federal/enacted_legalize_br_sample.md").read_bytes()
    path = tmp_path / "federal.tar.gz"
    with tarfile.open(path, "w:gz") as arc:
        info = tarfile.TarInfo("dataset/br/enacted.md")
        info.size = len(data)
        arc.addfile(info, io.BytesIO(data))
    return path, manifest


def test_archive_hydrates_discovered_act_and_keeps_both_provenances(inventory, monkeypatch):
    path, manifest = inventory
    evidence = {"id": URN, "text": "Art. 1º Texto do ato.", "articles": [{"number": "1", "text": "Art. 1º Texto do ato."}],
                "availability": "full_text", "source_url": "https://legis.senado.leg.br/norma/1/publicacao/2",
                "capture": {"role": "original_text", "sha256": "f" * 64}}
    monkeypatch.setattr(parser.official_sources, "fetch_and_parse_urn", lambda urn, manifest: evidence.copy())
    for doc in (parser.parse_inventory(path, manifest).documents[0], next(iter(parser.parse(path, manifest)))):
        assert doc["availability"] == "full_text"
        assert doc["capture"] == evidence["capture"]
        assert doc["discovery"]["capture"]["media_type"] == "text/markdown"
        assert doc["source_url"] == evidence["source_url"]


def test_failed_hydration_keeps_discovery_record_and_error(inventory, monkeypatch):
    path, manifest = inventory
    def fail(urn, manifest):
        raise OSError("publisher temporarily unavailable")
    monkeypatch.setattr(parser.official_sources, "fetch_and_parse_urn", fail)
    inv = parser.parse_inventory(path, manifest)
    assert inv.inventory_count == 1
    assert inv.documents[0]["availability"] == "metadata_only"
    assert "publisher temporarily unavailable" in inv.documents[0]["text_acquisition_error"]
