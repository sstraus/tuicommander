"""Turn scenarios: prompts, cancel, holds, compaction, config."""

from __future__ import annotations

import json  # noqa: F401

from fixture_core import *  # noqa: F401,F403


@recipe("prompt-turn", "One streamed turn (recording `stream`): it settles on idle, not on the prompt answer.")
def prompt_turn() -> list[Step]:
    r = Recording("stream")
    return r.init() + r.new() + r.turn(1) + eof()


@recipe(
    "prompt-idle-then-running",
    "The turn of `prompt-cancel` with one more idle, of earlier work, before its running and its answer. The agent "
    "waits for the cancel, so the client reads the answer before the idle that ends the turn.",
)
def prompt_idle_then_running() -> list[Step]:
    r = Recording("cancel")
    prompt, *rest = r.turn(1)
    return r.init() + r.new() + [prompt, rest[-1], *rest] + eof()


@recipe("prompt-second-turn", "Two turns in sequence (recording `second-turn`), each ended by its own idle.")
def prompt_second_turn() -> list[Step]:
    r = Recording("second-turn")
    return r.init() + r.new() + r.turn(1) + r.turn(2) + eof()


@recipe("prompt-cancel", "A cancel during a streaming turn (recording `cancel`); idle `cancelled` settles it.")
def prompt_cancel() -> list[Step]:
    r = Recording("cancel")
    return r.init() + r.new() + r.turn(1) + eof()


@recipe("prompt-cancel-two-views", "The cancelled turn of recording `cancel`, watched by two subscribers.")
def prompt_cancel_two_views() -> list[Step]:
    return prompt_cancel()


@recipe("prompt-stale-response", "A session closed mid-turn, resumed and prompted again (recording `close-running`).")
def prompt_stale_response() -> list[Step]:
    r = Recording("close-running")
    close = r.nth(lambda s: s.get("method") == "session/close")
    resumed = r.nth(lambda s: s.get("method") == "session/prompt", 2)
    return (
        r.init() + r.new()
        + r.span(r.nth(lambda s: s.get("method") == "session/prompt"), close - 1)
        + r.span(close, resumed - 1)
        + r.turn(2)
        + eof()
    )


@recipe("prompt-refused-content", "Ego 0.4.23 advertises image but not audio. An audio block never reaches it.")
def prompt_refused_content() -> list[Step]:
    r = Recording("stream")
    return r.init() + r.new() + [{"step": "expect_no_frame"}]


@recipe(
    "config-set",
    "One option set and the whole set back (recording `config`). The session/new answer carries the offer of the "
    "config_option_update that followed it: ego answers a new session before it measures the sandbox, so a real "
    "session/new never carries the offer.",
)
def config_set() -> list[Step]:
    r = Recording("config")
    return r.init() + with_offer(r.new(), measured_offer(r)) + answer_only(r, "session/set_config_option") + eof()


@recipe(
    "async-config",
    "An offer published after session/new, before any prompt: the pending session/new and the one "
    "config_option_update of recording `config`. A second session (recording `delete`) stays empty.",
)
def async_config() -> list[Step]:
    r = Recording("config")
    other = Recording("delete").new()
    offer = r.step(lambda s: update_kind(s) == "config_option_update")
    return r.init() + r.new() + other + [offer] + answer_only(r, "session/set_config_option") + eof()


@recipe(
    "ego-hold",
    "A pause asked during a turn lands at the next boundary, the turn ends paused, and a resume releases the hold "
    "(recording `hold`).",
)
def ego_hold() -> list[Step]:
    r = Recording("hold")
    resume = r.nth(lambda s: s.get("method") == "_it.straus.ego/resume")
    return r.init() + r.new() + r.span(r.nth(lambda s: s.get("method") == "session/prompt"), resume - 1) + call(
        r, "_it.straus.ego/resume", until=is_info) + eof()


@recipe("ego-compact", "An explicit compaction: the session keeps its id (recording `compact`).")
def ego_compact() -> list[Step]:
    r = Recording("compact")
    return r.init() + r.new() + call(r, "_it.straus.ego/compact") + eof()


@recipe(
    "ego-pause-settlement",
    "A pause during a turn ends it paused, a resume releases the hold, and the next prompt runs (recording `hold`).",
)
def ego_pause_settlement() -> list[Step]:
    r = Recording("hold")
    first = r.nth(lambda s: s.get("method") == "session/prompt")
    return r.init() + r.new() + r.span(first, len(r.steps) - 1) + eof()


