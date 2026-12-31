#!/usr/bin/env python3
"""Decide whether a pull request can affect the Rust jobs.

A path that no rule names runs everything. Pushes to main never use this plan.
"""
import argparse
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[2]
# Paths that no Rust build, Rust test or script of a Rust job reads.
FILES = {"CHANGELOG.md", "CONTRIBUTING.md", "README.md", "SPEC.md"}
DIRECTORIES = ("assets/", "docs/", "ideas/", "website/", ".github/workflows/tests/")
FRONTEND_SUFFIXES = (".tsx", ".css", ".test.ts")
# Exceptions: Rust tests embed these with include_str!.
READ_BY_RUST = {"docs/user-guide/issue-to-plan.md"}


def ignored_by_rust(path):
    if path in READ_BY_RUST:
        return False
    return (path in FILES or path.startswith(DIRECTORIES)
            or path.startswith("src/") and path.endswith(FRONTEND_SUFFIXES))


def rust_needed(paths):
    return not paths or not all(map(ignored_by_rust, paths))


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True)


def changed(base, head):
    # Without rename detection a moved file also reports its old path.
    return [p for p in git("diff", "--name-only", "-z", "--no-renames", base, head).split("\0") if p]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    # A pull request checks out its merge commit; the first parent is the base.
    parser.add_argument("--base", default="HEAD^1")
    parser.add_argument("--head", default="HEAD")
    args = parser.parse_args()
    paths = changed(args.base, args.head)
    needed = rust_needed(paths)
    for path in paths:
        if not ignored_by_rust(path):
            print(f"Rust jobs run: {path}")
            break
    else:
        print(f"Rust jobs {'run: no changed path' if needed else 'skipped: no changed path affects them'}")
    if "GITHUB_OUTPUT" in os.environ:
        with open(os.environ["GITHUB_OUTPUT"], "a") as output:
            output.write(f"rust={str(needed).lower()}\n")


if __name__ == "__main__":
    main()
