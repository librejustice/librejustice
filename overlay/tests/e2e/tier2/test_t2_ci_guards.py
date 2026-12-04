"""Tier 2 (boundary, error & invalid-input) E2E tests for F9: CI & Upstream Sync Guards."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path

from overlay.tests.e2e.harness import FIXED_NOW, import_target


def _git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", *args],
        cwd=str(cwd),
        capture_output=True,
        text=True,
        check=False,
    )


def _find_core_diff_guard(ci_dir: Path) -> Path | None:
    if not ci_dir.is_dir():
        return None
    for pattern in (
        "*core*diff*.py",
        "*core*diff*.sh",
        "*core*guard*.py",
        "*core*guard*.sh",
        "*guard*.py",
        "*guard*.sh",
    ):
        for candidate in sorted(ci_dir.glob(pattern)):
            if candidate.is_file() and candidate.name not in {"lint_i18n.py", "merge_dry_run.sh"}:
                return candidate
    return None


def _copy_isolated_i18n_repo(repo_root: Path, tmp_path: Path) -> Path:
    tmp_repo = tmp_path / "repo"
    (tmp_repo / "overlay").mkdir(parents=True, exist_ok=True)
    shutil.copytree(repo_root / "overlay" / "ci", tmp_repo / "overlay" / "ci")
    shutil.copytree(repo_root / "overlay" / "locales", tmp_repo / "overlay" / "locales")
    shutil.copy2(repo_root / "overlay" / "Makefile", tmp_repo / "overlay" / "Makefile")
    if (repo_root / "docs" / "overlay").is_dir():
        shutil.copytree(repo_root / "docs" / "overlay", tmp_repo / "docs" / "overlay")
    i18n_dst = tmp_repo / "packages" / "lj-web" / "src" / "i18n"
    i18n_dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(repo_root / "packages" / "lj-web" / "src" / "i18n", i18n_dst)
    return tmp_repo


def _run_isolated_lint(tmp_repo: Path) -> subprocess.CompletedProcess[str]:
    env = os.environ.copy()
    env["PYTHONPATH"] = str(tmp_repo)
    env["UV_OFFLINE"] = "1"
    env["JL_FIXED_NOW"] = FIXED_NOW
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return subprocess.run(
        [sys.executable, str(tmp_repo / "overlay" / "ci" / "lint_i18n.py")],
        cwd=str(tmp_repo / "overlay"),
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )


def test_t2_f9_lint_i18n_flags_missing_key_in_isolated_copy(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    lint_script = overlay_root / "ci" / "lint_i18n.py"
    assert lint_script.is_file(), f"Missing {lint_script}"

    tmp_repo = _copy_isolated_i18n_repo(repo_root, tmp_path)
    dates_path = tmp_repo / "overlay" / "locales" / "pt-BR" / "dates.json"
    assert dates_path.is_file(), f"Missing {dates_path}"
    dates_data = json.loads(dates_path.read_text(encoding="utf-8"))
    removed = dates_data.pop("from", None)
    assert removed is not None, "Expected key 'from' in pt-BR/dates.json"
    dates_path.write_text(json.dumps(dates_data, ensure_ascii=False, indent=2), encoding="utf-8")

    proc = _run_isolated_lint(tmp_repo)
    assert proc.returncode != 0, (
        f"Expected lint_i18n to fail on missing key 'from', got rc=0\n"
        f"stdout={proc.stdout}\nstderr={proc.stderr}"
    )
    combined = f"{proc.stdout}\n{proc.stderr}"
    assert "from" in combined or "missing" in combined.lower() or "parity" in combined.lower()


def test_t2_f9_lint_i18n_rejects_extra_non_jl_key_but_allows_jl_namespace(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    lint_script = overlay_root / "ci" / "lint_i18n.py"
    assert lint_script.is_file(), f"Missing {lint_script}"

    tmp_repo = _copy_isolated_i18n_repo(repo_root, tmp_path)
    # Clean catalog already includes jl.* namespace keys in jl.json -> must pass
    clean_proc = _run_isolated_lint(tmp_repo)
    assert clean_proc.returncode == 0, (
        f"Clean catalog (with jl.* namespace) failed:\n"
        f"stdout={clean_proc.stdout}\nstderr={clean_proc.stderr}"
    )

    # Inject an extra unmapped key outside jl.* into dates.json -> must fail
    dates_path = tmp_repo / "overlay" / "locales" / "pt-BR" / "dates.json"
    dates_data = json.loads(dates_path.read_text(encoding="utf-8"))
    dates_data["bogus_unmapped_key"] = "Chave inexistente fora de jl.*"
    dates_path.write_text(json.dumps(dates_data, ensure_ascii=False, indent=2), encoding="utf-8")

    bad_proc = _run_isolated_lint(tmp_repo)
    assert bad_proc.returncode != 0, (
        f"Expected lint_i18n to reject extra non-jl.* key, got rc=0\n"
        f"stdout={bad_proc.stdout}\nstderr={bad_proc.stderr}"
    )


def test_t2_f9_merge_dry_run_detects_conflict_and_leaves_tree_clean(
    overlay_root: Path, tmp_path: Path
) -> None:
    merge_script = overlay_root / "ci" / "merge_dry_run.sh"
    assert merge_script.is_file(), f"Missing {merge_script}"

    bare = tmp_path / "upstream.git"
    assert _git(tmp_path, "init", "--bare", "-b", "main", str(bare)).returncode == 0

    repo = tmp_path / "repo"
    repo.mkdir()
    assert _git(repo, "init", "-b", "main").returncode == 0
    assert _git(repo, "config", "user.name", "Test Bot").returncode == 0
    assert _git(repo, "config", "user.email", "test@example.invalid").returncode == 0

    shutil.copytree(overlay_root / "ci", repo / "overlay" / "ci", dirs_exist_ok=True)
    shared = repo / "shared_conflict.txt"
    shared.write_text("line1: baseline\n", encoding="utf-8")
    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "chore: baseline").returncode == 0
    assert _git(repo, "remote", "add", "upstream", str(bare)).returncode == 0
    assert _git(repo, "push", "-u", "upstream", "main").returncode == 0

    # Conflicting commit on upstream/main
    upstream_work = tmp_path / "upstream_work"
    assert _git(tmp_path, "clone", str(bare), str(upstream_work)).returncode == 0
    assert _git(upstream_work, "config", "user.name", "Upstream").returncode == 0
    assert _git(upstream_work, "config", "user.email", "upstream@example.invalid").returncode == 0
    (upstream_work / "shared_conflict.txt").write_text("line1: upstream change\n", encoding="utf-8")
    assert _git(upstream_work, "add", "shared_conflict.txt").returncode == 0
    assert _git(upstream_work, "commit", "-m", "feat: upstream edit").returncode == 0
    assert _git(upstream_work, "push", "origin", "main").returncode == 0

    # Conflicting commit on local main
    shared.write_text("line1: local overlay conflict\n", encoding="utf-8")
    assert _git(repo, "add", "shared_conflict.txt").returncode == 0
    assert _git(repo, "commit", "-m", "feat: local edit").returncode == 0
    assert _git(repo, "fetch", "upstream").returncode == 0

    proc = subprocess.run(
        ["bash", str(repo / "overlay" / "ci" / "merge_dry_run.sh")],
        cwd=str(repo),
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode != 0, (
        f"Expected merge_dry_run.sh to fail on conflict, got rc=0\n"
        f"stdout={proc.stdout}\nstderr={proc.stderr}"
    )
    status = _git(repo, "status", "--porcelain")
    assert status.stdout.strip() == "", f"Working tree dirty after conflict abort: {status.stdout!r}"
    assert _git(repo, "rev-parse", "-q", "--verify", "MERGE_HEAD").returncode != 0


def test_t2_f9_core_diff_guard_rejects_unlisted_core_file(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    guard_script = _find_core_diff_guard(overlay_root / "ci")
    assert guard_script is not None, f"Missing core-diff guard under {overlay_root / 'ci'}"

    bare = tmp_path / "upstream.git"
    assert _git(tmp_path, "init", "--bare", "-b", "main", str(bare)).returncode == 0

    repo = tmp_path / "repo"
    repo.mkdir()
    assert _git(repo, "init", "-b", "main").returncode == 0
    assert _git(repo, "config", "user.name", "Test Bot").returncode == 0
    assert _git(repo, "config", "user.email", "test@example.invalid").returncode == 0

    shutil.copytree(overlay_root / "ci", repo / "overlay" / "ci", dirs_exist_ok=True)
    (repo / "docs" / "overlay").mkdir(parents=True, exist_ok=True)
    shutil.copy2(
        repo_root / "docs" / "overlay" / "integration-decision.md",
        repo / "docs" / "overlay" / "integration-decision.md",
    )

    unlisted_committed = repo / "packages" / "lj-store" / "src" / "lib.rs"
    unlisted_unstaged = repo / "apps" / "lj-ingest" / "src" / "main.rs"
    for p in (unlisted_committed, unlisted_unstaged):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("// baseline\n", encoding="utf-8")

    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "chore: baseline").returncode == 0
    assert _git(repo, "remote", "add", "upstream", str(bare)).returncode == 0
    assert _git(repo, "remote", "add", "origin", str(bare)).returncode == 0
    assert _git(repo, "push", "-u", "upstream", "main").returncode == 0
    assert _git(repo, "fetch", "origin").returncode == 0
    assert _git(repo, "checkout", "-b", "feat/unauthorized-core-edit").returncode == 0

    unlisted_committed.write_text("// unauthorized core edit committed\n", encoding="utf-8")
    assert _git(repo, "add", str(unlisted_committed.relative_to(repo))).returncode == 0
    assert _git(repo, "commit", "-m", "feat: unauthorized edit").returncode == 0
    unlisted_unstaged.write_text("// unauthorized core edit unstaged\n", encoding="utf-8")

    copied_guard = repo / "overlay" / "ci" / guard_script.name
    env = os.environ.copy()
    env["PYTHONPATH"] = str(repo)
    env["UV_OFFLINE"] = "1"
    env["JL_FIXED_NOW"] = FIXED_NOW
    if copied_guard.suffix == ".py":
        proc = subprocess.run(
            [sys.executable, str(copied_guard)],
            cwd=str(repo),
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
    else:
        proc = subprocess.run(
            ["bash", str(copied_guard)],
            cwd=str(repo),
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    assert proc.returncode != 0, (
        f"Expected core-diff guard to reject unlisted core file, got rc=0\n"
        f"stdout={proc.stdout}\nstderr={proc.stderr}"
    )
    combined = f"{proc.stdout}\n{proc.stderr}"
    assert (
        "packages/lj-store/src/lib.rs" in combined
        or "apps/lj-ingest/src/main.rs" in combined
    ), f"Expected offending path in guard output, got:\n{combined}"


def test_t2_f9_tampered_one_byte_capture_fails_ci_check(
    repo_root: Path, fixtures_root: Path, tmp_path: Path
) -> None:
    check_captures = import_target("overlay.contracts.tests.check_captures")
    tmp_repo = tmp_path / "repo"
    dst_fixtures = tmp_repo / "overlay" / "fixtures"
    dst_fixtures.mkdir(parents=True, exist_ok=True)
    shutil.copy2(fixtures_root / "captures.yaml", dst_fixtures / "captures.yaml")
    shutil.copytree(fixtures_root / "raw", dst_fixtures / "raw")

    dst_script = tmp_repo / "overlay" / "contracts" / "tests" / "check_captures.py"
    dst_script.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(repo_root / "overlay" / "contracts" / "tests" / "check_captures.py", dst_script)

    target = dst_fixtures / "raw" / "federal" / "lgpd_camara_updated.html"
    raw_bytes = bytearray(target.read_bytes())
    raw_bytes[0] ^= 0x01  # flip 1 bit/byte
    target.write_bytes(bytes(raw_bytes))

    errors = check_captures.verify_captures(tmp_repo)
    assert errors, "Expected sha256 mismatch error on 1-byte tampered capture"
    assert any("sha256 mismatch" in err for err in errors), errors

    proc = subprocess.run(
        [sys.executable, str(dst_script)],
        cwd=str(tmp_repo),
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode != 0
    assert "sha256 mismatch" in proc.stderr

    # Real repo fixtures must remain clean
    assert check_captures.verify_captures(repo_root) == []


def test_t2_f9_makefile_delegates_without_not_implemented_on_ci_targets(
    overlay_root: Path,
) -> None:
    assert (overlay_root / "ci" / "lint_i18n.py").is_file(), "Missing overlay/ci/lint_i18n.py"
    assert (overlay_root / "ci" / "merge_dry_run.sh").is_file(), "Missing overlay/ci/merge_dry_run.sh"

    makefile_text = (overlay_root / "Makefile").read_text(encoding="utf-8")
    assert "ci/lint_i18n.py" in makefile_text
    assert "ci/merge_dry_run.sh" in makefile_text

    for target in ("lint-i18n", "merge-dry-run"):
        dry = subprocess.run(
            ["make", "-C", str(overlay_root), "-n", target],
            capture_output=True,
            text=True,
            check=False,
        )
        assert dry.returncode == 0, f"make -n {target} failed: {dry.stderr}"
