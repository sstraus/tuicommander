"""MCP-over-ACP scenarios: `tuicommander` served on the ACP connection (`mcp/message`).

Recorded from ego 0.4.25, which advertises `capabilities.session.mcp.acp`. The
recorder answered every `mcp/message` through the installed tuic-bridge; in
the scenarios the test's own host answers, so the client's answers are
expected by shape, not by the recorded TUICommander payload.
"""

from __future__ import annotations

from fixture_core import *  # noqa: F401,F403

INIT_FILE_ACP = "ego-0.4.25-v2-initialize.json"

TUIC_MCP_ACP = [{"type": "acp", "name": "tuicommander", "serverId": "tuicommander"}]


def is_mcp_request(step: Step) -> bool:
    return step["step"] == "request" and step.get("method") == "mcp/message"


def mcp_answers(steps: list[Step]) -> list[Step]:
    """The client's answers to `mcp/message`, as the test host shapes them.

    A `tools/call` is answered with one text block naming the tool, which the
    test host writes; every other request is checked by id only.
    """
    requests = {s["id"]: s for s in steps if is_mcp_request(s)}
    out = []
    for s in steps:
        request = requests.get(s.get("id")) if s["step"] == "expect_response" else None
        if request is None:
            out.append(s)
            continue
        answer = {"step": "expect_response", "id": s["id"]}
        inner = request["params"]
        if inner["method"] == "tools/call":
            text = inner["params"]["name"]
            answer["result"] = {"result": {"content": [{"type": "text", "text": text}]}}
        out.append(answer)
    return out


def acp_init() -> list[Step]:
    return [
        {"step": "expect", "method": "initialize", "capture": "c1", "params": {"protocolVersion": 2}},
        {"step": "respond", "to": "c1", "result_file": INIT_FILE_ACP},
    ]


def acp_new(r: Recording) -> list[Step]:
    """session/new carrying only the acp `tuicommander` entry, the MCP traffic
    ego sends while it admits the server, and the answer."""
    steps = call(r, "session/new", expect={"params": {"mcpServers": TUIC_MCP_ACP}})
    return mcp_answers(steps)


@recipe(
    "acp-mcp-tool-call",
    "ego 0.4.25 is given `tuicommander` over MCP-over-ACP, admits it with server/discover and tools/list, "
    "and a prompt makes two tool calls that reach the host as `mcp/message` with the session and tool call ids.",
)
def acp_mcp_tool_call() -> list[Step]:
    r = Recording("acp-mcp")
    return acp_init() + acp_new(r) + mcp_answers(r.turn(1)) + eof()


def held_call(r: Recording) -> tuple[list[Step], int]:
    """The turn of recording `acp-mcp-cancel`, and where its held tools/call is.

    The recorder answered the held call only after the idle that ends the turn,
    so that late answer is not part of it; each scenario expects the client's
    own answer where the client gives it.
    """
    steps = mcp_answers(r.turn(1))
    held = next(i for i, s in enumerate(steps) if is_mcp_request(s) and s["params"]["method"] == "tools/call")
    return steps, held


@recipe(
    "acp-mcp-session-cancel",
    "The host holds ego's tools/call `mcp/message`; the client cancels the turn and answers the call cancelled "
    "before ego's own $/cancel_request (recording `acp-mcp-cancel`).",
)
def acp_mcp_session_cancel() -> list[Step]:
    r = Recording("acp-mcp-cancel")
    steps, held = held_call(r)
    request = steps[held]
    cancel = next(i for i, s in enumerate(steps) if s.get("method") == "session/cancel")
    answer = {"step": "expect_response", "id": request["id"], "errorCode": -32800}
    return acp_init() + acp_new(r) + steps[: cancel + 1] + [answer] + steps[cancel + 1 :] + eof()


@recipe(
    "acp-mcp-cancel-request",
    "ego withdraws its held tools/call `mcp/message` with $/cancel_request; the session/cancel that made it do so "
    "in recording `acp-mcp-cancel` is left out, so only the withdrawal stops the call.",
)
def acp_mcp_cancel_request() -> list[Step]:
    r = Recording("acp-mcp-cancel")
    steps, held = held_call(r)
    request = steps[held]
    cancel = next(i for i, s in enumerate(steps) if s.get("method") == "session/cancel")
    withdraw = steps[cancel + 1]
    assert withdraw.get("method") == "$/cancel_request", withdraw
    answer = {"step": "expect_response", "id": request["id"], "errorCode": -32800}
    return acp_init() + acp_new(r) + steps[:cancel] + [withdraw, answer] + steps[cancel + 2 :] + eof()
