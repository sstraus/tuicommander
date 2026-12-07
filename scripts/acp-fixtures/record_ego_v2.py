#!/usr/bin/env python3
"""Record real `ego acp` v2 sessions for TUICommander's ACP client fixtures.

The fixtures under `src-tauri/tests/fixtures/acp/` replay agent frames. Those
frames must come from a real ego run, never be written by hand. This script
drives the installed `ego acp` over stdio as a v2 client, writes every frame in
both directions to `<out>/<scenario>.rec.jsonl`, and prints the path.

    python3 scripts/acp-fixtures/record_ego_v2.py <scenario> [--out DIR] [--ego PATH]
    python3 scripts/acp-fixtures/record_ego_v2.py --list

Each recording line is `{"dir": "out"|"in", "frame": <JSON-RPC frame>}`.
`scripts/acp-fixtures/to_scenario.py` turns a recording into a fixture
scenario. Scenarios that only need a prompt answer use short prompts so the
model turn stays cheap. The ego root is a throwaway directory under the
output directory, so nothing outside the checkout is touched.
"""

from __future__ import annotations

import argparse
import json
import os
import queue
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path
from typing import Callable

CLIENT_INIT = {
    "protocolVersion": 2,
    "info": {"name": "tuicommander", "version": "0"},
    "capabilities": {
        "elicitation": {"form": {}},
        "_meta": {
            "it.straus.ego/sessionFork": {},
            "it.straus.ego/cardReplay": {"version": 1},
        },
    },
}


TRUST_ANSWER = {"action": "accept", "content": {"answer": "untrusted"}}


