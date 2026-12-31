"""Connection-level scenarios: initialize, faults, derived capability sets."""

from __future__ import annotations

import json  # noqa: F401

from fixture_core import *  # noqa: F401,F403


@recipe("ready", "The recorded ego 0.4.23 v2 initialize answer, alive until the client closes stdin.")
def ready() -> list[Step]:
    r = Recording("initialize")
    return r.init() + eof()


@recipe(
    "command-until-eof",
    "The agent runs a command in a process group of its own and stops it when the client closes stdin.",
)
def command_until_eof() -> list[Step]:
    r = Recording("initialize")
    return [*r.init(), {"step": "start_command"}, *eof(), {"step": "stop_command"}]


@recipe(
    "command-left-running",
    "The agent runs a command in a process group of its own and exits without stopping it when the client closes stdin.",
)
def command_left_running() -> list[Step]:
    r = Recording("initialize")
    return [*r.init(), {"step": "start_command"}, *eof()]


@recipe(
    "no-extra-roots",
    "The recorded initialize answer without capabilities.session.additionalDirectories: extra roots never reach the agent.",
)
def no_extra_roots() -> list[Step]:
    return derived_init([("capabilities", "session", "additionalDirectories")]) + [{"step": "expect_no_frame"}]


@recipe(
    "denies-advertised-method",
    "The agent answers session/new, baseline in v2, with the method-not-found error ego sends for session/load "
    "(recording `method-not-found`): it contradicts its own initialize answer.",
)
def denies_advertised_method() -> list[Step]:
    r = Recording("method-not-found")
    new = r.new()[0]
    return r.init() + [new, error_like(r, "session/load", new["capture"])] + eof()


@recipe("early-eof", "Dies before reading anything, so initialize never gets an answer.")
def early_eof() -> list[Step]:
    return [{"step": "exit", "code": 0}]


@recipe(
    "malformed",
    "Bytes on stdout that are not a JSON-RPC frame, from an agent that then dies. What ends this one is the exit, "
    "not the frame; `malformed-after-ready` is the agent that stays up.",
)
def malformed() -> list[Step]:
    return [
        {"step": "expect", "method": "initialize", "capture": "c1"},
        {"step": "raw", "bytes": "not-json\n"},
        {"step": "exit", "code": 0},
    ]


@recipe(
    "malformed-after-ready",
    "Bytes that are not a frame while the client waits on session/new, from an initialized agent that stays up "
    "(frames from recording `config`).",
)
def malformed_after_ready() -> list[Step]:
    r = Recording("config")
    new, answer = r.new()
    return (
        r.init()
        + [new, {"step": "raw", "bytes": "not-json\n"}, {"step": "expect_response", "id": None, "errorCode": -32700}, answer]
        + list_answer("c9")
        + eof()
    )


@recipe(
    "non-v2",
    "ego's real answer to a client that asks for protocol v1 (recording `initialize-v1`), sent to this v2 client: "
    "it must refuse before registering.",
)
def non_v2() -> list[Step]:
    r = Recording("initialize-v1")
    answer = r.step(lambda s: s["step"] == "respond")
    return [{"step": "expect", "method": "initialize", "capture": "c1", "params": {"protocolVersion": 2}}, answer] + eof()


@recipe("ready-eof", "Answers initialize with the recorded v2 answer and then reaches clean EOF.")
def ready_eof() -> list[Step]:
    return Recording("initialize").init() + [{"step": "exit", "code": 0}]


@recipe(
    "silent-initialize",
    "An agent that reads initialize and then says nothing at all: no EOF, no error, no exit.",
)
def silent_initialize() -> list[Step]:
    return [{"step": "expect", "method": "initialize", "capture": "c1", "params": {"protocolVersion": 2}}] + eof()


@recipe("stdout-closed-alive", "The agent closes stdout after the recorded initialize answer and keeps running.")
def stdout_closed_alive() -> list[Step]:
    return Recording("initialize").init() + [{"step": "close_stdout"}] + eof()


@recipe(
    "no-lifecycle",
    "The recorded initialize answer without capabilities.session: no lifecycle operation is advertised.",
)
def no_lifecycle() -> list[Step]:
    return derived_init([("capabilities", "session")]) + [{"step": "expect_no_frame"}]


@recipe(
    "no-ego-extensions",
    "The recorded initialize answer without its ego extensions: every control is refused before the wire.",
)
def no_ego_extensions() -> list[Step]:
    r = Recording("config")
    return derived_init([("capabilities", "_meta")]) + r.new() + [{"step": "expect_no_frame"}]
