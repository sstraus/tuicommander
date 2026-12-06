"""Interaction scenarios: permissions and elicitations."""

from __future__ import annotations

import json  # noqa: F401

from fixture_core import *  # noqa: F401,F403


@recipe("permission-turn", "A shell command asks permission and is allowed once (recording `permission-allow`).")
def permission_turn_recipe() -> list[Step]:
    return permission_turn("permission-allow") + eof()


@recipe(
    "permission-rejected",
    "A shell command asks permission, is rejected once, and the turn ends failed with kind `permission` "
    "(recording `permission`).",
)
def permission_rejected() -> list[Step]:
    return permission_turn("permission") + eof()


@recipe(
    "permission-then-silence",
    "A permission is answered and the agent then says nothing more (recording `permission-allow`, cut after the answer).",
)
def permission_then_silence() -> list[Step]:
    steps = permission_turn("permission-allow")
    answer = next(i for i, s in enumerate(steps) if s["step"] == "expect_response")
    return steps[: answer + 1] + [{"step": "expect_no_frame"}]


@recipe(
    "permission-then-exit",
    "A permission is asked and the agent exits before it is answered (recording `permission`, then a scripted exit).",
)
def permission_then_exit() -> list[Step]:
    steps = permission_turn("permission")
    asked = next(i for i, s in enumerate(steps) if is_permission(s))
    return steps[: asked + 1] + [{"step": "await_file", "path": "exit-now"}]


@recipe(
    "permission-cancel",
    "session/cancel while a permission is open: ego withdraws it with $/cancel_request and the turn ends "
    "cancelled (recording `permission-cancel`).",
)
def permission_cancel() -> list[Step]:
    # This client answers every open seat `cancelled` before it sends the
    # cancel, so its answer is expected first.
    steps = permission_turn("permission-cancel")
    answer = next(s for s in Recording("permission-cancel").steps
                  if s["step"] == "expect_response" and "outcome" in json.dumps(s))
    cancel = next(i for i, s in enumerate(steps) if s.get("method") == "session/cancel")
    return steps[:cancel] + [answer] + steps[cancel:] + eof()


@recipe(
    "elicitation-turn",
    "ego asks whether the workspace is trusted, a form elicitation, and the turn goes on (recording `turn`).",
)
def elicitation_turn() -> list[Step]:
    r = Recording("turn")
    return r.init() + r.new() + r.turn(1, trust=True) + eof()


@recipe(
    "elicitation-url-mode",
    "The recorded trust question re-sent in `url` mode, which this client never advertised: ego asks only in form "
    "mode, so this one frame is derived (mode and url changed, nothing else).",
)
def elicitation_url_mode() -> list[Step]:
    r = Recording("turn")
    question = trust_question(r)
    params = {**question["params"], "mode": "url", "elicitationId": "trust-1", "url": "https://example.invalid/trust"}
    params.pop("requestedSchema", None)
    prompt = r.turn(1)
    return (
        r.init() + r.new() + prompt[:1]
        + [{**question, "params": params}, {"step": "expect_response", "id": question["id"], "result": {"action": "cancel"}}]
        + prompt[1:] + eof()
    )


@recipe(
    "interaction-unseatable",
    "Two questions no attached session can seat: the recorded trust question scoped to a request instead of its "
    "session (derived), and "
    "a recorded permission request for a session this connection never opened (recording `permission`).",
)
def interaction_unseatable() -> list[Step]:
    r = Recording("turn")
    question = trust_question(r)
    params = {k: v for k, v in question["params"].items() if k != "sessionId"}
    params["requestId"] = 99
    foreign = dict(Recording("permission").step(is_permission))
    return (
        r.init() + r.new()
        + [{**question, "params": params}, {"step": "expect_response", "id": question["id"], "result": {"action": "cancel"}}]
        + [foreign, {"step": "expect_response", "id": foreign["id"], "result": {"outcome": {"outcome": "cancelled"}}}]
        + eof()
    )


@recipe(
    "permission-subject-tool-call",
    "A permission whose subject is the tool call, with the recorded tool_call_update frames before it left out so "
    "only the subject can show the call (recording `permission-allow`).",
)
def permission_subject_tool_call() -> list[Step]:
    steps = permission_turn("permission-allow")
    asked = next(i for i, s in enumerate(steps) if is_permission(s))
    before = [s for s in steps[:asked] if update_kind(s) not in ("tool_call_update", "terminal_update")]
    return before + steps[asked:] + eof()


@recipe(
    "permission-cancel-request",
    "ego withdraws an open permission with $/cancel_request and the turn ends cancelled; the session/cancel that "
    "made ego do so in recording `permission-cancel` is left out, so only the withdrawal closes the seat.",
)
def permission_cancel_request() -> list[Step]:
    r = Recording("permission-cancel")
    steps = permission_turn("permission-cancel")
    cancel = next(i for i, s in enumerate(steps) if s.get("method") == "session/cancel")
    answer = next(s for s in r.steps if s["step"] == "expect_response" and "outcome" in json.dumps(s))
    withdraw = steps[cancel + 1]
    assert withdraw.get("method") == "$/cancel_request"
    return steps[:cancel] + [withdraw, answer] + steps[cancel + 2 :] + eof()
