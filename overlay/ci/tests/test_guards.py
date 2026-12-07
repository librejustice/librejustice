"""Regression checks for paths added outside Git's tracked file list."""
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[3]


def test_core_guard_rejects_unlisted(tmp_path):
    decision = Path("docs/overlay/integration-decision.md")
    (tmp_path / decision.parent).mkdir(parents=True)
    shutil.copy(ROOT / decision, tmp_path / decision)
    for args in (["init"], ["add", "."], ["-c", "user.name=CI", "-c", "user.email=ci@example.org", "commit", "-m", "base"]):
        subprocess.run(["git", *args], cwd=tmp_path, check=True)
    path = tmp_path / "packages/new.rs"
    path.parent.mkdir()
    path.touch()
    result = subprocess.run(
        [sys.executable, ROOT / "overlay/ci/core_diff_guard.py"], cwd=tmp_path,
        env={**os.environ, "JL_GUARD_BASE": "HEAD"}, capture_output=True, text=True,
    )
    assert result.returncode and "packages/new.rs" in result.stderr