class Session:
    """One `ego acp` process and its recording."""

    def __init__(self, ego: str, root: Path, record: Path, answers: dict | None = None):
        self.root = root
        self.out = record.open("w")
        self.next_id = 1
        self.frames: "queue.Queue[dict]" = queue.Queue()
        # ego asks whether the workspace is trusted on the first prompt.
        # `untrusted` keeps tool calls behind permission requests.
        self.answers = {"elicitation/create": TRUST_ANSWER, **(answers or {})}
        self.proc = subprocess.Popen(
            [ego, "acp", "-C", str(root)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=(root / "stderr.txt").open("w"),
            text=True,
            bufsize=1,
        )
        threading.Thread(target=self._read, daemon=True).start()

    def _log(self, direction: str, frame: dict) -> None:
        self.out.write(json.dumps({"dir": direction, "frame": frame}) + "\n")
        self.out.flush()

    def _read(self) -> None:
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            line = line.strip()
            if not line:
                continue
            frame = json.loads(line)
            self._log("in", frame)
            self.frames.put(frame)

    def write(self, frame: dict) -> None:
        self._log("out", frame)
        assert self.proc.stdin is not None
        self.proc.stdin.write(json.dumps(frame) + "\n")
        self.proc.stdin.flush()

    def request(self, method: str, params: dict) -> int:
        request_id = self.next_id
        self.next_id += 1
        self.write({"jsonrpc": "2.0", "id": request_id, "method": method, "params": params})
        return request_id

    def notify(self, method: str, params: dict) -> None:
        self.write({"jsonrpc": "2.0", "method": method, "params": params})

    def wait(self, predicate: Callable[[dict], bool], timeout: float = 180) -> dict:
        """Read frames until one matches, answering agent requests on the way."""
        end = time.time() + timeout
        while time.time() < end:
            try:
                frame = self.frames.get(timeout=0.5)
            except queue.Empty:
                if self.proc.poll() is not None:
                    raise SystemExit(f"ego exited with {self.proc.returncode}")
                continue
            method = frame.get("method")
            if "id" in frame and method in self.answers:
                answer = self.answers[method]
                if callable(answer):
                    answer = answer(frame)
                if answer is not None:
                    self.write({"jsonrpc": "2.0", "id": frame["id"], "result": answer})
            if predicate(frame):
                return frame
        raise SystemExit("timed out waiting for a frame")

    def call(self, method: str, params: dict, timeout: float = 180) -> dict:
        request_id = self.request(method, params)
        return self.wait(lambda frame: frame.get("id") == request_id and "method" not in frame, timeout)

    def settle(self, seconds: float) -> None:
        """Keep reading (and answering) for a while, to catch trailing frames."""
        end = time.time() + seconds
        while time.time() < end:
            try:
                self.wait(lambda _frame: False, timeout=max(0.1, end - time.time()))
            except SystemExit:
                return

    def close(self) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.close()
        try:
            self.proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.proc.terminate()
        self.out.close()


def update_kind(frame: dict) -> str | None:
    if frame.get("method") != "session/update":
        return None
    return frame["params"]["update"].get("sessionUpdate")


def state_is(state: str) -> Callable[[dict], bool]:
    def matches(frame: dict) -> bool:
        return update_kind(frame) == "state_update" and frame["params"]["update"].get("state") == state

    return matches


def text(body: str) -> list[dict]:
    return [{"type": "text", "text": body}]


def prompt_params(session_id: str, body: str, key: str | None = None) -> dict:
    return {
        "sessionId": session_id,
        "idempotencyKey": key or str(uuid.uuid4()),
        "prompt": text(body),
    }


def open_session(s: Session, initialize: bool = True) -> str:
    if initialize:
        s.call("initialize", CLIENT_INIT)
    answer = s.call("session/new", {"cwd": str(s.root), "mcpServers": []})
    return answer["result"]["sessionId"]


def ask_permissions(s: Session, sid: str) -> None:
    """Select the `default` permission mode, under which a shell command asks."""
    s.call("session/set_config_option", {"sessionId": sid, "configId": "mode", "type": "id", "value": "default"})


# --- scenarios -----------------------------------------------------------------

def scenario_initialize(s: Session) -> None:
    """The v2 initialize answer only."""
    s.call("initialize", CLIENT_INIT)


def scenario_initialize_v1(s: Session) -> None:
    """The answer ego gives a client that asks for protocol v1."""
    s.call("initialize", {"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "tuicommander", "version": "0"}})


def scenario_method_not_found(s: Session) -> None:
    """A method v2 does not serve (`session/load`)."""
    sid = open_session(s)
    s.call("session/load", {"sessionId": sid, "cwd": str(s.root), "mcpServers": []})


def scenario_refuse_new(s: Session) -> None:
    """session/new with a relative cwd, which ego refuses."""
    s.call("initialize", CLIENT_INIT)
    s.call("session/new", {"cwd": "relative/workspace", "mcpServers": []})


def scenario_turn(s: Session) -> None:
    """One prompt to idle, then close, replaying resume, plain resume."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: ok"))
    s.wait(state_is("idle"))
    s.settle(1)
    s.call("session/close", {"sessionId": sid})
    s.call("session/resume", {"sessionId": sid, "cwd": str(s.root), "mcpServers": [], "replayFrom": {"type": "start"}})
    s.settle(2)
    s.call("session/close", {"sessionId": sid})
    s.call("session/resume", {"sessionId": sid, "cwd": str(s.root), "mcpServers": []})
    s.settle(2)


def scenario_second_turn(s: Session) -> None:
    """Two prompts in sequence, each to idle."""
    sid = open_session(s)
    s.settle(1)
    for body in ("Reply with exactly: one", "Reply with exactly: two"):
        s.request("session/prompt", prompt_params(sid, body))
        s.wait(state_is("idle"))
        s.settle(1)


def scenario_unknown_ids(s: Session) -> None:
    """close, delete and resume of a session id ego never opened."""
    s.call("initialize", CLIENT_INIT)
    ghost = "00000000-0000-4000-8000-000000000000"
    s.call("session/close", {"sessionId": ghost})
    s.call("session/delete", {"sessionId": ghost})
    s.call("session/resume", {"sessionId": ghost, "cwd": str(s.root), "mcpServers": [], "replayFrom": {"type": "start"}})
    s.call("session/resume", {"sessionId": ghost, "cwd": str(s.root), "mcpServers": []})
    s.call("session/prompt", prompt_params(ghost, "hi"))


def scenario_cancel(s: Session) -> None:
    """A long answer cancelled after its first chunk."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 400, one number per line, no other text."))
    s.wait(lambda f: update_kind(f) == "agent_message_chunk")
    s.notify("session/cancel", {"sessionId": sid})
    s.wait(state_is("idle"))
    s.settle(1)


def scenario_stream(s: Session) -> None:
    """One turn that streams several chunks."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 30, one number per line, no other text."))
    s.wait(state_is("idle"))
    s.settle(1)


def scenario_close_running(s: Session) -> None:
    """Close a session mid-turn, resume it, and prompt again."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 300, one number per line, no other text."))
    s.wait(lambda f: update_kind(f) == "agent_message_chunk")
    s.call("session/close", {"sessionId": sid})
    s.settle(3)
    s.call("session/resume", {"sessionId": sid, "cwd": str(s.root), "mcpServers": []})
    s.settle(2)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: fresh"))
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


