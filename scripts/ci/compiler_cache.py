#!/usr/bin/env python3
"""Permit a compiler-cache seed only if the local store fits its slot."""
import os
from pathlib import Path

LIMIT = 512 * 1024 * 1024
# Six CI lanes, four desktop targets and four daemon targets. Cache keys do not
# include source/lockfile hashes, so commits cannot create additional slots.
SLOTS = 14
assert SLOTS * LIMIT < 10_000_000_000


def fits(path):
    size = sum(p.stat().st_size for p in path.rglob("*") if p.is_file()) if path.is_dir() else 0
    return 0 < size <= LIMIT


if __name__ == "__main__":
    path = Path(os.environ["SCCACHE_DIR"])
    ok = fits(path)
    if not ok:
        # Without a seed the default branch recompiles on every run (ci.yml probe).
        print(f"::warning::compiler seed not saved: {path} is empty or over {LIMIT} bytes")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        output.write(f"fits={str(ok).lower()}\n")
