#!/usr/bin/env python3
"""Stage a relocatable daemon + bridge + workflow resources directory.

Usage: python3 scripts/workflow-e2e/stage-headless-package.py DAEMON BRIDGE NEW_DIRECTORY
"""

import argparse
from pathlib import Path
import shutil


RESOURCE_PATH = Path("resources/workflow-scripts/plan-delivery")
SOURCES = Path(__file__).resolve().parents[2] / "src-tauri" / RESOURCE_PATH
STEPS = ("implement.py", "verify.py", "review.py", "deliver.py", "merge.py")


def stage(daemon, bridge, destination):
    suffix = ".exe" if daemon.suffix.lower() == ".exe" else ""
    if (bridge.suffix.lower() == ".exe") != bool(suffix):
        raise ValueError("daemon and bridge must use the same executable format")
    # Require a new directory: never overlay an active or older install.
    destination.mkdir()
    try:
        shutil.copy2(daemon, destination / f"tuic-remote{suffix}")
        shutil.copy2(bridge, destination / f"tuic-bridge{suffix}")
        resources = destination / RESOURCE_PATH
        resources.mkdir(parents=True)
        for name in STEPS:
            shutil.copyfile(SOURCES / name, resources / name)
    except BaseException:
        shutil.rmtree(destination)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("daemon", type=Path)
    parser.add_argument("bridge", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        stage(args.daemon, args.bridge, args.destination)
    except (OSError, ValueError) as error:
        parser.exit(1, f"headless package: {error}\n")


if __name__ == "__main__":
    main()