def scenario_prompt_while_running(s: Session) -> None:
    """A second prompt while the first runs, then one submission sent twice."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 60, one number per line, no other text."))
    s.wait(state_is("running"))
    s.request("session/prompt", prompt_params(sid, "Then reply with exactly: second"))
    key = str(uuid.uuid4())
    s.call("session/prompt", prompt_params(sid, "Then reply with exactly: third", key))
    s.call("session/prompt", prompt_params(sid, "Then reply with exactly: third", key))
    s.wait(state_is("idle"), timeout=300)
    s.settle(3)


def scenario_refused_block(s: Session) -> None:
    """A prompt block type the agent did not advertise."""
    sid = open_session(s)
    s.settle(1)
    s.call(
        "session/prompt",
        {
            "sessionId": sid,
            "idempotencyKey": str(uuid.uuid4()),
            "prompt": [{"type": "audio", "data": "AAAA", "mimeType": "audio/wav"}],
        },
    )
    s.settle(1)


def scenario_config(s: Session) -> None:
    """session/new answered while ego measures, its one config update, a set, list, close, resume."""
    sid = open_session(s)
    s.wait(lambda f: update_kind(f) == "config_option_update", timeout=90)
    s.call("session/set_config_option", {"sessionId": sid, "configId": "effort", "type": "id", "value": "low"}, timeout=90)
    s.settle(2)
    s.call("session/list", {"cwd": str(s.root)})
    s.call("session/close", {"sessionId": sid})
    s.call("session/resume", {"sessionId": sid, "cwd": str(s.root), "mcpServers": []})
    s.settle(2)


def scenario_permission(s: Session) -> None:
    """A tool call that asks permission; the first is rejected, the second allowed."""
    decisions = iter(["reject_once", "allow_once"])

    def answer(frame: dict) -> dict:
        wanted = next(decisions, "reject_once")
        options = frame["params"].get("options", [])
        pick = next((o for o in options if o.get("kind") == wanted), options[0] if options else None)
        if pick is None:
            return {"outcome": {"outcome": "cancelled"}}
        return {"outcome": {"outcome": "selected", "optionId": pick["optionId"]}}

    s.answers["session/request_permission"] = answer
    sid = open_session(s)
    ask_permissions(s, sid)
    s.settle(1)
    s.request(
        "session/prompt",
        prompt_params(
            sid,
            "Use your shell tool to run exactly `touch fixture-probe.txt`. If it is refused, try the identical command once more, then stop.",
        ),
    )
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


def scenario_permission_allow(s: Session) -> None:
    """A tool call that asks permission, allowed once."""

    def answer(frame: dict) -> dict:
        options = frame["params"].get("options", [])
        pick = next((o for o in options if o.get("kind") == "allow_once"), options[0])
        return {"outcome": {"outcome": "selected", "optionId": pick["optionId"]}}

    s.answers["session/request_permission"] = answer
    sid = open_session(s)
    ask_permissions(s, sid)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Use your shell tool to run exactly `touch fixture-probe.txt`, then reply with exactly: done"))
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


def scenario_permission_cancel(s: Session) -> None:
    """session/cancel while a permission request is open."""
    seen: dict = {}

    def hold(frame: dict) -> None:
        seen["request"] = frame
        return None

    s.answers["session/request_permission"] = hold
    sid = open_session(s)
    ask_permissions(s, sid)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Use your shell tool to run exactly `touch fixture-probe.txt`."))
    s.wait(lambda f: f.get("method") == "session/request_permission", timeout=300)
    s.notify("session/cancel", {"sessionId": sid})
    s.wait(state_is("idle"), timeout=120)
    s.settle(1)
    request = seen.get("request")
    if request is not None:
        s.write({"jsonrpc": "2.0", "id": request["id"], "result": {"outcome": {"outcome": "cancelled"}}})
        s.settle(1)


def scenario_hold(s: Session) -> None:
    """Pause during a turn, resume, let it finish."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 200, one number per line, no other text."))
    s.wait(lambda f: update_kind(f) == "agent_message_chunk")
    s.call("_it.straus.ego/pause", {"v": 1, "sessionId": sid, "requestId": str(uuid.uuid4())})
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)
    s.call("_it.straus.ego/resume", {"v": 1, "sessionId": sid, "requestId": str(uuid.uuid4())})
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: resumed"))
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


