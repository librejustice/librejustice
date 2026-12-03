from datetime import date
from types import SimpleNamespace

from overlay.ingest.judiciary import refresh as worker


def test_reused_archive_does_not_skip_a_fresh_database(tmp_path, monkeypatch):
    day = date(2021, 1, 4)
    bundle = tmp_path / day.isoformat()
    bundle.mkdir()
    (bundle / ".loaded").touch()
    resources = [
        {"url": "https://example.test/download/" + name}
        for name in ("metadados20210104.json", "textos20210104.zip")
    ]
    monkeypatch.setenv("LIBREJUSTICE_DB_URL", "postgresql://localhost/test")
    monkeypatch.setattr(worker, "catalogue", lambda: resources)
    loaded = set()
    imports = []

    def run(command, **kwargs):
        if command[0] == "lj-ingest":
            imports.append(command[-1])
        elif "-Atc" in command:
            return SimpleNamespace(stdout="\n".join(loaded))
        elif "input" in kwargs:
            assert command[-1] == "day=2021-01-04"
            loaded.add(day.isoformat())

    monkeypatch.setattr(worker.subprocess, "run", run)
    worker.refresh(day, tmp_path, 1)
    worker.refresh(day, tmp_path, 1)
    assert imports == [str(bundle / "stj.jsonl")]
