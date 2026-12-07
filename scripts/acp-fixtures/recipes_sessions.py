"""Session lifecycle scenarios: new, resume, fork, MCP entries, profiles."""

from __future__ import annotations

import json  # noqa: F401

from fixture_core import *  # noqa: F401,F403


@recipe("session-new", "A session created and then listed (recording `config`).")
def session_new() -> list[Step]:
    r = Recording("config")
    return r.init() + r.new(expect={"forbid_params": ["allow", "deny", "roots"]}) + answer_only(r, "session/list") + eof()


@recipe(
    "session-attach",
    "Reopening a saved session is a resume with replay from the start, then a close (recording `turn`).",
)
def session_attach() -> list[Step]:
    r = Recording("turn")
    return r.init() + call(r, "session/resume", 1, until=is_info) + answer_only(r, "session/close", 2) + eof()


@recipe(
    "session-load-early-chunks",
    "The replay of a resume arrives before its answer (recording `turn`).",
)
def session_load_early_chunks() -> list[Step]:
    r = Recording("turn")
    return r.init() + call(r, "session/resume", 1, until=is_info) + eof()


@recipe(
    "session-attach-twice",
    "An attached session with a running turn is not attached again (recording `turn`).",
)
def session_attach_twice() -> list[Step]:
    r = Recording("turn")
    prompt = {"step": "expect", "method": "session/prompt", "capture": "c9", "params": {"sessionId": r.session_id()}}
    return r.init() + call(r, "session/resume", 1, until=is_info) + [prompt, {"step": "expect_no_frame"}]


@recipe("session-attach-pending", "A resume still unanswered is not sent twice (recording `turn`).")
def session_attach_pending() -> list[Step]:
    r = Recording("turn")
    return r.init() + [answer_only(r, "session/resume", 1)[0], {"step": "expect_no_frame"}]


@recipe(
    "session-fork",
    "A fork answers the child's id, and the child is attached by a replaying resume (recording `fork`).",
)
def session_fork() -> list[Step]:
    r = Recording("fork")
    return r.init() + r.new() + answer_only(r, "session/fork") + call(r, "session/resume", 1, until=is_info) + eof()


@recipe(
    "session-load-missing",
    "Reopening a session ego does not have: -32002 with data.sessionId (recording `unknown-ids`).",
)
def session_load_missing() -> list[Step]:
    r = Recording("unknown-ids")
    return r.init() + call(r, "session/resume", 1) + eof()


@recipe(
    "session-resume-delete",
    "A resume without replay attaches (recording `turn`), and a delete detaches (recording `delete`).",
)
def session_resume_delete() -> list[Step]:
    turn = Recording("turn")
    deleted = Recording("delete")
    delete = answer_only(deleted, "session/delete", expect={"params": {"sessionId": turn.session_id()}})
    return turn.init() + call(turn, "session/resume", 2, until=is_info) + delete + eof()


@recipe("refuses-new", "ego refuses a session/new (recording `refuse-new`).")
def refuses_new() -> list[Step]:
    r = Recording("refuse-new")
    new = r.new()
    return r.init() + [{**new[0], "params": {}} if "params" in new[0] else new[0], new[1]] + eof()


@recipe(
    "session-fork-active",
    "Cancelled, completed, failed and running turns, then a fork at the completed reply while the last turn runs "
    "(recording `fork-active`).",
)
def session_fork_active() -> list[Step]:
    r = Recording("fork-active")
    prompt = lambda n: r.nth(lambda s: s.get("method") == "session/prompt" and s["step"] == "expect", n)  # noqa: E731
    fork = r.nth(lambda s: s.get("method") == "session/fork")
    completed = r.step(lambda s: update_kind(s) == "agent_message", 2)["params"]["update"]["messageId"]
    fork_steps = call(r, "session/fork", expect={"params": {
        "sessionId": r.session_id(), "_meta": {"it.straus.ego/atMessageId": completed}}})
    return (
        r.init() + r.new()
        + r.span(prompt(1), prompt(2) - 1)
        + r.span(prompt(2), prompt(3) - 1)
        + r.span(prompt(3), prompt(4) - 1)
        + r.span(prompt(4), fork - 1)
        + fork_steps
        + call(r, "session/resume", 1)
        + eof()
    )


@recipe(
    "session-new-peer-mcp",
    "The ACP process runs under the host-issued peer UUID, and its sessions name the server the connection serves "
    "under that identity (answers from recording `fork`).",
)
def session_new_peer_mcp() -> list[Step]:
    return mcp_session([{"step": "expect_env", "name": "TUIC_SESSION", "value": "550e8400-e29b-41d4-a716-446655440a01"}])


@recipe(
    "session-new-tuic-mcp",
    "The one MCP server a session is given is `tuicommander` over stdio through the installed tuic-bridge, "
    "never anything the request named (answers from recording `fork`). The test fills in `$stdio_server`.",
)
def session_new_tuic_mcp() -> list[Step]:
    return mcp_session([])


@recipe("repo-profile-absent", "A session with no repository profile names none (answer from recording `config`).")
def repo_profile_absent() -> list[Step]:
    r = Recording("config")
    return r.init() + r.new(expect={"forbid_params": ["_meta"]}) + eof()


@recipe(
    "repo-profile-ignored",
    "A session/new that asks for a profile and gets the plain answer of an agent that ignored it "
    "(answer from recording `config`).",
)
def repo_profile_ignored() -> list[Step]:
    r = Recording("config")
    return r.init() + r.new(expect={"params": {"_meta": {
        "it.straus.ego/profile": "wide", "it.straus.ego/ceilingProfile": "machine"}}}) + eof()


@recipe(
    "session-new-stdio-mcp",
    "The default MCP transport: session/new names `tuicommander` over stdio through the installed tuic-bridge, "
    "and ego calls a TUIC tool through it (recording `stdio-mcp`). The test fills in `$stdio_server`, the "
    "entry this host builds, because its paths are the host's.",
)
def session_new_stdio_mcp() -> list[Step]:
    r = Recording("stdio-mcp")
    return r.init() + r.new(expect={"params": {"mcpServers": ["$stdio_server"]}}) + r.turn(1) + eof()