def scenario_compact(s: Session) -> None:
    """One turn, an explicit compaction, then a prompt."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: before"))
    s.wait(state_is("idle"))
    s.settle(1)
    s.call("_it.straus.ego/compact", {"v": 1, "sessionId": sid, "requestId": str(uuid.uuid4())}, timeout=300)
    s.settle(3)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: after"))
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


def scenario_fork(s: Session) -> None:
    """One turn, fork at the tip, replaying resume of the child."""
    sid = open_session(s)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: parent"))
    s.wait(state_is("idle"))
    s.settle(1)
    child = s.call("session/fork", {"sessionId": sid, "cwd": str(s.root), "mcpServers": []})
    child_id = child.get("result", {}).get("sessionId")
    s.settle(1)
    if child_id:
        s.call("session/resume", {"sessionId": child_id, "cwd": str(s.root), "mcpServers": [], "replayFrom": {"type": "start"}})
        s.settle(2)


def scenario_fork_active(s: Session) -> None:
    """Cancelled, completed, failed and running turns, then a fork at the completed reply."""

    def refuse(frame: dict) -> dict:
        options = frame["params"].get("options", [])
        pick = next((o for o in options if o.get("kind") == "reject_once"), options[0])
        return {"outcome": {"outcome": "selected", "optionId": pick["optionId"]}}

    s.answers["session/request_permission"] = refuse
    sid = open_session(s)
    ask_permissions(s, sid)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 300, one number per line, no other text."))
    s.wait(lambda f: update_kind(f) == "agent_message_chunk")
    s.notify("session/cancel", {"sessionId": sid})
    s.wait(state_is("idle"))
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: completed"))
    reply: dict = {}

    def completed(frame: dict) -> bool:
        if update_kind(frame) == "agent_message":
            reply["id"] = frame["params"]["update"]["messageId"]
        return state_is("idle")(frame)

    s.wait(completed)
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Use your shell tool to run exactly `touch fixture-probe.txt`."))
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)
    # Long enough to still run when the fork and the child's resume are answered.
    s.request("session/prompt", prompt_params(sid, "Count from 1 to 1500, one number per line, no other text."))
    s.wait(lambda f: update_kind(f) == "agent_message_chunk")
    child = s.call(
        "session/fork",
        {"sessionId": sid, "cwd": str(s.root), "mcpServers": [], "_meta": {"it.straus.ego/atMessageId": reply["id"]}},
    )
    child_id = child["result"]["sessionId"]
    s.call("session/resume", {"sessionId": child_id, "cwd": str(s.root), "mcpServers": [], "replayFrom": {"type": "start"}})
    s.notify("session/cancel", {"sessionId": sid})
    s.wait(lambda f: state_is("idle")(f) and f["params"]["sessionId"] == sid, timeout=120)
    s.request("session/prompt", prompt_params(child_id, "Reply with exactly: child"))
    s.wait(lambda f: state_is("idle")(f) and f["params"]["sessionId"] == child_id, timeout=300)
    s.settle(1)


def scenario_viewed_repo(s: Session) -> None:
    """Two prompts with a viewed-repo hint, a cancel, then a prompt without one."""
    sid = open_session(s)
    s.settle(1)
    first = prompt_params(sid, "Count from 1 to 300, one number per line, no other text.")
    first["_meta"] = {"it.straus.tuicommander/viewedRepo": "/repo/one"}
    s.request("session/prompt", first)
    s.wait(state_is("running"))
    second = prompt_params(sid, "Then reply with exactly: two")
    second["_meta"] = {"it.straus.tuicommander/viewedRepo": "/repo/two"}
    s.request("session/prompt", second)
    s.wait(lambda f: update_kind(f) == "agent_message_chunk")
    s.notify("session/cancel", {"sessionId": sid})
    s.wait(state_is("idle"))
    s.settle(1)
    s.request("session/prompt", prompt_params(sid, "Reply with exactly: plain"))
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


def scenario_stdio_mcp(s: Session) -> None:
    """A session given `tuicommander` over stdio through the installed tuic-bridge; one read-only tool call.

    Needs a running TUICommander: TUIC_SOCKET, TUIC_CONFIG_DIR and TUIC_SESSION
    from a TUICommander terminal, and an installed bridge under
    <config_dir>/mcp-bridge/<sha256>/tuic-bridge.
    """
    config_dir = Path(os.environ["TUIC_CONFIG_DIR"])
    bridges = sorted((config_dir / "mcp-bridge").glob("*/tuic-bridge"), key=lambda p: p.stat().st_mtime)
    env = [
        {"name": "TUIC_SESSION", "value": os.environ["TUIC_SESSION"]},
        {"name": "TUIC_SOCKET", "value": os.environ["TUIC_SOCKET"]},
        {"name": "TUIC_CONFIG_DIR", "value": str(config_dir)},
    ]
    server = {"type": "stdio", "name": "tuicommander", "command": str(bridges[-1]), "args": [], "env": env}
    s.call("initialize", CLIENT_INIT)
    answer = s.call("session/new", {"cwd": str(s.root), "mcpServers": [server]}, timeout=60)
    sid = answer["result"]["sessionId"]
    s.settle(2)
    s.request(
        "session/prompt",
        prompt_params(sid, "Call the tuicommander MCP tool `repo` with action `active` exactly once, then reply with exactly: done"),
    )
    s.wait(state_is("idle"), timeout=300)
    s.settle(1)


class BridgeHost:
    """Answers ego's `mcp/message` requests through the installed tuic-bridge.

    The recorder plays the ACP host. Each inner MCP request goes to a
    `tuic-bridge` process that speaks stdio MCP to the running TUICommander,
    so a recorded tool call reaches a real TUIC tool.
    """

    def __init__(self, bridge: Path, env: dict[str, str]):
        self.proc = subprocess.Popen(
            [str(bridge)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            bufsize=1,
            env={**os.environ, **env},
        )
        self.next_id = 1
        self.lock = threading.Lock()

    def call(self, method: str, params: dict | None) -> dict:
        assert self.proc.stdin is not None and self.proc.stdout is not None
        with self.lock:
            request_id = self.next_id
            self.next_id += 1
            frame = {"jsonrpc": "2.0", "id": request_id, "method": method}
            if params is not None:
                frame["params"] = params
            self.proc.stdin.write(json.dumps(frame) + "\n")
            self.proc.stdin.flush()
            while True:
                line = self.proc.stdout.readline()
                if not line:
                    return {"error": {"code": -32603, "message": "tuic-bridge closed"}}
                reply = json.loads(line)
                if reply.get("id") == request_id:
                    return reply

    def notify(self, method: str, params: dict | None) -> None:
        assert self.proc.stdin is not None
        frame = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            frame["params"] = params
        with self.lock:
            self.proc.stdin.write(json.dumps(frame) + "\n")
            self.proc.stdin.flush()

    def close(self) -> None:
        if self.proc.stdin is not None:
            self.proc.stdin.close()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.terminate()


def installed_bridge() -> tuple[Path, dict[str, str]]:
    """The newest installed tuic-bridge and the env that reaches this TUICommander."""
    config_dir = Path(os.environ["TUIC_CONFIG_DIR"])
    bridges = sorted((config_dir / "mcp-bridge").glob("*/tuic-bridge"), key=lambda p: p.stat().st_mtime)
    env = {
        "TUIC_SESSION": os.environ["TUIC_SESSION"],
        "TUIC_SOCKET": os.environ["TUIC_SOCKET"],
        "TUIC_CONFIG_DIR": str(config_dir),
    }
    return bridges[-1], env


def scenario_acp_mcp(s: Session) -> None:
    """A session given `tuicommander` over MCP-over-ACP (`mcp/message`); one read-only tool call.

    The recorder answers every `mcp/message` through the installed tuic-bridge,
    so it needs a running TUICommander: TUIC_SOCKET, TUIC_CONFIG_DIR and
    TUIC_SESSION from a TUICommander terminal.
    """
    bridge = BridgeHost(*installed_bridge())

    def answer(frame: dict) -> dict:
        params = frame["params"]
        reply = bridge.call(params["method"], params.get("params"))
        if "error" in reply:
            return {"error": reply["error"]}
        return {"result": reply.get("result")}

    s.answers["mcp/message"] = answer
    try:
        init = s.call("initialize", CLIENT_INIT)
        if init["result"]["capabilities"].get("session", {}).get("mcp", {}).get("acp") is None:
            raise SystemExit("this ego does not advertise capabilities.session.mcp.acp")
        server = {"type": "acp", "name": "tuicommander", "serverId": "tuicommander"}
        answer_new = s.call("session/new", {"cwd": str(s.root), "mcpServers": [server]}, timeout=60)
        sid = answer_new["result"]["sessionId"]
        s.settle(2)
        s.request(
            "session/prompt",
            prompt_params(sid, "Call the tuicommander MCP tool `repo` with action `active` exactly once, then reply with exactly: done"),
        )
        s.wait(state_is("idle"), timeout=300)
        s.settle(1)
    finally:
        bridge.close()


def scenario_acp_mcp_cancel(s: Session) -> None:
    """MCP-over-ACP: the host holds the first `tools/call` and the client cancels the turn.

    Like `acp-mcp`, through the installed tuic-bridge. ego 0.4.25 accepts
    `tool_call/cancel` only for a running exec, so `session/cancel` is how a
    host stops an MCP tool call. The held request is answered only after the
    turn ended, so the recording shows what ego sends for it meanwhile.
    """
    bridge = BridgeHost(*installed_bridge())
    held: dict = {}

    def answer(frame: dict):
        params = frame["params"]
        if params["method"] == "tools/call" and "frame" not in held:
            held["frame"] = frame
            return None
        reply = bridge.call(params["method"], params.get("params"))
        if "error" in reply:
            return {"error": reply["error"]}
        return {"result": reply.get("result")}

    s.answers["mcp/message"] = answer
    try:
        s.call("initialize", CLIENT_INIT)
        server = {"type": "acp", "name": "tuicommander", "serverId": "tuicommander"}
        sid = s.call("session/new", {"cwd": str(s.root), "mcpServers": [server]}, timeout=60)["result"]["sessionId"]
        s.settle(2)
        s.request(
            "session/prompt",
            prompt_params(sid, "Call the tuicommander MCP tool `repo` with action `active` exactly once, then reply with exactly: done"),
        )
        s.wait(lambda f: "frame" in held, timeout=300)
        s.notify("session/cancel", {"sessionId": sid})
        s.wait(state_is("idle"), timeout=120)
        s.settle(2)
        s.write({"jsonrpc": "2.0", "id": held["frame"]["id"], "error": {"code": -32800, "message": "Request cancelled"}})
        s.settle(1)
    finally:
        bridge.close()


def scenario_delete(s: Session) -> None:
    """New session, close, delete, list."""
    sid = open_session(s)
    s.settle(1)
    s.call("session/close", {"sessionId": sid})
    s.call("session/delete", {"sessionId": sid})
    s.call("session/list", {"cwd": str(s.root)})


SCENARIOS = {name[len("scenario_"):].replace("_", "-"): fn for name, fn in globals().items() if name.startswith("scenario_")}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("scenario", nargs="?")
    parser.add_argument("--out", default=str(Path(__file__).resolve().parents[2] / ".tmp" / "acp-rec"))
    parser.add_argument("--ego", default=os.environ.get("EGO", "ego"))
    parser.add_argument("--list", action="store_true")
    args = parser.parse_args()
    if args.list or not args.scenario:
        for name, fn in SCENARIOS.items():
            print(f"{name:24} {fn.__doc__.strip() if fn.__doc__ else ''}")
        return 0
    fn = SCENARIOS.get(args.scenario)
    if fn is None:
        print(f"unknown scenario {args.scenario}", file=sys.stderr)
        return 2
    out = Path(args.out)
    root = out / f"root-{args.scenario}-{uuid.uuid4().hex[:8]}"
    root.mkdir(parents=True)
    root = root.resolve()
    record = out / f"{args.scenario}.rec.jsonl"
    session = Session(args.ego, root, record)
    try:
        fn(session)
    finally:
        session.close()
    print(record)
    return 0


if __name__ == "__main__":
    sys.exit(main())
