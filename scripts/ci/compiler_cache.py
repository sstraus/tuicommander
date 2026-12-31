#!/usr/bin/env python3
"""Size a compiler-cache lane, and permit a seed only if the local store fits it."""
import argparse
import os
from pathlib import Path

MIB = 1024 * 1024
# sccache's own size cap per lane, in MiB. One build must fit: a store smaller
# than the build evicts every seed object before the build asks for it, so a
# restored 500 MiB seed gave 0.14% hits (docs/guides/ci.md). A macOS test build
# stores 724 MiB of Rust libraries.
SLOTS = {"ci-tests": 900, "ci-checks": 600, "ci-linux": 1200, "ci-headless": 700}
DEFAULT = 500
# Room for store files that sccache does not count in its cap.
MARGIN = 12
# macOS and Windows each own a ci-tests and a ci-checks seed; four desktop and
# four daemon targets use the default. Cache keys do not include source/lockfile
# hashes, so commits cannot create additional slots.
SEEDS = ["ci-tests", "ci-checks"] * 2 + ["ci-linux", "ci-headless"] + ["package"] * 8


def limit(slot):
    return (SLOTS.get(slot, DEFAULT) + MARGIN) * MIB


assert sum(map(limit, SEEDS)) < 10_000_000_000


def fits(path, slot):
    size = sum(p.stat().st_size for p in path.rglob("*") if p.is_file()) if path.is_dir() else 0
    return 0 < size <= limit(slot)


def settings(slot, hit):
    """sccache environment for the build that follows a restore."""
    env = {"SCCACHE_CACHE_SIZE": f"{SLOTS.get(slot, DEFAULT)}M",
           # The preprocessor store is outside the cap and counts towards the
           # seed: about 85 MB on macOS, which refused every macOS seed.
           "SCCACHE_DIRECT": "false"}
    if hit:
        # A restored seed is never saved again. Writing to it only evicts
        # objects that this build has not requested yet.
        env["SCCACHE_LOCAL_RW_MODE"] = "READ_ONLY"
    return env


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["configure", "budget"])
    parser.add_argument("--slot", required=True)
    parser.add_argument("--hit", default="false")
    parser.add_argument("--complete", default="true")
    args = parser.parse_args()
    if args.operation == "configure":
        with open(os.environ["GITHUB_ENV"], "a") as output:
            for name, value in settings(args.slot, args.hit == "true").items():
                output.write(f"{name}={value}\n")
        return
    path = Path(os.environ["SCCACHE_DIR"])
    ok = args.complete == "true" and fits(path, args.slot)
    if args.complete != "true":
        # A saved seed is never replaced, so a partial one would stay.
        print("::warning::compiler seed not saved: the job failed before its compile was complete")
    elif not ok:
        # Without a seed the default branch recompiles on every run (ci.yml probe).
        print(f"::warning::compiler seed not saved: {path} is empty or over {limit(args.slot)} bytes")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        output.write(f"fits={str(ok).lower()}\n")


if __name__ == "__main__":
    main()
