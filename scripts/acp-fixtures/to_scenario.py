#!/usr/bin/env python3
"""Turn an ego v2 recording into a fixture-agent scenario.

    python3 scripts/acp-fixtures/to_scenario.py <recording.rec.jsonl> [--init-file NAME] [--keep-answers]

Every client frame becomes an `expect` step (request ids become captures
`c<id>`), every agent frame becomes `respond`, `error`, `notify` or
`request` with the recorded body. The client's answers to agent requests
become `expect_response`, or are dropped with `--drop-answers` when the test
answers them itself. Agent frames are copied as recorded except for two
scrubs that carry no protocol meaning: rate-limit metadata (it holds
credential hashes) is removed, and local paths are replaced by fixed ones.

The output is a starting point: a scenario keeps only the frames its test
needs, and fault steps (`raw`, `exit`, `close_stdout`) are added by hand,
because a real ego never sends a malformed frame on purpose.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

RATE_LIMITS = "it.straus.ego/rateLimits"
FIXTURE_ROOT = "/workspace/fixture"
FIXTURE_HOME = "/Users/fixture"


def scrub(value, root: str, home: str):
    if isinstance(value, dict):
        meta = value.get("_meta")
        # Only the rate-limit values a session_info_update carries hold
        # credential hashes; the capability advertisement stays.
        if value.get("sessionUpdate") == "session_info_update" and isinstance(meta, dict) and RATE_LIMITS in meta:
            meta = {k: v for k, v in meta.items() if k != RATE_LIMITS}
            value = {**value, "_meta": meta} if meta else {k: v for k, v in value.items() if k != "_meta"}
        return {k: scrub(v, root, home) for k, v in value.items()}
    if isinstance(value, list):
        return [scrub(v, root, home) for v in value]
    if isinstance(value, str):
        return value.replace(root, FIXTURE_ROOT).replace(home, FIXTURE_HOME)
    return value


def rate_limit_only(frame: dict) -> bool:
    """A session_info_update that carried nothing but rate limits."""
    if frame.get("method") != "session/update":
        return False
    update = frame["params"]["update"]
    if update.get("sessionUpdate") != "session_info_update":
        return False
    meta = update.get("_meta") or {}
    rest = {k: v for k, v in update.items() if k not in ("sessionUpdate", "_meta")}
    return not rest and set(meta) <= {RATE_LIMITS}


def expect_params(method: str, params: dict) -> dict:
    # An extension request is small and every field of it is the client's
    # choice the scenario should pin.
    if method.startswith("_"):
        return dict(params)
    keep = {}
    if method == "initialize":
        keep["protocolVersion"] = params.get("protocolVersion")
    for key in ("sessionId", "configId", "value", "prompt", "replayFrom", "idempotencyKey"):
        if key in params and method != "initialize":
            keep[key] = params[key]
    if method == "session/prompt":
        keep.pop("idempotencyKey", None)
    return keep


def convert(lines: list[dict], root: str, home: str, init_file: str | None, drop_answers: bool) -> list[dict]:
    steps: list[dict] = []
    for line in lines:
        frame = line["frame"]
        if line["dir"] == "out":
            if "method" in frame:
                step = {"step": "expect", "method": frame["method"]}
                if "id" in frame:
                    step["capture"] = f"c{frame['id']}"
                params = expect_params(frame["method"], frame.get("params") or {})
                if params:
                    step["params"] = params
                steps.append(step)
            elif not drop_answers:
                step = {"step": "expect_response", "id": frame["id"]}
                if "error" in frame:
                    step["errorCode"] = frame["error"]["code"]
                elif "result" in frame:
                    step["result"] = frame["result"]
                steps.append(step)
            continue
        if rate_limit_only(frame):
            continue
        frame = scrub(frame, root, home)
        if "method" in frame and "id" in frame:
            steps.append({"step": "request", "id": frame["id"], "method": frame["method"], "params": frame.get("params")})
        elif "method" in frame:
            steps.append({"step": "notify", "method": frame["method"], "params": frame.get("params")})
        elif "error" in frame:
            step = {"step": "error", "to": f"c{frame['id']}", "code": frame["error"]["code"], "message": frame["error"].get("message", "")}
            if "data" in frame["error"]:
                step["data"] = frame["error"]["data"]
            steps.append(step)
        else:
            capture = f"c{frame['id']}"
            if init_file and frame["id"] == 1 and "protocolVersion" in (frame.get("result") or {}):
                steps.append({"step": "respond", "to": capture, "result_file": init_file})
            else:
                steps.append({"step": "respond", "to": capture, "result": frame.get("result")})
    return steps


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("recording")
    parser.add_argument("--init-file", default="ego-0.4.23-v2-initialize.json")
    parser.add_argument("--drop-answers", action="store_true")
    args = parser.parse_args()
    lines = [json.loads(text) for text in Path(args.recording).read_text().splitlines() if text.strip()]
    root = ""
    for line in lines:
        params = line["frame"].get("params") or {}
        if line["dir"] == "out" and line["frame"].get("method") == "session/new":
            root = params.get("cwd", "")
            break
    home = os.path.expanduser("~")
    for step in convert(lines, root or "\0", home, args.init_file, args.drop_answers):
        print(json.dumps(step, separators=(",", ":")))
    print('{"step":"await_stdin_eof"}')
    return 0


if __name__ == "__main__":
    sys.exit(main())
