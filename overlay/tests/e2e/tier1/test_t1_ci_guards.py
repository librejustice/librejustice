"""Tier 1 (happy-path) E2E tests for F9: CI & Upstream Sync Guards."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from typing import Any

import yaml

from overlay.tests.e2e.harness import import_target, run_overlay_cli

ALLOWED_CORE_FILES_17 = (
    "Cargo.toml",
    "packages/lj-norm/src/jurisdictions.rs",
    "packages/lj-norm/src/referential_labels.rs",
    "packages/lj-dtos/src/lib.rs",
    "packages/lj-api/Cargo.toml",
    "packages/lj-api/src/config.rs",
    "packages/lj-api/src/routes.rs",
    "packages/lj-api/src/state.rs",
    "packages/lj-api/src/lib.rs",
    "packages/lj-api/src/overlay_qa.rs",
    "packages/lj-web/Cargo.toml",
    "packages/lj-web/build.rs",
    "packages/lj-web/src/i18n/mod.rs",
    "packages/lj-web/src/jurisdiction.rs",
    "packages/lj-web/src/app.rs",
    "apps/lj-server/src/main.rs",
    "apps/lj-ingest/src/pipeline/slugs.rs",
)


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
    for pattern in ("*core*diff*.py", "*core*diff*.sh", "*core*guard*.py", "*core*guard*.sh", "*guard*.py", "*guard*.sh"):
        for candidate in sorted(ci_dir.glob(pattern)):
            if candidate.is_file() and candidate.name not in {"lint_i18n.py", "merge_dry_run.sh"}:
                return candidate
    return None


def _run_ci_script(script: Path, *, cwd: Path) -> subprocess.CompletedProcess[str]:
    if script.suffix == ".py":
        return run_overlay_cli([str(script)], cwd=cwd, module=None)
    return subprocess.run(
        ["bash", str(script)],
        cwd=str(cwd),
        capture_output=True,
        text=True,
        check=False,
    )


def _init_git_repo_with_upstream(tmp_path: Path, ci_dir: Path) -> tuple[Path, Path]:
    bare = tmp_path / "upstream.git"
    init_bare = _git(tmp_path, "init", "--bare", "-b", "main", str(bare))
    assert init_bare.returncode == 0, init_bare.stderr

    repo = tmp_path / "repo"
    repo.mkdir()
    assert _git(repo, "init", "-b", "main").returncode == 0
    assert _git(repo, "config", "user.name", "Test Bot").returncode == 0
    assert _git(repo, "config", "user.email", "test@example.invalid").returncode == 0

    shutil.copytree(ci_dir, repo / "overlay" / "ci", dirs_exist_ok=True)
    (repo / "README.md").write_text("baseline\n", encoding="utf-8")
    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "chore: baseline").returncode == 0
    assert _git(repo, "remote", "add", "upstream", str(bare)).returncode == 0
    assert _git(repo, "push", "-u", "upstream", "main").returncode == 0
    return repo, bare


def test_t1_f9_ci_scripts_and_workflow_exist(repo_root: Path, overlay_root: Path) -> None:
    ci_dir = overlay_root / "ci"
    lint_i18n = ci_dir / "lint_i18n.py"
    merge_dry_run = ci_dir / "merge_dry_run.sh"
    core_guard = _find_core_diff_guard(ci_dir)
    ci_yml = repo_root / ".github" / "workflows" / "ci.yml"

    assert lint_i18n.is_file() and lint_i18n.stat().st_size > 0, f"Missing {lint_i18n}"
    assert merge_dry_run.is_file() and merge_dry_run.stat().st_size > 0, f"Missing {merge_dry_run}"
    assert core_guard is not None and core_guard.stat().st_size > 0, (
        f"Missing core-diff guard script under {ci_dir}"
    )
    assert ci_yml.is_file() and ci_yml.stat().st_size > 0, f"Missing {ci_yml}"


def test_t1_f9_lint_i18n_passes_clean_ptbr_catalog(overlay_root: Path) -> None:
    lint_script = overlay_root / "ci" / "lint_i18n.py"
    assert lint_script.is_file(), f"Missing {lint_script}"
    assert (overlay_root / "locales" / "pt-BR").is_dir(), "Missing overlay/locales/pt-BR/"

    proc = run_overlay_cli([str(lint_script)], cwd=overlay_root, module=None)
    assert proc.returncode == 0, f"lint_i18n failed:\nstdout={proc.stdout}\nstderr={proc.stderr}"


def test_t1_f9_merge_dry_run_clean_in_isolated_git_repo(
    overlay_root: Path, tmp_path: Path
) -> None:
    merge_script = overlay_root / "ci" / "merge_dry_run.sh"
    assert merge_script.is_file(), f"Missing {merge_script}"

    repo, bare = _init_git_repo_with_upstream(tmp_path, overlay_root / "ci")

    # Create a non-conflicting commit on upstream/main via separate clone
    upstream_work = tmp_path / "upstream_work"
    assert _git(tmp_path, "clone", str(bare), str(upstream_work)).returncode == 0
    assert _git(upstream_work, "config", "user.name", "Upstream").returncode == 0
    assert _git(upstream_work, "config", "user.email", "upstream@example.invalid").returncode == 0
    (upstream_work / "UPSTREAM_DOC.md").write_text("upstream addition\n", encoding="utf-8")
    assert _git(upstream_work, "add", "UPSTREAM_DOC.md").returncode == 0
    assert _git(upstream_work, "commit", "-m", "feat: upstream doc").returncode == 0
    assert _git(upstream_work, "push", "origin", "main").returncode == 0

    # Local non-conflicting commit in isolated repo
    (repo / "overlay" / "LOCAL_NOTE.md").write_text("local overlay note\n", encoding="utf-8")
    assert _git(repo, "add", "overlay/LOCAL_NOTE.md").returncode == 0
    assert _git(repo, "commit", "-m", "feat: local note").returncode == 0
    assert _git(repo, "fetch", "upstream").returncode == 0

    proc = subprocess.run(
        ["bash", str(repo / "overlay" / "ci" / "merge_dry_run.sh")],
        cwd=str(repo),
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, f"stdout={proc.stdout}\nstderr={proc.stderr}"
    status = _git(repo, "status", "--porcelain")
    assert status.stdout.strip() == "", f"Dirty tree after clean merge-dry-run: {status.stdout!r}"
    assert _git(repo, "rev-parse", "-q", "--verify", "MERGE_HEAD").returncode != 0


def test_t1_f9_core_diff_guard_allows_overlay_and_17_core_files(
    repo_root: Path, overlay_root: Path, tmp_path: Path
) -> None:
    guard_script = _find_core_diff_guard(overlay_root / "ci")
    assert guard_script is not None, f"Missing core-diff guard under {overlay_root / 'ci'}"

    repo, _bare = _init_git_repo_with_upstream(tmp_path, overlay_root / "ci")
    (repo / "docs" / "overlay").mkdir(parents=True, exist_ok=True)
    shutil.copy2(
        repo_root / "docs" / "overlay" / "integration-decision.md",
        repo / "docs" / "overlay" / "integration-decision.md",
    )
    for rel in (
        "overlay/Makefile",
        "docs/overlay/upstream-audit.md",
        ".github/workflows/ci.yml",
        "packages/lj-norm/src/jurisdictions.rs",
        "packages/lj-api/src/overlay_qa.rs",
    ):
        target = repo / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("// baseline\n", encoding="utf-8")

    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "chore: seed baseline files").returncode == 0
    assert _git(repo, "push", "upstream", "main").returncode == 0
    assert _git(repo, "remote", "add", "origin", str(_bare)).returncode == 0
    assert _git(repo, "fetch", "origin").returncode == 0
    assert _git(repo, "checkout", "-b", "feat/allowed-overlay-changes").returncode == 0

    # Modify only overlay/, docs/overlay/, .github/workflows/ci.yml, and allowed_core_files
    for rel in (
        "overlay/Makefile",
        "docs/overlay/upstream-audit.md",
        ".github/workflows/ci.yml",
        "packages/lj-norm/src/jurisdictions.rs",
        "packages/lj-api/src/overlay_qa.rs",
    ):
        (repo / rel).write_text("// allowed modification\n", encoding="utf-8")

    assert _git(repo, "add", "-A").returncode == 0
    assert _git(repo, "commit", "-m", "feat: allowed overlay and core hook changes").returncode == 0

    copied_guard = repo / "overlay" / "ci" / guard_script.name
    proc = _run_ci_script(copied_guard, cwd=repo)
    assert proc.returncode == 0, f"stdout={proc.stdout}\nstderr={proc.stderr}"


def test_t1_f9_workflow_passes_actionlint_and_invokes_all_targets(repo_root: Path) -> None:
    ci_yml = repo_root / ".github" / "workflows" / "ci.yml"
    assert ci_yml.is_file(), f"Missing workflow at {ci_yml}"

    actionlint_bin = shutil.which("actionlint") or "/opt/homebrew/bin/actionlint"
    assert Path(actionlint_bin).is_file(), "actionlint binary not found"
    lint_proc = subprocess.run(
        [actionlint_bin, str(ci_yml)],
        cwd=str(repo_root),
        capture_output=True,
        text=True,
        check=False,
    )
    assert lint_proc.returncode == 0, (
        f"actionlint failed:\nstdout={lint_proc.stdout}\nstderr={lint_proc.stderr}"
    )

    raw_text = ci_yml.read_text(encoding="utf-8")
    workflow: dict[str, Any] = yaml.safe_load(raw_text)
    assert isinstance(workflow, dict) and "jobs" in workflow

    for target in ("test", "lint-i18n", "merge-dry-run", "citations", "eval"):
        assert target in raw_text, f"ci.yml must invoke Makefile target {target!r}"

    # AC-9.5: check_captures runs directly or via `make -C overlay test` / `make test`
    has_capture_or_make_test = (
        "check_captures" in raw_text
        or "make -C overlay test" in raw_text
        or "make test" in raw_text
    )
    assert has_capture_or_make_test, "ci.yml must run check_captures.py directly or via make test"


def test_t1_f9_ci_runs_offline_and_verifies_captures(
    repo_root: Path, overlay_root: Path
) -> None:
    ci_yml = repo_root / ".github" / "workflows" / "ci.yml"
    assert ci_yml.is_file(), f"Missing workflow at {ci_yml}"
    ci_text = ci_yml.read_text(encoding="utf-8")
    assert "UV_OFFLINE" in ci_text or "--offline" in ci_text or "unshare" in ci_text, (
        "ci.yml must configure offline test execution (e.g., UV_OFFLINE=1 / --offline / network isolation)"
    )

    check_captures = import_target("overlay.contracts.tests.check_captures")
    assert check_captures.verify_captures(repo_root) == []

    ci_tests_dir = overlay_root / "ci" / "tests"
    assert ci_tests_dir.is_dir(), f"Missing CI unit test directory at {ci_tests_dir}"
    assert list(ci_tests_dir.glob("test_*.py")), f"No test_*.py files under {ci_tests_dir}"
    proc = run_overlay_cli(["-v", str(ci_tests_dir)], cwd=overlay_root, module="pytest")
    assert proc.returncode == 0, f"stdout={proc.stdout}\nstderr={proc.stderr}"