@recipe(
    "ego-unheld-error",
    "A prompt refused with an ordinary error, not the hold code (recording `refused-block`).",
)
def ego_unheld_error() -> list[Step]:
    r = Recording("refused-block")
    return r.init() + r.new() + call(r, "session/prompt") + eof()


@recipe(
    "prompt-viewed-repo",
    "Two prompts with the viewed repository as a hint, the second joining the running turn, a cancel, and a "
    "prompt with no hint (recording `viewed-repo`).",
)
def prompt_viewed_repo() -> list[Step]:
    r = Recording("viewed-repo")
    first = r.nth(lambda s: s.get("method") == "session/prompt")
    steps = r.span(first, len(r.steps) - 1)
    prompts = [s for s in steps if s.get("method") == "session/prompt"]
    for prompt, repo in zip(prompts, ["/repo/one", "/repo/two"]):
        prompt["params"]["_meta"] = {"it.straus.tuicommander/viewedRepo": repo}
    prompts[2]["forbid_params"] = ["_meta"]
    return r.init() + r.new() + steps + eof()


@recipe(
    "v2-prompt-while-running",
    "A second prompt sent while the first runs joins the turn under its own fresh key, and one submission sent "
    "twice with the same key gets the same messageId (recording `prompt-while-running`).",
)
def v2_prompt_while_running() -> list[Step]:
    r = Recording("prompt-while-running")
    keys = recorded_keys("prompt-while-running")
    first = r.nth(lambda s: s.get("method") == "session/prompt")
    steps = r.span(first, r.index(is_idle, first))
    prompts = [s for s in steps if s.get("method") == "session/prompt"]
    prompts[0].update({"uuid_params": ["idempotencyKey"], "remember": {"idempotencyKey": "first"}})
    prompts[1].update({"uuid_params": ["idempotencyKey"], "differs": {"idempotencyKey": "first"}})
    for prompt in prompts[2:]:
        prompt["params"]["idempotencyKey"] = keys[2]
    assert keys[2] == keys[3], "the recording resent one submission"
    return r.init() + r.new() + steps + eof()


@recipe(
    "v2-resume-truncated",
    "A replaying resume whose replay stops before replay_complete and ends in an error: the recorded replay of "
    "`turn` without its marker, answered with the recorded -32002 of `unknown-ids` (a fault, not an ego answer).",
)
def v2_resume_truncated() -> list[Step]:
    r = Recording("turn")
    replay = call(r, "session/resume", 1)
    marker = next(i for i, s in enumerate(replay) if update_kind(s) == "replay_complete")
    request = replay[0]
    error = error_like(Recording("unknown-ids"), "session/resume", request["capture"])
    return r.init() + replay[:marker] + [error] + eof()


def pending_session(update: Callable[[Step], Step] = lambda step: step) -> list[Step]:
    """The recorded session/new that ego answers while it measures (`_meta["it.straus.ego/configOptions"].state =
    "pending"`, no offer) and the one config_option_update that follows."""
    r = Recording("config")
    offer = update(r.step(lambda s: update_kind(s) == "config_option_update"))
    # The test holds the update behind a session/list barrier, so it can read
    # the pending state before the offer lands.
    listing = answer_only(r, "session/list")
    return r.init() + r.new() + [listing[0], offer, listing[1]] + eof()


@recipe(
    "session-new-config-pending",
    "A session answered while its settings are measured, then the one config_option_update with the offer "
    "(recording `config`).",
)
def session_new_config_pending() -> list[Step]:
    return pending_session()


@recipe(
    "session-new-config-failed",
    "CONTRACT: a session answered while its settings are measured (recording `config`), then the one "
    "config_option_update reporting that measurement failed. A real ego does not fail a measurement on demand, so "
    "the recorded update is emptied and marked `failed` by hand, as ego's `failed_config_options` writes it.",
)
def session_new_config_failed() -> list[Step]:
    def failed(step: Step) -> Step:
        params = step["params"]
        return {**step, "params": {**params, "update": {**params["update"], "configOptions": [], "_meta": {
            "it.straus.ego/configOptions": {"state": "failed"},
            "it.straus.ego/error": {"code": -32603, "message": "sandbox measurement failed", "data": "no seatbelt"},
        }}}}

    return pending_session(failed)
