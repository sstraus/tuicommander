#!/usr/bin/env python3
"""Shared pieces of the ACP fixture builder: recordings, predicates, the recipe registry.

The builder makes the ACP fixture scenarios from the committed ego v2 recordings.

    python3 scripts/acp-fixtures/build_fixtures.py [--check]

Every agent frame a scenario writes (`respond`, `error`, `notify`, `request`)
is copied from a recording under `src-tauri/tests/fixtures/acp/recordings/`,
which `record_ego_v2.py` captured from a real `ego acp` v2 process and
`scrub_recording.py` stripped of local paths and credential hashes. A recipe
below only chooses which recorded frames a scenario replays and in what order
the client's frames are expected. Fault steps (`raw`, `exit`,
`close_stdout`, `stderr`) are the only steps a recipe writes itself, because
a real ego never sends a malformed frame or dies on cue.

`--check` rebuilds in memory and fails when a committed scenario differs, so a
hand edit to a generated file is caught.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Callable, Iterable

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from to_scenario import convert  # noqa: E402

FIXTURES = HERE.parents[1] / "src-tauri" / "tests" / "fixtures" / "acp"
RECORDINGS = FIXTURES / "recordings"
INIT_FILE = "ego-0.4.23-v2-initialize.json"

Step = dict


class Recording:
    """One recording as scenario steps, with helpers to pick frames from it."""

    def __init__(self, name: str):
        self.name = name
        lines = [json.loads(t) for t in (RECORDINGS / f"{name}.rec.jsonl").read_text().splitlines() if t.strip()]
        # Paths and rate limits were scrubbed when the recording was stored.
        self.steps: list[Step] = convert(lines, "\0", "\0", None, drop_answers=False)
        # A test chooses its own prompt text; the scenario checks only which
        # session a prompt names.
        for step in self.steps:
            if step.get("method") == "session/prompt" and step["step"] == "expect":
                step.get("params", {}).pop("prompt", None)

    # -- selection ------------------------------------------------------------

    def index(self, predicate: Callable[[Step], bool], start: int = 0) -> int:
        for i in range(start, len(self.steps)):
            if predicate(self.steps[i]):
                return i
        raise SystemExit(f"{self.name}: no step matches after {start}")

    def nth(self, predicate: Callable[[Step], bool], n: int = 1) -> int:
        i = -1
        for _ in range(n):
            i = self.index(predicate, i + 1)
        return i

    def step(self, predicate: Callable[[Step], bool], n: int = 1) -> Step:
        return dict(self.steps[self.nth(predicate, n)])

    def span(
        self, start: int, end: int, keep: Callable[[Step], bool] = lambda _s: True, trust: bool = False
    ) -> list[Step]:
        """Steps start..=end, without the trust question unless asked."""
        out = []
        skip_answer = set()
        for s in self.steps[start : end + 1]:
            if is_trust_question(s) and not trust:
                skip_answer.add(s["id"])
                continue
            if s["step"] == "expect_response" and s["id"] in skip_answer:
                continue
            if keep(s):
                out.append(dict(s))
        return out

    # -- common blocks --------------------------------------------------------

    def init(self) -> list[Step]:
        return [
            {"step": "expect", "method": "initialize", "capture": "c1", "params": {"protocolVersion": 2}},
            {"step": "respond", "to": "c1", "result_file": INIT_FILE},
        ]

    def new(self, n: int = 1, expect: dict | None = None) -> list[Step]:
        i = self.nth(lambda s: s.get("method") == "session/new", n)
        step = dict(self.steps[i])
        step.update(expect or {})
        answer = self.steps[self.index(lambda s: s.get("to") == step["capture"])]
        return [step, dict(answer)]

    def session_id(self, n: int = 1) -> str:
        i = self.nth(lambda s: s.get("method") == "session/new", n)
        capture = self.steps[i]["capture"]
        return self.steps[self.index(lambda s: s.get("to") == capture)]["result"]["sessionId"]

    def turn(self, n: int = 1, keep: Callable[[Step], bool] = lambda _s: True, trust: bool = False) -> list[Step]:
        """The n-th `session/prompt` and everything up to the idle that ends it."""
        start = self.nth(lambda s: s.get("method") == "session/prompt", n)
        end = self.index(is_idle, start)
        return self.span(start, end, keep, trust)


# -- predicates ---------------------------------------------------------------

def update_kind(step: Step) -> str | None:
    if step.get("method") != "session/update":
        return None
    return step["params"]["update"].get("sessionUpdate")


def is_idle(step: Step) -> bool:
    return update_kind(step) == "state_update" and step["params"]["update"].get("state") == "idle"


def is_trust_question(step: Step) -> bool:
    return step.get("method") == "elicitation/create" and "Trust the workspace" in step["params"].get("message", "")


def without(*kinds: str) -> Callable[[Step], bool]:
    return lambda s: update_kind(s) not in kinds


# -- recipes --------------------------------------------------------------------

RECIPES: dict[str, tuple[str, Callable[[], list[Step]]]] = {}


def recipe(name: str, comment: str):
    def register(fn: Callable[[], list[Step]]):
        RECIPES[name] = (comment, fn)
        return fn

    return register


def eof() -> list[Step]:
    return [{"step": "await_stdin_eof"}]


def initialize_result() -> dict:
    return json.loads((FIXTURES / INIT_FILE).read_text())


def derived_init(remove: Iterable[tuple[str, ...]]) -> list[Step]:
    """The recorded initialize answer with capabilities taken away.

    Real ego advertises every v2 capability this client gates on, so a test of
    an agent that advertises less has no recording to replay. The answer is the
    recorded one with exactly the named keys removed, and nothing added.
    """
    result = initialize_result()
    for path in remove:
        node = result
        for key in path[:-1]:
            node = node[key]
        del node[path[-1]]
    return [
        {"step": "expect", "method": "initialize", "capture": "c1", "params": {"protocolVersion": 2}},
        {"step": "respond", "to": "c1", "result": result},
    ]


def error_like(r: Recording, method: str, to: str) -> Step:
    """The recorded error answer to `method`, aimed at another request."""
    capture = r.step(lambda s: s.get("method") == method)["capture"]
    error = r.step(lambda s: s["step"] == "error" and s["to"] == capture)
    return {**error, "to": to}


def list_answer(to: str) -> list[Step]:
    r = Recording("config")
    capture = r.step(lambda s: s.get("method") == "session/list")["capture"]
    return [
        {"step": "expect", "method": "session/list", "capture": to},
        {**r.step(lambda s: s.get("to") == capture), "to": to},
    ]


def call(r: Recording, method: str, n: int = 1, until: Callable[[Step], bool] | None = None, expect: dict | None = None) -> list[Step]:
    """The n-th client request `method`, every agent frame up to its answer, and
    (with `until`) the frames after it up to the first that matches."""
    start = r.nth(lambda s: s.get("method") == method and s["step"] == "expect", n)
    capture = r.steps[start].get("capture")
    end = r.index(lambda s: s.get("to") == capture, start) if capture else start
    if until is not None:
        end = r.index(until, end)
    steps = r.span(start, end)
    steps[0].update(expect or {})
    return steps


def answer_only(r: Recording, method: str, n: int = 1, expect: dict | None = None) -> list[Step]:
    """The n-th request `method` and its answer, without the frames between."""
    start = r.nth(lambda s: s.get("method") == method and s["step"] == "expect", n)
    request = dict(r.steps[start])
    request.update(expect or {})
    answer = dict(r.steps[r.index(lambda s: s.get("to") == request["capture"], start)])
    return [request, answer]


def is_info(step: Step) -> bool:
    return update_kind(step) == "session_info_update"


TUIC_MCP = [{"type": "http", "name": "tuicommander", "url": "$loopback_mcp_url",
             "headers": [{"name": "Authorization", "value": "$bearer"}]}]


def mcp_session(env: list[Step]) -> list[Step]:
    """A session/new and a reopen that both carry only `tuicommander` over http
    (answers from recording `fork`)."""
    r = Recording("fork")
    child = r.step(lambda s: s.get("method") == "session/resume")["params"]["sessionId"]
    new, answer = r.new(expect={"params": {"mcpServers": TUIC_MCP}})
    reopen = call(r, "session/resume", 1, until=is_info,
                  expect={"params": {"sessionId": child, "replayFrom": {"type": "start"}, "mcpServers": TUIC_MCP}})
    return env + r.init() + [new, answer] + reopen + eof()


def with_offer(new: list[Step], options: list[dict]) -> list[Step]:
    """A session/new answer that carries an option set instead of `pending`.

    ego answers a new session before it measures the sandbox (recording
    `config`: `pending`, then one update), so a test of the client's own
    validation of an offer in the answer gets a recorded set.
    """
    request, answer = new
    result = {key: value for key, value in answer["result"].items() if key != "_meta"}
    return [request, {**answer, "result": {**result, "configOptions": options}}]


def measured_offer(r: Recording) -> list[dict]:
    """The offer of the one config_option_update that ends `pending`."""
    return r.step(lambda s: update_kind(s) == "config_option_update")["params"]["update"]["configOptions"]


def is_permission(step: Step) -> bool:
    return step.get("method") == "session/request_permission"


def permission_turn(name: str, keep: Callable[[Step], bool] = lambda _s: True) -> list[Step]:
    """A recording that selects the `default` mode before its prompt: the turn,
    without the mode change the test does not make."""
    r = Recording(name)
    return r.init() + r.new() + r.turn(1, keep)


def trust_question(r: Recording) -> Step:
    return dict(r.step(is_trust_question))


def recorded_keys(name: str) -> list[str]:
    """The idempotency keys the recorder sent with each prompt, in order."""
    lines = [json.loads(t) for t in (RECORDINGS / f"{name}.rec.jsonl").read_text().splitlines() if t.strip()]
    return [line["frame"]["params"]["idempotencyKey"] for line in lines
            if line["dir"] == "out" and line["frame"].get("method") == "session/prompt"]
