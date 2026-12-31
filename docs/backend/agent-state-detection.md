# Agent State Detection Rules

These rules moved here from `AGENTS.md` to keep that file inside the
32,768-byte project-instruction budget. They stay binding for every agent;
`AGENTS.md` keeps a summary and a link to this page.

## Process identity after a macOS agent update

The foreground probe normally resolves a PID with `proc_pidpath`. An updater can
unlink the executable while the process still runs, so that call returns
`ENOENT`. In that case, TUIC reads the current kernel process name with
`proc_name` and applies the same agent classifier. It never substitutes a cached
agent identity. A shell or unknown name is not promoted to an agent, and a dead
PID still has no identity. Foreground/root ownership and composer readiness
checks remain unchanged. This fallback does not recover a missing executable
path when only that path, rather than the process name, identifies the agent.

## Desktop question actions

The desktop snapshot applier treats either `awaiting_input: true` or `agent_state:
"awaiting_input"` as a question, matching the backend activity classifier. The
next snapshot with neither signal clears the question fields. Backend errors
still take precedence over questions for the status indicator.

## Declared progress questions and active work

A question from `progress blocked` stays in Needs you until it is answered,
superseded, or its agent exits. It is separate from the native dialog on the
terminal. The declared question stays published while the shell is busy, idle or
resumed. The desktop keeps its question dots and counts, without also counting
the agent as working. A native dialog or permission keeps priority. The shell's
busy value remains independent: phone replies queue until the composer is ready,
and interrupting mail cancels physical work before delivering its payload.
The projection does not clear or rewrite the stored question. Plain declared
questions take text; only an explicit structured `question.kind = yes_no` offers the
phone Yes and No keys when idle. The read-time `question_is_declared` field is true
only when the declared question wins publication, and is absent for native questions.
The shared phone presentation uses it with `shell_state`: a busy declared question
keeps the working status and hides answer keys; idle restores the input status and
keys. The phone Needs you banner and ordering keep the open question. Hosts without
the field keep the previous phone presentation. Desktop fields and rendering do not
change. A revision-checked phone reply is queued while the declared-question owner works, without taking native
dialog keys or discarding a native draft. User queue entries retain the exact question
identity for settlement, even when another report repeats the same text in the same turn.
Only explicit queued replies wait for that identity. A different
open question holds the old answer visibly in the queue (`question_changed`); it is not
typed into that question, including through Send now. With no question open, the answer
can drain. Ordinary queued messages are never question-held, and held answers do not block
new submissions. Direct text, idle queue delivery and
Send now settle only their matching declared question and journal row after successful
writes. Busy Yes/No taps are refused without writing; idle declared Yes/No uses the
framed human reply path.

## The bottom zone is not agent output — never parse it

Below an agent's input box sits a status line **the user configures**: a Claude
Code `statusLine` command, a HUD plugin, a shell theme. Its height, glyphs and
wording are arbitrary, differ per install, and it may be absent entirely.

```
  ✻ Simmering… (5m 48s · ↓ 20.7k tokens)      ← agent output. Parse this.
  ─────────────────────────────────────────
  ❯                                           ← input box (2 rows)
  ─────────────────────────────────────────
  [Opus 5 (1M) | Team] ██░░ 22% | 📚 8        ← user's status line, ANY height.
  5h: 0% | 7d: 2% | $15.48 | 📅 $136.41         Ignore all of it.
  ◐ Bash: cargo test | ✓ Bash ×14
  ⏵⏵ bypass permissions on (shift+tab)        ← agent chrome. Also ignore.
```

**Rule: nothing at or below the input box may reach a parser.** Whatever is down
there is coincidence — a path reads as a plan file, a `?` as a question, a
numbered list as a choice prompt, `$15.48` as a token count. The agent's own
spinner sits *above* the input box, so trimming costs no signal.

Enforced by `chrome::find_chrome_cutoff`, applied to changed rows in `pty.rs`
before `parse_clean_lines`. It anchors on the input box and extends upward past
its padding. The unwindowed fallback accepts either a strict empty prompt or a
separator followed within four rows by a prompt; the latter preserves a draft
in a non-empty input box above an arbitrarily tall HUD without treating a lone
separator or markdown quote as chrome.

