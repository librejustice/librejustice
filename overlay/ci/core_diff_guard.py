"""Enforce the upstream hook allowlist across commits, index and working tree."""
import os
from pathlib import Path
import re
import subprocess
import sys

import yaml


def git(*args: str) -> bytes:
    return subprocess.check_output(["git", *args])


def main() -> int:
    os.chdir(os.fsdecode(git("rev-parse", "--show-toplevel")).rstrip("\n"))
    decision = Path("docs/overlay/integration-decision.md").read_text(encoding="utf-8")
    blocks = [yaml.safe_load(block) for block in re.findall(r"```yaml\n(.*?)\n```", decision, re.S)]
    allowed = set(next(block["allowed_core_files"] for block in blocks if "allowed_core_files" in block))
    allowed.update({".github/workflows/ci.yml", "PLAN(1).md", "alternative_plan.md"})
    base = git("merge-base", os.environ.get("JL_GUARD_BASE", "upstream/main"), "HEAD").decode().strip()
    changed = set()
    for args in (
        ("diff", "--no-renames", "--name-only", "-z", base, "HEAD"),
        ("diff", "--no-renames", "--name-only", "-z", "--cached"),
        ("diff", "--no-renames", "--name-only", "-z"),
        ("ls-files", "--others", "--exclude-standard", "-z"),
    ):
        changed.update(os.fsdecode(path) for path in git(*args).split(b"\0") if path)
    offending = sorted(path for path in changed - allowed if not path.startswith(("overlay/", "docs/overlay/")))
    for path in offending:
        print(f"Outside approved overlay paths: {path}", file=sys.stderr)
    return int(bool(offending))


if __name__ == "__main__":
    raise SystemExit(main())
