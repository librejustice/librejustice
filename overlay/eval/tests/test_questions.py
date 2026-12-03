from pathlib import Path

from overlay.eval.dataset import read_questions


def test_questions_schema():
    assert read_questions(Path(__file__).resolve().parents[1] / "questions.yaml")


def test_partial_republication_replays_from_pinned_bytes():
    import json

    import yaml
    from overlay.ingest.parsers.federal.official_sources import parse_camara_html_document

    overlay = Path(__file__).resolve().parents[2]
    captures = yaml.safe_load((overlay / "fixtures/captures.yaml").read_text())["captures"]
    capture = next(c for c in captures if c["path"].endswith("/lgpd_republicacao_parcial.html"))
    path = overlay.parent / capture["path"]
    manifest = yaml.safe_load((overlay / "manifests/federal.yaml").read_text())
    doc = parse_camara_html_document(path.read_bytes(), manifest, source_url=capture["url"],
                                     source_path=path, fetched_at=capture["fetched_at"])
    assert doc["capture"]["sha256"] == capture["sha256"]
    assert doc == json.loads((overlay / "eval/dl7_partial.json").read_text())