`find_agent_chrome_cutoff` replaces the shared grammar for an agent that repeats the
submitted prompt with the glyph of a composer and writes the answer below it
(#3890-a070). ego anchors on its own composer. OpenCode mini anchors on the composer
above its status row; while a read ends with no composer on the screen, only a dialog
keeps the shared cutoff. goose has a composer only when its `>` row is the last row.

**When you touch that cutoff, the failure mode to fear is failing open:** no
anchor found returns `None`, and `None` means no trim, so *every* status-line row
reaches *every* parser. That is exactly what happened with a status line taller
than `CHROME_SCAN_ROWS` — silent and total. Hence the unwindowed fallback to the
lowest empty prompt row (`lowest_input_box_row`). Never widen the loose
`is_prompt_line` search: unwindowed it matches a markdown blockquote.

**Deliberate exceptions** — these read the full screen on purpose:

| Site | Why |
|---|---|
| `parse_slash_menu` | Claude Code v2.1+ renders autocomplete items *below* the prompt chrome |
| `parse_choice_prompt` | scans bottom-up for a strict dialog shape (title + ≥2 numbered options) |
| question dedup screen-absence check (`pty.rs`) | asks "is this prompt still visible anywhere", not "is this content" |

## A failed tool call is an error only when the turn ends on it

`Error: Exit code N` (Claude Code's failed tool row) arms a candidate in
`SilenceState`. Real output after it clears the candidate. The silence timer
raises `tool-error` (red badge, **Needs you**) only after the tool-error silence
threshold **and** an idle shell: an agent often thinks longer than the threshold
after a failed call and then continues by itself, which is not a wait for the
user. The candidate stays parked while the shell is busy.

## One publisher, one projection (#3159-eee1)

`session_state_with_shell` derives `agent_state`, `stalled`, `background_work`
and the normalized `shell_state` at read time. Clients see that value only
through `session-state-changed`, which the accumulator publishes when an event
crosses its lane, deduplicated against the last published snapshot. A Bell
for a plain shell can skip the clone only when the live row, queue and shell
state already agree with the published view and no completion or expiry needs
rechecking. Agent sessions and ambiguous inputs still use the full projection.

- **Backend.** Every input written outside the lane calls
  `AppState::touch_session_inputs` inside its setter: the process-snapshot
  verdict and the background/foreground probes (`pty/screen.rs`), native
  authority (`transition_explicit_shell_state_impl`), ego owned work
  (`note_ego_owned_work`), agent identity and the blocked foreground
  (`apply_foreground_agent_observation`), and the stall tracker
  (`agent_health::sweep`, `agent_health::restart_silence`). A Compose enqueue
  wakes the accumulator after the flush attempt, so a silent PTY still reports
  its parked queue count. Never add a
  republish at a call site; a new input gets the call in its setter and a row
  in `every_session_input_setter_publishes_its_snapshot_change`.
- **Frontend.** `terminalActivity` (`src/utils/terminalVisualState.ts`) is the
  one projection for the status-bar counts, the repo header, the sidebar pill
  and the dot. An agent terminal with a snapshot is classified from
  `agentState` plus `stalled`; `shellState` of an agent terminal comes only from
  the snapshot. The raw `shell-state` event and the `get_shell_state` remount
  sync write `shellState` only for terminals that run no agent.

## Startup confirmations

Claude and Codex startup confirmations use the same Rust PTY question pipeline
as native requests. Recognition requires an active matching agent, a live
selected answer, the startup question, and its bottom confirmation footer.
Claude workspace trust, additional-directory trust, and external-import
confirmations and Codex Folder access, Hooks need review and the new-model
dialog set `awaiting_input`; the sidebar and
Activity Dashboard consume that session snapshot. A ready composer clears only
the startup question that this owner recorded, through the guarded native
question-clear path. A later tool request is not cleared by startup recovery.

The parsed question event and the managed parent's `state_change` mail carry
`dialog_kind`: `workspace_trust`, `additional_directory_trust`,
`external_imports`, `hook_trust`, `new_model`, or `unrecognised`. Hook review
requires its selected native answer and `enter confirm · esc skip` footer; it is never eligible for a managed
automatic answer. A native blocked marker can arrive first without text; the
later screen readout enriches that wait and notifies the parent with its kind.
Selection and wrapping changes update the question text but do not send another
typed notice for the same dialog kind. A later empty native report cannot erase
the named dialog. A clear requires a changed screen, not a cursor/title-only
chunk. The kind and guarded ownership come from the native readout, not from
classifying arbitrary question prose.

The footer match ignores letter case: Claude 2.1.358 writes `enter to confirm`
in lower case. Recognition does not answer any dialog in a user-opened session.
The managed-child first-run answer policy is separate (see
[PTY backend](pty.md)): workspace trust under its setting, and "No" to external
imports. A managed dialog that stays open about ten seconds after that answer is a
question like any other. Attachment-directory launch
grants are maintained separately from dialog recognition (3432-19c9).

Codex 0.180.0 offers a new model at startup (**Try new model** / **Use existing
model**, footer `enter/esc confirm · ⌃c quit`,
`codex-0.180.0-new-model-dialog-3851.json`). TUIC reports it as `new_model` and
never answers it: the model choice belongs to the user. The `›` of an option in
a dialog with a confirmation footer is not the Codex composer.

The Codex composer is the `›` row above a blank row and the footer. Codex 0.180.0
wraps a long status line in its alternate screen, so the footer has no fixed height:
up to four rows are recorded (`codex-0.180.0-four-row-footer-3869.tcap`), and TUIC
accepts up to eight. With `--no-alt-screen` Codex cuts the line instead. A
footer of more than two rows must be one block of indented rows; otherwise the `›`
is a submitted prompt in the history. A framed input box needs no such block.

### Before the first turn (#3851-e996)

`pty/first_turn.rs` decides whether a managed child has started. The first turn
is pending while the initial prompt is queued, or while the screen of a known
agent shows no composer and no work. A busy hook or a working screen ends the
second case. That case needs an interactive launch with a first prompt in its
arguments (`launch_instructions::opens_interface_with_prompt`): a one-shot run
such as `codex exec` never paints a composer, a wrapper command hides which form
it runs, and in a child without a prompt the draft of the user hides the composer.
It also needs an adapter whose ready composer is a committed capture: Claude,
Codex, agy, grok, goose and ego. OpenCode 2.5.1 is recorded at 80 columns only, and
the rows of pi are transcribed, so an unread screen of these two proves nothing.

- While it is pending, a quiet session is `starting`, not `idle` or `completed`.
  It produces no idle notice, no `ended_without_result` report and no reprompt.
- TUIC types nothing into a startup screen that it cannot read. After ten quiet
  seconds the screen text becomes a question of kind `unrecognised`, unless the
  user has a draft; a composer or work on the screen clears it. A Codex whose last
  row is `Waiting for startup  · esc cancel` keeps the prompt until its own startup
  ends (recorded: 22 to 25 seconds): it stays `starting` and asks nothing for 60 quiet
  seconds (#3880-c92a). The same 60 seconds hold for ego while its cursor is on an
  empty row. ego ends each line of its logo, its settings, the echo of the first prompt and
  the replay of a session, and draws its composer later. Its questions leave the cursor
  behind their text, so they are reported after ten seconds. Claude and Codex paint their
  start screen and their composer at once (#3925-3f69, #3943-0620).
  No other notice covers a startup that never ends: the stall
  rule reads only an agent that works, the stop rule only an idle one.
- A program can report `blocked` before its first turn (Grok and Antigravity do for their
  trust question). TUIC drops that wait without a text and asks with the screen text
  after 1.5 quiet seconds, or after 60 seconds if the screen never gets quiet. A choice
  dialog that a parser reads (Antigravity) keeps its options, and the same watcher adds
  the full text; the parent gets one message, with that text. The
  sign-in that Antigravity does by itself also reports `blocked`; each chunk of
  its spinner restarts the 1.5 seconds, so it is no question unless it lasts (#3881-1f6c).
  The silence clock cannot serve here: a chunk with only a spinner does not move it.
- A startup dialog also voids earlier readiness. After it closes, the prompt
  waits for a stable composer and, for a Codex that reports its state, for the
  first report. This wait ends 30 seconds after the dialog closes.
- A typed reply of the user to an open startup dialog gets `selection_required`: its
  Enter would confirm the selected option (#3875-119b). An `unrecognised` screen, or
  a dialog that only its confirmation footer identifies, refuses it only when it shows
  an option list (`startup_dialog::shows_option_list`), because it can also ask for text.
  The same holds for a wait that agy reports without readable options, for example its
  folder trust in a terminal under about 74 columns (#3883-767f).
- One rule decides for every agent whether a dialog would take typed text as keys:
  `dialog_answer::typed_reply_would_select`. It holds for a choice dialog, a wait without
  a question text, a startup dialog and an OpenCode dialog. Without it a typed "no"
  approved a Claude permission with its Enter, and on Codex its "n" denied and its "o"
  became a message. The reply, the raw composer text, the Yes and No keys and speech ask
  it. `named_option` finds the option that a refused text means; the phone then taps it,
  but only when its screen still shows the dialog that the person answered. It names no
  option that only arrows reach (agy, numbers above 9, the notes of Codex).
- The phone composer sends its text to a question as one reply. Elsewhere it marks its raw
  writes with `composer_text`, and `/write` refuses them in the same case (#3883-767f). The check is on the live screen, so it also holds before
  the dialog is reported. The key bar sends its keys without the mark.
- The Yes and No keys of the phone go through `pty/dialog_answer.rs` (#3879-a417). It
  finds the one row whose label means the answer, sends one arrow at a time, and sends
  Enter only after that row stayed selected for 300 ms on the live screen. Claude 2.1.358
  can move the selection back within 150 ms. Labels without a certain meaning, such as
  `Trust all and continue`, and options marked only with a colour get no key.

## Agent state detection — capture before you theorise

Working / idle / awaiting is decided from bytes an agent writes **once**, and
nothing retains them in the shape the decision saw. The ring holds 2 MB
(`OUTPUT_RING_BUFFER_CAPACITY`) and the VT log 10.000 lines
(`VT_LOG_BUFFER_CAPACITY`), so a busy agent still rolls past both, and what
survives is rendered rows rather than the chunk boundaries and timing the
detector actually read. Do not reason about the code first — record the stream,
then replay it.

(The 8192 that looks like a ring size is the default byte `limit` of
`GET /sessions/{id}/output`, `mcp_http/session.rs:460` — a page size, not a
retention bound.)

```bash
curl -X POST localhost:9876/diagnostics/capture -H 'content-type: application/json' \
     -d '{"enabled":true}'                      # every session
     -d '{"enabled":true,"session_id":"<id>"}'  # one session
curl localhost:9876/diagnostics/capture         # state + bytes written per session
```

Captures land in `<config dir>/captures/<session-id>.tcap`, capped at 512 KB each. TUICCAP3 preserves the initial terminal rows/columns plus output/input/reply direction (reply = the emulator's own answers to queries), original chunk boundaries, ordering, and monotonic timestamps. The decoder remains backward-compatible with TUICCAP2, geometry-less TUICCAP1 and legacy output-only `.raw` fixtures; a faithful replay of either old format must supply the observed geometry explicitly rather than silently assuming 41x128.
Off by default (one relaxed atomic load per chunk when off) — code in
`src-tauri/src/pty_capture.rs`.

**A reproduced failure becomes a fixture, always.** Drop the `.tcap` in
`src-tauri/src/fixtures/agent_prompts/` and add a case to the
`Awaiting-signal fixtures` block in `pty/tests.rs`: it replays the capture
through `raw_stream_events` + `parse_clean_lines` + `suppress_heuristic_question`
— the same composition production runs, shared on purpose so a test can never
assert against a pipeline that does not exist. Unit tests on the individual
parsers were never the gap; the pipeline around them was.

**Remove personal addresses before you commit a capture.** A shell prompt, a
terminal title or an agent banner records `user@host` or the account email.
Replace each one with an address of the same length at `example.com`: a capture
record stores its payload length, and a shorter text moves columns.

**That rule is mechanical, not honour-system.** `scripts/hooks/pre-commit`
(installed by `make hooks` / `make dev`) blocks a commit that changes detection
logic without staging anything under `src-tauri/src/fixtures/agent_prompts/`.
It is deliberately narrow — only added/removed lines count, comments and blank
lines are stripped, and outside `chrome.rs` (detection end to end) a detection
symbol must be named by a changed line or by the hunk's enclosing function.
Touching `pty.rs` is not the trigger; touching `awaiting_input`, or any line
inside `suppress_heuristic_question`, is. Replayed over the last 120 commits
that touch a gated file it fired on 24 — every `fix(agent-state):` among them.
CI runs the replay walk, which compares capture and trace path sets and verifies
every trace. `scripts/replay-oracle.sh regenerate` writes the reviewed traces.

The gate ignores formatting-only hunks (rustfmt reflow, trailing commas), pure
block moves, and plain reads of `.awaiting_input` / `.question_confident` /
`.question_text` (consumers such as push scheduling). If it still fires, the edit
probably does change detection: record the capture.

`TUIC_SKIP_FIXTURE_GATE=1` is allowed only when no capture can apply: a rename
or refactor whose behaviour the existing fixtures already replay unchanged.
Never for a fix, and never to save time. Put the reason in the commit message
as a trailer, because the env var leaves no trace:

```
Fixture-Gate-Skip: <why no detection behaviour changed>
TUIC_SKIP_FIXTURE_GATE=1 git commit ...     # never --no-verify: it also skips the Makefile gate
```

The orchestrator landing check will run `scripts/hooks/report-fixture-gate-skips.sh <range>`
and report every commit that carries the trailer (orchestrator story pending; it does not run yet).

**Three signals report awaiting, and they are not interchangeable:**

| Signal | Source | Applies to |
|---|---|---|
| OSC 7770 `state=awaiting` | TUIC hook | hook-instrumented agents, **only** on `PreToolUse(AskUserQuestion)` |
| OSC 777 `notify` | agent's own desktop notification | unambiguous `needs your permission` / `approval required` wording only; Claude's generic `is waiting for your input` also follows an ordinary completed turn and never sets awaiting |
| `Enter to select` footer | rendered screen | Ink dialogs, including hook-instrumented sessions through the full-screen presence recovery; the changed-row parser's heuristic copy is suppressed for hooked agents |

Claude can emit a native request while an unsent composer draft still owns input. An OSC 7501 `blocked` report can arrive before both the preview and the permission hook. Hold either signal internally, but do not publish the question or card until the native answer controls are on screen. The draft preview is not an answer control. Ordinary native requests without a draft still do not need a screen match.

Claude native permission ownership also consumes `PostToolBatch.tool_calls[].tool_use_id`.
A refused tool can end without `PostToolUse` or `PostToolUseFailure`; its batch
settles the same pending tool id and returns the tab to working. An unrelated
post-tool event or batch cannot clear an open question. The native session and
prompt checks apply to batch receipts too. The recorded 2.1.358 withdrawal is in
`fixtures/claude_hooks_3755` and the matching agent-prompt capture.

### Failed turn, refused login and background subagent

The Claude `Stop` and `StopFailure` receipts say how a turn ended. TUIC keeps two facts
from them for automation runs; neither adds an awaiting signal.

- `SessionState.turn_failure` is the `error` kind of `StopFailure` (`unknown` when it is
  absent). A new prompt, native busy, a submitted line or the return to the shell clears
  it. The error message is never read. Grok sets `unknown` on its own `stop_failure`,
  because no Grok payload was recorded.
- `SessionState.subagent_running` is true when the `Stop` receipt lists a `running` task
  of type `subagent` in `background_tasks`. The next receipt or prompt replaces it.
  Nothing else shows this work: the recorded subagent had no process and sent no hook for
  40 seconds (`claude-2.1.358-background-subagent-3814.md`). Other task types and
  `session_crons` were not recorded and are not read.

An agent that cannot use its login ends its turn and usually stays alive. TUIC
records that fact for automation runs. It does not block input and it adds no
awaiting signal.

- Claude: `turn_failure` is `authentication_failed`.
- Codex and ego: `pty/login_refusal.rs` matches the native rows of the current
  screen above the input box, by column and prefix.
- Other agents have no signal, because no rejected login was recorded for them.
- The recorded versions and the states that were not recorded are in
  `fixtures/agent_prompts/login-refused-3780.md`. Add a capture before you add an
  agent or a row.

Older hook installations report `outdated` (the UI shows `Hooks: re-enable`).
Re-enabling hooks through the existing toggle installs `PostToolBatch` without
replacing user hooks. The event must be installed and
loaded by the agent before the batch ends. Updating the hook file does not
replay a past batch or clear an already-latched wait; that wait still needs its
next real answer, matching settlement or turn end. No session is restarted or
cleared as part of the update. A new agent session loads the updated hook map.

Busy/idle evidence is ranked within one submitted-turn epoch. Lower-ranked
evidence never closes a turn held busy by a protocol signal, and the same rule
protects protocol-ranked awaiting state from the `question-cleared` screen
backstop. After a foreground agent delivers native busy, only that producer decides
busy/idle; screens, timers, shell OSC 133 and descendants cannot override it.
Configuration alone does not select this rule. Agents without a delivered native
busy keep the screen/process/silence fallback; a completion-only notifier does
not establish a complete turn source. Foreground identity withdrawal
retires native authority. The interface shows a ready composer with `background_work` as Background
without changing busy/idle authority, mail, or input routing.
Ego includes its owned children and background execs in
its coarse busy signal, so for ego its `agent-event` turn frames own busy and idle
after the first `turn_start` or `compaction_start`: `turn_start` is busy, and a
matching `turn_end` closes ordinary and owned-work turns through the same idle
transition. `session_start` identifies the session but does not take foreground
ownership; the startup composer still becomes ready through coarse idle.
Coarse owned-work tracking starts at `session_start`, independently of foreground
ownership: busy before the first native turn is retained, idle/error clear it,
and `session_end` retires it.
Anonymous coarse idle and prompt cannot change that foreground state, including
when nested command hooks write them into the root terminal. Terminals without
native foreground ownership retain the coarse lifecycle path. The native producer's
`turn_end.data.reason == "ContextOverflow"` holds busy until the compaction
scope settles or, if compaction is unavailable, the ready composer reports
coarse error; the latter shows an error with an idle shell. An error during an
open native turn retains refusal metadata without closing it. Awaiting set and
clear are unchanged: coarse awaiting still sets the flag, and prompt clears it;
native modal frames currently publish the request/card only. A coarse
busy outside a turn is owned work: `agent_state` stays idle at the ready composer
while `background_work` stays true (Background badge, suspend safety); mail, submit
and the queue reach the composer (#3064-3141, #3185-fa22). Ego has no
settings hook: coarse state posted to the hook side channel cannot change the
lifecycle of a recognized ego terminal (#3404-5c9e). Native
`compaction_start` and `compaction_end` frames hold foreground busy for the
compaction operation. While that hold is active, coarse idle remains background
metadata and cannot notify the parent that the agent stopped. The checkpoint
turn inside compaction does not retire the hold: successor activation remains
inside the same scope after that turn ends. `compaction_end` retires the hold
and settles activity only if no native turn is open; session reset also clears
it. Duplicate ends cannot settle activity again. These are additive producer
events, not screen-text or
ContextOverflow inference (#3434-eee8; ego #1467-39e5).

`ego-compaction-entry-3434.pty` preserves a raw retained-output excerpt from a
real native terminal on 2026-12-09: `turn_end` with `ContextOverflow`, then a
Compacting row. Capture was off, so original chunk timings and geometry are
unavailable. The replay supplies 63×160 test geometry explicitly and combines
the recorded screen paint with version-1 lifecycle contract frames; it is not
a claim of a timed TUICCAP replay. The producer's gated-provider PTY test checks
the real emitter separately. Managed-child
`ended_without_result` reports and reprompts wait until owned work clears and
then use a fresh idle grace period (#3360-2a77).

| Rank | What it knows | Recorded by |
|---|---|---|
| `Silence` | nothing moved for a while | the silence timer |
| `Screen` | what the rendered screen currently looks like | ready/working screen adapters, **and OSC 133** — see below |
| `Process` | the process itself changed | `protocol-stale` only, today (#771-4733) |
| `Protocol` | this turn began or ended | OSC 7770 `state=`, OSC 7501 root report, Codex `notify` turn-complete, a submitted line on a ready-adapter agent |

### Program Status Protocol, OSC 7501 (#3173-a96b)

Specification: Program Status Protocol (OSC 7501), revision 0.4 (2026-10-10),
Mitchell Hashimoto, <https://www.superlogical.com/rex/docs/build/program-status>;
summary with the same text at <https://control-codes.page/proposals/osc-7501/>.
Claude Code, agy and grok send the support query `OSC 7501 ; ?` followed by
another query that every terminal answers (DA1 `CSI c`; grok sends XTVERSION
`CSI > 0 q`). Codex sends reports without asking:
`state=working|idle|blocked|done:app=codex` (`codex-*.tcap`).

- **Support reply.** TUIC answers `OSC 7501 ; ?` with `OSC 7501 ; ?` and the
  terminator of the query, before the DA1 reply. The reply has no `states` or
  `kinds` list, which by the specification means exactly the five states and
  the three kinds. The reply holds nothing taken from a report.
- **One path.** The report parser (`tuic-terminal/src/program_status.rs`)
  turns a valid root report into the OSC 7770 `state=` payload and the event
  collector emits it as a `program-status` event with that payload. From there
  it takes the same `state` arm in `pty.rs` as a TUIC hook marker, with every
  guard of that arm: a Claude hook wait ignores busy, active grok hooks own the
  turn, the Codex child, open dialog and Stop holds apply. There is no second
  state machine. A Codex `awaiting` receipt or Action Required title edge
  cancels a held Stop from before that wait. Titles publish in wire order only
  when no native choice signature owns the question; they do not reparse an
  unchanged screen. Native MCP Field selectors use their displayed digits to
  select and submit an answer, even after a physical cursor move (#3723-95c6).
  Options above 9 use arrows and Enter, because the first digit submits.
- **Hooks own the turn start (#3582-533d).** After an OSC 7770 `state=busy` or
  `state=prompt` marker, a report `working` is ignored until the agent identity
  changes. Reports still close a turn, raise a wait and report an error.
  Claude Code 2.1.339 writes a root `working` with `msg` "1 shell still
  running" just after its Stop hook when a background shell runs, at an idle
  composer (`claude-2.1.339-background-shell-after-stop-3582.tcap`). Taken as
  busy it reopened the turn, and the Protocol rank kept the session busy, so
  mail and submit were refused. Background work is left to the process probe
  that the explicit idle arms (`background_work`), not to the shell state. The
  snapshot publishes that flag beside `agent_state=idle`, so idle close does not
  end an agent that waits for its own job (#3783-f7a5).

| OSC 7501 `state` | OSC 7770 `state` | Effect |
|---|---|---|
| `working` | `busy` | busy, unless a hook marker opened a turn |
| `blocked` | `awaiting` | confident wait, empty title; the screen adds the dialog |
| `idle`, `done` | `idle` | idle; TUIC has no unseen-result state |
| `clear` without `id` | `idle` | every record is gone, so nothing works; grok quits mid-turn with only `clear` |
| `error` | `error` | idle with `agent_error`; `msg` is the cause |
| unknown, missing, any `id` | — | nothing |

- **Rank.** A report is `Protocol` rank: the program states that its turn
  began or ended, as a TUIC hook does. It holds native busy and the screen,
  silence and OSC 133 cannot close it. Between a report and a hook marker the
  later one in wire order wins, subject to the guards above. Both are
  explicit: neither ranks above the other.
- **Root record only.** A report with an `id` describes a child record, for
  example a worker of the program. TUIC keeps one state per session, so it
  applies only reports without `id`.
- **Validation.** A report longer than 4096 bytes is dropped. A malformed pair
  is skipped, and the last of a repeated key wins. Any non-empty `id` marks a
  child record. TUIC reads `state`, `id` and the `msg` of an error, so it does
  not validate `kind`, `progress`, `app` or `title`.
- **A failed turn is not always a refusal (#3846-633b).** The base64 `msg` of a
  root `error` becomes `last_error` before the state ends the turn, so the parent
  mail and a refused submit name the cause. When the final-error rules of
  `output-parser.md` classify that text as `server` (a server or connection
  failure), the same input can succeed later: `session submit` is accepted and the
  automatic API-error retry may type `continue`, three times at most: a turn that
  ends in this state does not reset the budget. Mail wakes and plugin keepalives stay parked until the
  next turn, because every idle edge would type them again during an outage. A
  login failure, an unknown text, an absent `msg` and every ego `state=error` keep
  the block for automated input. The `StopFailure` kind of Claude decides before
  the text: `server_error` and `overloaded` are an outage, another known kind is not.
  For ego the reason `Provider` of its native `turn_end` is an outage; a refused
  request has another reason
  (`claude-2.1.358-lost-connection-3846.md`). ego reports its own retries through
  `ego-recovery`; Claude has already ended its turn, so that path does not apply.
- **Waiting mail after an outage (#3953-b0c0).** While such a turn is the last one,
  the maintenance sweep offers waiting work again, for a session with or without a
  parent: the mail wake for unread mail, or `continue` for a held notice, which then
  follows at the end of that turn. The waits are 1, 2, 5 and 10 minutes, then 15
  minutes each time, until a turn ends without an error. Nothing is typed when nothing
  waits. The line takes the path of an explicit submit, so a draft, a dialog or a
  composer that is not ready stops it. The automatic API-error retry uses the same
  write, so only one of the two types. A dialog or a composer that is not ready keeps
  that retry due, with a check every 5 seconds; a draft or a new turn of the agent ends
  it (`api_retry::fire`). A line that TUICommander typed does not clear
  the error of an outage; the started turn does. An Enter that stays in the composer
  thus leaves the next wake due. Codex gets no such line
  (`agent_health::wake_after_outage`, `pty::type_recovery_line`).
- **Lifetimes.** The specification drops `working` and `blocked` at process
  exit and at OSC 133 `A`. Process exit clears a wait and foreground identity
  withdrawal retires native authority. OSC 133 `A` alone is Screen rank and
  does not end a turn that a report holds.
- **Recorded after the answer** (`*-osc7501-reports-3173.tcap`): Claude Code
  2.1.322, agy 1.5.10 and grok 1.0.92 send reports once TUIC answers. agy
  reports `idle` when Esc interrupts a turn. grok sends only `clear` when it
  quits during a turn. The shell's OSC 133 `A` cannot end a turn that a
  `working` report holds (Screen rank), so a root `clear` is idle. agy and
  grok report their startup trust picker as `blocked` and the answer as `idle`.
- **First prompt of a spawned Codex (#3836-a7d9).** Codex draws its composer
  while it still loads and reads no input; it sends its first `idle` report when
  it is ready, 11.5 s later in
  `codex-0.169-stop-hook-continuation-3160.tcap`. The stable composer may still
  set the shell idle, but it does not release the initial prompt: the prompt
  waits for the first report or hook state. The 30-second delivery warning ends
  this wait, except behind a startup dialog (see
  [Before the first turn](#before-the-first-turn-3851-e996)). The rule needs a
  start banner of 0.163.0 or later: the captures of 0.156.1 to 0.162.1 hold no
  report, so those versions, and a Codex without a readable banner, get the
  prompt at the stable composer.

**Rank is about what a signal knows, not how it travelled. Arriving in an escape
sequence does not make something Protocol rank.** OSC 133 is the worked example
and the mistake to not repeat: it is *shell* integration, so `133;C` fires when a
foreground command starts and `133;D` when it exits — on a long-lived TUI agent,
once at launch and once at death. It cannot tell one turn from the next, so it
records at `Screen` rank and a stable Ready screen is allowed to close it.
Ranking it `Protocol` strands the tab BUSY for the agent's whole lifetime, which
is issue #535-d4f5.

That distinction is easy to lose because `SilenceState::explicit_busy()` accepts
`osc133-busy` alongside `hook-busy`. It is a **provenance** predicate — an
explicit marker set this, rather than inferred screen/activity — and deliberately
*not* a rank predicate; its sources do not share a rank. Anything deciding
whether evidence may hold a turn reads `evidence.busy.rank`. Reading
`explicit_busy()` instead is exactly how a past commit came to widen the
`note_ready_screen` guard and then invert one of three byte-identical tests to
match (#745-8ff1). A `SilenceState` carries no agent type, so the three
`*_recovers_long_lived_shell_busy` tests must always agree; if one of them is
red, making the trio disagree is never the fix.

Native question and permission frames use one readout in
`tuic-terminal/src/native_dialog.rs`, shared by output parsing, chrome trimming
and native answer bookkeeping. The historical column-zero `Enter to select`
footer remains supported. The recorded 2.1.339 and 2.1.358 question frames
instead have a two-space, arrow-first footer. Those frames require their
Ask header and numbered options with a selected answer. Their horizontal rule
is column zero; when it has scrolled off a short terminal, the Ask header must
be the first nonblank row. Scroll-marked options still count as visible native
controls. Footer actions distinguish select from toggle and allow the native
question-switch hint. A tabbed Ask header identifies the active question in a
multi-question form. The permission frame requires its rule, confirmation
title, selected numbered answer and footer. Cancel can accompany either amend
or confirm. The action order and contextual report hints do not change the
answer keys; an amend key is exposed only when the footer offers it.

The 2.1.358 multi-question, multi-select, clipped, create and fetch forms have
real chunk-preserving captures and screen-derived answer expectations under
`src/fixtures/agent_prompts/claude-2.1.358-native-*-3674.*`. A second multi-select
capture records the real digit binding checking Banana. Additional captures
record Enter checking Apple and focus on the unnumbered Submit row. On that
row the footer changes to `enter to confirm`, and on the text row of a single-choice question
to `enter to submit` (`claude-2.1.358-question-text-row-3897.tcap`). Enter ends the wait at
once, but in a form with several answers it can also only move to Submit. When the form is
painted again, the wait comes back (#3897-57d6). The digit of the text row only selects that
row, so it does not end the wait (`key_opens_text_row`). On that row a digit goes into the
text: for a signed answer the host reads the live screen and sends Up before the digit, and
for the digit of the row itself it sends nothing
(`claude-2.1.358-question-text-row-60-columns-3897.tcap`). A typed reply passes only while
the field is empty, because it would join the text that is there. Enter in the empty field paints
nothing, so that wait returns only with the next paint. The same frame readout retains
the checkbox choices and their selection mode. Down stops at Submit. The client
sends one Down per option before Enter to reach Submit from any row, without
using a highlight that cursor-only movement can leave stale. The installed CLI
refused preview fields during recording; no prose fallback is presented as a
native preview capture. The older recorded preview row `Chat about this` has no
printed number: its readout key is invented. The sender recognizes that existing
label and sends one Down less than the number of rows, then Enter. From the first
row this is the recorded sequence (Down, Down, Enter for three rows). From a later
row it relies on Down stopping at the final row, which no preview capture shows.
It never sends that row's invented digit. See
`claude-native-dialog-forms-3674.md` in that fixture
directory for the attempts and the exact validation refusal.

For the recorded 2.1.358 single-choice dialog, Up wraps from the first option
into the free-text row. A numbered key activates its row
independently of the current cursor: an answer submits immediately; the free-text
row opens its editor. A second real recording answers both multi-question tabs
with digits and activates Submit with its displayed digit; the submitted answers
match the tapped rows. The client sends that key alone in the existing
single-choice sender for options 1–9, without Enter or a count from the held highlight.
For choices 10 and above and for the unnumbered Claude preview row the host writes arrows
and Enter (see `live_selection_answer` below); typing `10` can answer option 1.
Desktop and phone send the key of the tapped option in one guarded `write_pty_parts`
request. The backend checks the signature once under the
writer lock, then writes every part in order with the existing per-part bookkeeping.
A real ego 0.5.9 partial repaint emitted `choice-cleared` followed by `choice-prompt`;
the accumulator assigned another dialog id, so the former per-key requests refused
the second arrow. The host now writes all keys of one answer in that request. A question changed before delivery is
still refused without writing any part. No inter-key pause is added: an owned ego
0.5.9 PTY accepted nine Downs plus Enter in one write and returned A10 (evidence:
`~/Gits/.tmp/3726/ego-batch/`). This rule does not change the choice-event signature.
The shared backend input resolver consumes a listed numbered answer for this
agent's `navigate-enter` prompt and tracks it as Enter rather than a draft digit.
Desktop and HTTP then use their normal submitted-line bookkeeping, including the
UserInput event, answered-dialog claim and draft/queue release. The unnumbered
preview row is not a numbered answer.

An answer is never a draft (#3766-4847). A listed key that answers a dialog without
a selection mode (command approvals, grok answers) is consumed: it enters no draft
and submits no line, so a denial does not open a turn, and a draft that the agent
kept under the dialog stays tracked. A listed key or a space that toggles a checkbox
is consumed too, also when it is typed in the terminal. A write that carries a choice
signature comes from `sendNativeChoice`; all its printable keys are consumed the same
way, which covers ego question cards. Other keys typed in the terminal keep their
line-editor semantics: agy digits outside an approval, and every digit in the composer.

Ego 0.5.9 has the same immediate digit-answer protocol for its single-choice
question. A recording of the installed binary with a local scripted provider
shows both arrow edges wrapping, so repeated arrows cannot anchor the cursor.
For options 1–9, the sender therefore sends the tapped digit alone, regardless
of the held highlight. The shared input resolver books it as Enter for both transports;
checkbox toggles and permission keys are consumed without a submission. The older
0.1.0 footer described number selection followed by Enter; that build is not
covered by this recording. Evidence: `ego-0.5.9-native-choice-red-3681.md`
in `src-tauri/src/fixtures/agent_prompts/`.

agy 1.6.1 wraps at both ends too, so arrows counted from a stale highlight turned a tap
on **No** into an approval. An approval takes the tapped digit at once; only the digit 4 of
the command approval is recorded, the others are assumed. The folder trust ignores digits,
and the digits of the question form are not recorded: there the host writes arrows plus Enter.

Clients never count arrows (#3917-012c). They send the key of the tapped option, and
`live_selection_answer` decides for every agent whether that key goes to the agent or
becomes arrows from the row that the live screen shows as selected, because the stored
highlight does not follow the arrow keys. Arrows and Enter serve numbers above 9, the
Claude row **Chat about this**, the agy folder trust and question, and single-choice lists
of other agents; arrows and Space serve checkboxes above 9; arrows and Tab open the notes of
Codex. When the live dialog is not the stored one, the host writes nothing and returns
`choice_changed`. It answers the same to a page from before the change that still sends
arrows. A host up to 2.1.6 does not turn keys into arrows and sends no `dialog_id`; there the
client refuses the taps that need arrows with "Answer in the terminal" and writes nothing.
Evidence: `*-stale-selection-3681.md` and `claude-preview-chat-2536.md`. Claude
lists above 9 are not recorded: Claude 2.1.358 limits its own question to four options, and
draws a longer MCP list without numbers and with another footer.

Do not trim arbitrary transcript rows into a match. Indented/quoted copies,
diffs, fenced code and a stale footer above a live composer are not native
frames. Keep recognized dialogs whole on mobile, and never classify their
selected numbered answer as a composer. The phone shows the OpenCode screen uncut:
its `›` row is the submitted prompt and its composer starts with `┃` (#3889-c1df). Permission labels wrapped under an
option remain one answer label. This readout does not change awaiting ownership
or nested-hook delivery/clear rules.

A hook-instrumented agent showing a picker that is *not* AskUserQuestion (plan
pickers, skill menus, anything with `Type something` / `Chat about this`) uses
the open Ink footer's full-screen presence recovery. The generic OSC 777
notification is insufficient evidence: it also arrives after normal prose at
the ready composer. Unambiguous permission notifications remain raw-stream
signals because the VT parser consumes escape sequences before clean-row parsing.

**Uncertain ego injection recovery** uses the native empty-composer adapter, not
silence alone. Only a post-uncertainty repaint followed by 1.5 seconds of stable
Ready may clear the uncertainty flag. Retained or wrapped drafts and modal rows
fail closed. The foreground probe still gates idle; recovery never requeues the
uncertain payload, but normal idle flush can deliver the next queued BG wake.
The adapter shapes are recorded in `ego-composer-1957*.tcap`.

Ego selector recovery accepts both single-answer and checkbox footers, including mid-word terminal wrapping. The complete footer must be the last nonblank content: answered selector history above newer output or a composer must never re-arm awaiting. Checkbox state uses `toggle-enter` and changes only on a toggle; Enter or Escape settles the dialog. Free-text modal text enriches an existing confident ego wait, never a ready composer. The mobile header question action supports all three forms.

Ego empty-title native awaiting markers are lifecycle events, not screen text: never deduplicate them through selector repaint state. MCP approval titles can contain explicit CRLF continuation rows before `Risk:`; preserve the complete contiguous `Allow …?` title and the exact native controls. The title of a child agent is `Child <name>: Allow …?`; the name can wrap away from `Allow` (`ego-0.5.9-child-permission-*-columns-3893.tcap`).

Ego selector and free-text titles share diagnostic, working-row and submitted-composer boundaries. Default-mode approvals require the native Allow/Risk/y-g-a-n-k-e-d shape (`g`, `a` and `k` are optional); n replaces choices with the refusal explanation prompt, and Enter settles it. Approval footer height is variable: read all rows after the last Risk anchor, require ordered native keys and the final details control, and reject retained approvals above newer output (`ego-wrapped-approval-2102.tcap`).

Codex native question parsing targets installed 0.162.1: `⌃]` / `⇧→` footer, Shift+Left to open, immediate numeric answers. The queued-panel heading is required; imperative titles are accepted only behind that exact panel shape. Enforced command approvals instead require their exact confirm/cancel footer and command question title; numeric refusal submits immediately. While the same native dialog and its unanswered controls remain active, a delayed idle hook cannot retract the approval or a /plan question. Answer input or a departed dialog permits normal completion. The distinct `/plan` question requires its Question counter and exact tab/enter/esc footer on one, two or three rows. The counter row can end with the countdown `· auto-resolves in …`. Narrow answer and description continuations stay in their native columns; second-column descriptions become hints, not answer labels (`codex-first-plan-narrow-2094.tcap`).

Grok native radio forms require a strict framed Ask or enforced-approval shape. Ask ends with z and a waiting header; enforced approvals carry title, command and scope controls. Numeric keys answer immediately. Selecting z retires choice buttons before publishing a text-only wait.

agy pickers (1.5.10: workspace trust, command approval, native question) require their exact navigation footer at column 2 within the last two content rows, a single `> ` cursor row and, for approval and question, sequential numbers. The composer stays visible during a turn; only the `esc to cancel` hint below it separates Working from Ready. Enter settles a picker (`agy-1.5.10-*.tcap`); for digits see `live_selection_answer` above. In a narrow terminal agy cuts the footer at the width, and a label of an approval or a question, or the title of a question, continues at column 0 (`agy-1.6.4-question-40-columns-3916.tcap`); the reader accepts a cut footer only when it fits one dialog. The approval of a tool has a `tool:<name>` row above `Grant requested permission?` (`agy-1.6.1-*-approval-40-columns-3893.tcap`). A folder trust whose explanation wraps is not read; the `blocked` report of agy then holds a wait without a text, which refuses typed text. agy 1.6.1 never drew the question form after the grant of its tool and reported `working`; agy 1.6.4 draws it and reports `blocked:kind=question`.

OpenCode 2.5.1 mini (`opencode-2.5.1-mini-*-3872.tcap`) is Ready when its last row is `<agent> · <model> … · ctrl+p menu` below a blank row and the `┃` composer; `esc interrupt`, or `esc stop` where the long form does not fit, in that row is Working, and `Default model` means that the model is still loading. OpenCode leaves `· ctrl+p menu` out where the row does not fit; the row without it counts only then, and only when it is not cut with `…` (`opencode-2.5.1-mini-dialog-words-30-columns-3907.tcap`). An open `Permission required` dialog is a text question without buttons, also without the TUIC plugin: its options stand side by side, and the choice buttons of TUIC move with the up and down keys. `Reject` and `Always allow` open a second step, which is a text question as well (`opencode_dialog_text`, `opencode-2.5.1-mini-permission-*-step-3897.tcap`); Escape opens the reject step from the request and goes back to the request from each second step. So **No** sends Escape at the request and then Enter, but Enter only when the reject step is on the screen with an empty field for 300 ms and no client wrote a key after the Escape (`opencode-2.5.1-mini-no-30-columns-3913.tcap`). In the step of `Always allow`, or with a typed reason, **No** sends nothing. The question ends when the dialog leaves the screen. Below 80 columns the options and the key hints stand on two rows; the reader compares their words, not the rows (recorded from 64 to 100 columns). At 52 columns and less a compact form ends with `pgup/pgdn scroll`, its reject step with `enter reject esc back` (`opencode-2.5.1-mini-dialog-steps-3911.json`, 20 to 52 columns). The TUIC plugin reports the wait without a text just before the paint; the dialog then gives the text.

A typed reply gets `selection_required` while an OpenCode dialog is open, because its Enter would confirm `Allow once`; automated text waits. For this refusal any part of a dialog is enough (`opencode_dialog_owns_keys`: `△`, `⇆`, an option or a key hint), also when no reader finds its text. The mini status row (`· ctrl+p menu`) as the last row proves that the composer owns the keys. Without that hint the `┃` frame above the last row is the proof, as long as no part of a dialog stands in the frame or below it.

**Every signal that sets awaiting needs a path that clears it.** The badge is
`SessionState.awaiting_input`, not an event, and it is sticky by construction —
whatever sets it owns nothing until something retracts it. These paths clear it:

| Clear | Fires on | Misses when |
|---|---|---|
| `user-input` | a non-empty typed line | the answer is a bare Enter |
| `status-line` | a parsed busy tick (low-confidence only) | busy is inferred from screen movement |
| `resolve_choice_prompt_input` | an option keypress | no `choice_prompt` was ever set |
| `question-cleared` | silence timer sees the question gone from the screen | — (the backstop; low-confidence only) |
| `protocol-question-cleared` | Claude renders `User declined to answer questions` after Esc and returns to a ready composer; or an accepted foreground observation revokes the agent on confirmed shell return | cancellation requires the matching dialog; exit withdrawal is turn-epoch scoped and does not fire for unknown helpers, stale samples or an unobserved startup preset |

A question that the agent declared with `progress blocked` is not in this table: it is
`SessionState.declared_question`, which the snapshot publishes as awaiting while no dialog
is open. Only `progress-superseded` and the end of the agent clear it. See
[pty.md](pty.md) for what counts as an answer.

`question-cleared` is the backstop that catches the rest. It never touches a
confident question: grok repaints while it waits, so "not on screen this tick"
is not proof of an answer.

**A Codex Stop hook idle is a stop request, not a turn end** (#3160-8006,
`codex-0.169-stop-hook-continuation-3160.tcap`). Codex starts all matching Stop
hooks together; one that returns `decision: block` continues the turn with no
frame of its own. The capture shows the TUIC hook's `state=idle` about 0.3 s
before the `Working (…) · Running hooks` footer, and a second identical idle
while another Stop hook still runs. So `handle_tuic_state` holds a Codex idle
under native busy as `codex_stop_requested_at` (`defer_codex_stop`): native
busy, the atom and the parent stay on the turn. The silence timer
(`confirm_codex_stop`) applies the Protocol idle once the screen has shown no
Working row for `AGENT_READY_CONFIRM` (1.5 s); a Working row restarts the
window, and a busy frame or a submission drops the request. This is the one
place a Codex Protocol idle waits on the screen; every other Codex hook frame
keeps its rank.

**Cancelling or rejecting a dialog ends the turn with no Stop hook** (Claude; Codex
likewise). The user's written answer (`resolve_choice_prompt_input` →
`note_dialog_answered`) or Esc (`note_interrupt_requested`) is a claim valid for
30 s. While it holds, an `Interrupted` screen (Claude `⎿ Interrupted · What should
Claude do instead?` above the composer, Codex `■ Conversation interrupted`)
releases native busy through `banner_interrupted` in `try_timer_idle_transition`.
The claim is **not consumed by the first tick**: that tick may only arm the
foreground probe, and a consumed claim left native busy stuck forever. A banner
alone never releases busy; it must follow a written answer or Esc
(`claude-2627-permission-{deny,escape}.tcap`, #3099-6f4e).

**Process exit clears awaiting.** `publish_session_exit` emits
`protocol-question-cleared` (`source=process-exit`) when the badge is set: a dead
process answers no dialog, and no screen repaint or hook arrives to retract it
(#3100-cafa, `process_exit_clears_a_confident_awaiting_badge`).

**Dialog recovery requires an active agent identity.** After foreground observation returns to the shell, a retained Ink footer or question title above its prompt is history, not a live dialog. Both full-screen recovery and silence-timer chat heuristics require that identity. Never re-arm awaiting from shell output just because that footer remains visible (`claude-question-exit-2091.tcap`).

**The mirror failure is a SET that never comes back.** A multi-question
`AskUserQuestion` answers one sub-question at a time; each repaints its title and
options while the `Enter to select` footer stays byte-identical. The changed-rows
parser needs a row to *change*, so sub-questions 2+ produce no signal at all and
the tab reads "working" while the agent waits. `rearm_awaiting_for_open_dialog`
(`pty.rs`) closes it by reading that footer off the **full screen** as a presence
level, not an edge, and re-arming only when the badge is off — one event per
spurious clear, never one per repaint. Do not extend it to parse the title,
options or the `⊠ … ✓ Submit` tab bar: those all move as the wizard advances,
which is precisely why the footer is the key.

**Legacy output-only `.raw` fixtures cannot reproduce a latched badge.** New
`.tcap` captures include user input and can replay SET/CLEAR ordering, but the
`Awaiting RETRACTION` block must still drive the real event-bus accumulator and
assert `SessionState` — the thing a tab actually renders.

**Do not exclude hook-instrumented sessions from dialog recovery.** A retained
PTY capture on 2026-09-21 showed `state=awaiting`, then fifteen `state=busy`
markers, then an open dialog while the session reported working. Recovery must
use the last pending Question/UserInput event in a chunk, not the presence of
any Question: a later clear supersedes it. Keep the column-0 footer anchor and
the guards against an existing badge, choice prompt, or pending question.

## Pi extension status ownership

Pi 0.84.2 exposes modal promises, not native prompt-start/end events. The managed extension wraps the shared public UI context at session start and retracts each modal in finally. Tool callbacks cannot publish busy through an open modal. Session shutdown invalidates old owners before their late promises settle. Accepted idle must clear a wait even when both frames share one PTY read. Native API and geometry-preserving modal evidence live in the Pi fixtures.

## Identified lifecycle writer envelope

This is the shared wire contract for the coordinated TUIC and ego writer
change (3659-c997 and 1548-ef2c). One admission decision precedes lifecycle
mutation on PTY output and anonymous hook receipts. Identified producers emit
on the PTY; generated hook HTTP receipts stay anonymous.

Install the TUIC release containing 3659-c997 before the ego release containing
1548-ef2c. An older TUIC drops the writer envelope and loses ego lifecycle states.
There is no compatibility mode.

An identified producer wraps each lifecycle verb in this OSC 7770 frame:

```text
ESC ] 7770 ; writer=1:<pid>:<verb>:<payload> BEL
```

ST (`ESC \`) is also a valid terminator. Split the payload at its first three
colons only: the inner payload can contain colons. `pid` is a positive decimal
process ID. TUIC reads the owner's native start time from the operating system
and retains `(pid, start time)` as its instance identity; the producer sends only
its PID.

The inner verb is `state`, `agent-event`, `error` or `ego-recovery`; its payload
retains its existing syntax and limits. An envelope cannot contain
another `writer` envelope. Unknown versions, malformed identities and invalid
inner verbs are not admitted. The envelope payload is at most 24 KiB; the inner native-event JSON remains
at most 16 KiB after base64 decoding. Envelope overhead also counts toward the
existing terminal receipt limit.

The producer obtains its identity from the operating system, not an inherited
terminal UUID or environment token. Current generated hooks and extensions remain anonymous and
retain the scoped legacy path when they are the terminal owner. The coordinated
ego producer supplies the identified path in this change. Compaction changes native session IDs, not the
process instance.

TUIC binds the terminal owner independently from incoming session IDs, using
the launched PTY process tree and native process-instance data. The root-most
agent in that launch tree keeps ownership; a nested agent cannot replace it.
The receiver verifies the envelope PID against that binding before changing state,
waiting, bindings, badges, tool readouts, recovery or error metadata. Native
session, turn and request correlation still applies inside the admitted stream.
Owner discovery starts at the PTY child, then its root-to-foreground ancestry.
A foreground wrapper is searched breadth-first, up to 16 levels and 256 processes;
ambiguous rootmost siblings do not bind. Unknown process inspection does not
reopen anonymous admission for an already identified owner. Actual process exit,
PID reuse or shell handback retires ownership. An anonymous shell
marker or native session-start message does not establish or retire it.

### Scoped producers and old ego

Ownership and identified-path capability are separate facts. The owner is not
chosen by the first envelope. A valid envelope from the independently verified
owner establishes that its identified path is available. That path admits only
that owner's envelopes. Foreign envelopes never establish capability or
ownership. Anonymous OSC 7501 reports and OSC 133 lifecycle updates then have
no lifecycle authority; their display and command-block data remain available.

An owner that has not established an identified path retains its existing
anonymous report, hook and native-event behavior, including the existing native
turn rules. This includes an older ego that emits no writer envelope. It does
not lose its states merely because TUIC was upgraded. Its existing nested-frame
exposure is not claimed fixed. Before capability is established, the scoped
anonymous behavior also remains in effect; this is not the strict rule. Screen
and process evidence continue to work independently of lifecycle envelopes.
## Continuous native provider recovery

A live ego `provider_recovery` snapshot projects supervisor stage `recovering`,
not `working` or silence-stalled. It does not publish an idle, completed or
awaiting-input lifecycle transition. The existing recovery overlay clears through
its ordinary producer/lifecycle clears. After five minutes the maintenance sweep
sends one parent `child_report` with identity, host-observed start and latest
optional provider cause; numeric-only legacy snapshots explicitly report the
missing cause. Repeated retries keep the same clock, and a clear resets it.


## Managed-child stop reports

The existing maintenance sweep reports stopped PTY children on their parent's
native inbox. It does not kill a PTY. The same inbox feeds terminal parents and
ACP bot parents; an ACP bot does not need a terminal. Current managed worker
launches, including workers handed off by a bot, create PTYs. ACP conversations
are not terminal `AgentType` children and are not inspected by the PTY sweep.

| Stop | Detection and delay | Parent receives | Recovery / evidence boundary |
|---|---|---|---|
| Refused turn | Published `error`, stable for 60 seconds before the first retry; 15 seconds after the next refusal | `child_report`, state `error`, error text and retry disposition | One `continue` at an idle empty composer; a second stop is reported without another retry. The `recovery: "retry"` mail stays in the inbox; only the report of the second stop is typed into the parent. Queued parent mail and owned background work do not hide a refusal. A native ego `turn_end` with outcome `failed` publishes error; later background notices do not replace the last turn outcome. A normal completed turn with owned work still defers reporting. |
| Rate / usage limit | Existing error or idle stop detection; working provider backoff is not a stop | Existing error retry/report or quiet-end report, with native reset/error text in `detail.reason` | Keep the one error retry and background-work guards. Parser retry estimates are not quota-reset guarantees. |
| Native dialog | First structured question publication, or five seconds of stable dialog state | `child_question`, state `blocked_dialog`, question identity/text | Keeps the task obligation open. Queued input does not suppress the dialog fallback. |
| Silent turn end | Idle/completed for 15 seconds, with no background work or pending input | `child_report`, state `ended_without_result` | One report reprompt; a second stop exhausts that recovery. A Codex child gets no reprompt: its first stop is the report. Unknown process inspection cannot prove absence of background work. |
| Typed input not confirmed | Idle/completed while `injection_delivery_uncertain` holds, for 30 seconds, with the same background-work and queue guards | `child_report`, state `not_started` | One notice and no reprompt: the composer may still hold the first input. The task obligation stays open. Turn evidence clears the mark, and the normal silent-turn-end rule applies again. |
| Continuous provider recovery | Five minutes of host-observed ego recovery | `child_report`, state `recovering`, start and latest optional cause | Provider retries continue. No new input and no closed task obligation. |
| Hung command / working silence | No input, output or report progress for the configured awake-time threshold, 30 minutes by default | `state_change`, state `stalled` | Nudge the worker unless it already sent RESULT or runs Codex; leave termination to the parent. |
| Agent process exit | Reader observes an exit not initiated by TUIC | `child_report`, state `dead`, exit code | Respect the stable peer's report obligation across a resumed PTY binding. A deliberate close/kill/suspend is not a surprise dead-child report. |
| Startup dialog / missing ready composer | Initial-prompt delivery verdict | `prompt_delivery_failed`, including `startup_dialog` when detected | Initial prompt remains queued until a ready composer is available. |

These rules consume shared snapshots for Claude, Codex, ego and Grok. Detection
still depends on the corresponding native hook/protocol or recorded screen
adapter: a report does not reconstruct an unknown provider reset. Retained
native usage-reset text remains in `detail.reason`. Parser retry estimates are
not reported as provider quota-reset times.

### Delivery to an Orchestrator bot

Lifecycle reports are stored before any wake is attempted. Each attended ACP
connection owns one inbox watcher, whether the agent uses MCP over ACP or the
stdio MCP bridge. The watcher debounces unread mail for two seconds and uses
the existing idle-only bot wake; MCP forwarding only delivers notifications.
Mail received during a turn is reconsidered when the turn settles; an idle
attachment also rechecks mail that arrived before attachment. The watcher
stops when its ACP connection settles, not when an MCP link reconnects.
An active durable bot retains its peer identity and inbox even without a PTY or
surviving child; deleting the bot ends that lifetime. An unreadable bot store
does not authorize discarding its mailbox. A new connection watcher also checks
retained unread mail: mail received while the bot's connection was absent must
not need a second message to wake it after resume.
Durable mail subscriptions retain their existing filters and acknowledgement
rules; this does not add another delivery queue.

A failed bot launch/resume is recorded through the existing bot refusal and
`needsYou` history projection, not only a warning log. Identical repeated
failures do not append duplicate history entries. A successful launch restores
the current pause/history admission state. Automatic launch retries keep the
existing five-minute backoff; these notices grant no approval to change bot
settings, resume unavailable work or retry a worker.

### Approval command readout

`ChoicePromptPayload.command` is optional display text, not an answer signature or
an input to state detection. Claude hook receipts are its only source. The hook
owner and native session/prompt must match, exactly one tool must be pending,
and its id must own the open wait after a matched PermissionRequest. Only a Bash
`tool_input.command` is shown; a Notification alone does not prove the command.
Bare captures, other agents, missing waits and parallel pending calls omit it.
The existing receipt input has no redaction stage; the readout adds no arguments
beyond the command already available to the same terminal viewer.
Desktop chat and phone use the same approval card. It shows the full command
without rewriting paths or line breaks, wrapped in a scroll box at most six lines
high. No clamp, expand button or tooltip hides part of the command.
An absent command adds no element or spacing.
