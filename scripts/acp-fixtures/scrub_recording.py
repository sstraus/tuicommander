#!/usr/bin/env python3
"""Copy an ego recording into the fixture tree without local paths or credential hashes.

    python3 scripts/acp-fixtures/scrub_recording.py <in.rec.jsonl> <out.rec.jsonl>

The session root becomes /workspace/fixture, the home directory /Users/fixture,
rate-limit values (which carry credential hashes) are dropped from
session_info_update frames, and frames that carried only rate limits are
removed. Every other byte of every frame is kept.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from to_scenario import rate_limit_only, scrub  # noqa: E402


def main() -> int:
    source, target = Path(sys.argv[1]), Path(sys.argv[2])
    lines = [json.loads(text) for text in source.read_text().splitlines() if text.strip()]
    root = next(
        (line["frame"]["params"]["cwd"] for line in lines
         if line["dir"] == "out" and line["frame"].get("method") == "session/new"),
        "\0",
    )
    if not os.path.isabs(root):
        root = "\0"
    home = os.path.expanduser("~")
    with target.open("w") as out:
        for line in lines:
            if line["dir"] == "in" and rate_limit_only(line["frame"]):
                continue
            out.write(json.dumps({"dir": line["dir"], "frame": scrub(line["frame"], root, home)}) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
