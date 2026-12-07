#!/usr/bin/env bash
set -euo pipefail

# A detached worktree keeps staged, unstaged and untracked user files intact.
upstream_ref="${JL_UPSTREAM_REF:-upstream/main}"
git rev-parse --verify "${upstream_ref}^{commit}" >/dev/null
scratch="$(mktemp -d)"
trap 'git worktree remove --force "$scratch/tree" >/dev/null 2>&1 || true; rmdir "$scratch"' EXIT
git worktree add --quiet --detach "$scratch/tree" HEAD
git -C "$scratch/tree" -c user.name=CI -c user.email=ci@example.invalid \
    merge --no-commit --no-ff "$upstream_ref"
if git -C "$scratch/tree" rev-parse --verify --quiet MERGE_HEAD >/dev/null; then
    git -C "$scratch/tree" merge --abort
fi
