# ACP v2 recordings from a real ego

Every `*.rec.jsonl` here is one session between `scripts/acp-fixtures/record_ego_v2.py`,
acting as a v2 client, and the installed `ego acp` (ACP protocol v2), recorded on
2026-11-29. `config` and `fork-active` come from ego 0.4.27, `acp-mcp` and
`acp-mcp-cancel` from ego 0.4.25, `stdio-mcp` from ego 0.4.24, the others from ego 0.4.23. Each line is `{"dir": "out"|"in", "frame": <JSON-RPC frame>}`.

`scripts/acp-fixtures/scrub_recording.py` stored them. It changed two things and nothing
else: local paths became `/workspace/fixture` and `/Users/fixture`, and the rate-limit
values ego puts in `session_info_update` (they carry credential hashes) were dropped,
together with the frames that carried only those values.

The scenarios in the parent folder are built from these files by
`scripts/acp-fixtures/build_fixtures.py`; `--check` fails when a committed scenario differs
from what the recipes build. A recipe chooses frames and orders the client's expected
frames. It writes only these steps itself:

- fault steps (`raw`, `exit`, `close_stdout`, `await_file`): a real ego never sends a
  malformed frame or dies on cue;
- derived initialize answers (`no-extra-roots`, `no-lifecycle`, `no-ego-extensions`): the
  recorded answer with the named capabilities removed, for an agent that advertises less;
- `config-set`: the session/new answer carries the offer of the `config_option_update`
  that followed it, in place of `pending`. A real ego answers a new session before it
  measures the sandbox, so its session/new never carries the offer;
- `session-new-config-failed`: the recorded `config_option_update`, emptied and marked
  `failed` with an `it.straus.ego/error`. A real ego does not fail a measurement on demand;
- `elicitation-url-mode` and `interaction-unseatable`: the recorded trust question
  re-scoped (`url` mode, or a request instead of a session), because ego asks only in
  form mode inside a session;
- `v2-resume-truncated`: a recorded replay cut before `replay_complete` and answered
  with a recorded error.

Record again with `python3 scripts/acp-fixtures/record_ego_v2.py <scenario>`
(`--list` names them), store with `scrub_recording.py`, then rebuild.

| Recording | What the client did |
| --- | --- |
| `initialize` | v2 `initialize` only |
| `initialize-v1` | `initialize` asking for protocol v1 |
| `turn` | one prompt to idle, close, replaying resume, close, plain resume |
| `stream` | one prompt that streams eight chunks |
| `second-turn` | two prompts in sequence |
| `cancel` | `session/cancel` after the first chunk |
| `close-running` | `session/close` mid-turn, resume, prompt again |
| `prompt-while-running` | a second prompt during a turn, one submission sent twice with one key |
| `viewed-repo` | two prompts with a viewed-repo hint, cancel, a plain prompt |
| `refused-block` | a prompt with an audio block ego did not advertise (`-32602`) |
| `unknown-ids` | close, delete, resume and prompt of an id ego never opened |
| `method-not-found` | `session/load`, which v2 does not serve (`-32601`) |
| `refuse-new` | `session/new` with a relative cwd (`-32602`) |
| `config` | `session/new` answered `pending`, its one `config_option_update`, `set_config_option`, `session/list`, close, plain resume |
| `delete` | new, close, delete, list |
| `fork` | one turn, `session/fork`, replaying resume of the child |
| `fork-active` | cancelled, completed, failed and running turns, fork at the completed reply while the last turn runs |
| `hold` | pause during a turn, resume, next prompt |
| `compact` | one turn, explicit compaction, one more prompt |
| `permission` | a shell command asks permission, rejected once |
| `permission-allow` | a shell command asks permission, allowed once |
| `permission-cancel` | `session/cancel` while a permission is open |
| `stdio-mcp` | `tuicommander` over stdio through the installed tuic-bridge; ego calls `repo` through it |

## What ego 0.4.27 does (ego story 1233)

- A v2 `session/new` answers without `configOptions` and with
  `_meta["it.straus.ego/configOptions"].state = "pending"`; exactly one
  `config_option_update` with `state` `ready` and the offer follows (`config`,
  `fork-active`). `session-new-config-pending` and `async-config` replay these frames.
- A v2 `session/resume` and `session/fork` answer `configOptions` (`config`, `fork-active`).
- A v2 `session/fork` of a busy session answers while the parent's turn still
  streams (`fork-active`); `busy_fork_uses_the_last_completed_turn` asserts that
  the parent is still running.

Two cases a real ego does not produce on demand stay shaped by hand, from recorded
frames (see the list above): an offer inside the session/new answer (`config-set`)
and a failed measurement (`session-new-config-failed`).

The recordings made with ego 0.4.23 still show its session/new and session/resume
without a config offer. No test asserts that.
