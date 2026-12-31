# Agent Session Management

Suspending a managed child retains its parent and current report obligation in TUIC’s own suspend record. Resume restores them for the same stable peer, including after a backend restart: `TUIC_PARENT`, parent mail and stopped-child reports keep the original destination. A task already reported stays closed until a new parent task arrives by mail or terminal submit. Resume also retains `keep_open`; idle-close reads holds, unread mail and background wake evidence under the stable peer identity. Desktop and browser session-created events restore the parent on the retained tab. Client metadata cannot supply a parent, and a normal close does not create a retained parent.

## Shared PTY launch service

HTTP `POST /sessions/agent` and managed launches use `launch_service::spawn`.
Each Rust adapter supplies a required `SpawnOrigin`; request JSON cannot select it.
HTTP keeps its owner admission and binary validation before building a
`SpawnRequest`. The shared service enforces the session cap and terminal size.
Process creation runs on the blocking pool for async adapters.

| Origin | Session cap | Identity | Managed first-run and peer enrollment |
| --- | --- | --- | --- |
| Managed | Existing shared cap | Reserved or fresh identity | Yes |
| Owner HTTP | Shared cap, with HTTP 429 on refusal | Fresh root identity | No |

Only managed launches add the Codex update/trust overrides, managed ego arguments,
managed temporary-directory default, engagement contracts and automatic peer/inbox
registration. Phone launches retain native first-run dialogs. Their explicit argv
is literal: no placeholder substitution, prompt injection or structured
model/output flags are added to it. Without explicit argv, their Claude-style
flag builder retains the positional prompt, including an empty one. HTTP keeps
its rejection of a bare prompt for unsupported named agents.

HTTP launches receive shared grid/alias registration, a `SessionCreated` bus event
and a native `session-created` event, including in print mode. Only managed
launches create the in-memory spawn task before starting the reader, so fast EOF
can settle it. Phone responses return only the session ID and do not extend output
retention through a task. Task records use the existing task TTL and cleanup.
Preparation and launch receipts are computed once rather than once per PTY retry.
The shared binding guard removes an identity binding after writer or reader
acquisition fails. Desktop tabs, restore and resume use the PTY commands, not this
launch service.

## Backend-owned Bot sessions (2.1.6)

Bots are separate from the PTY discovery rules below. One active Orchestrator and
one active Architect may exist. Their main sessions use ego, Codex ACP or Claude
ACP through the shared AI Chat launch path and
are owned by `bots/runtime.rs`, not a terminal tab or an open conversation view.
The persisted launch snapshot retains agent identity, workspace, executable, arguments,
environment, model and engagement-contract content/version. Startup resumes that
binding; the maintenance loop retries disconnected sessions every 30 seconds.
A changed override does not rewrite a retained session's snapshot. Workers inherit
its pinned engagement version and worker directives rather than a later override.

Pause refuses new work, including inbox wakes and automatic rotation, with a
bot-attributed Needs-you reason. Stop-children includes contracted descendants
even after an intermediate parent exits, without stopping the main bot. Confirmed
delete drains committed events, stops connections and retains history for 30 days.

Rotation waits for idle and carries at most 24,000 UTF-8 bytes of recent retained
conversation text, excluding tool output. The binding chain and dated divider
stitch readable history without reopening or rewriting harness transcripts.
The carried text names a request that did not finish and tells the new session to wait
for the user. A request is also unfinished when its turn ended normally but the last
`background` list of the session still names work that it started. A `state_update`
without the list means "not reported", so the previous list stays valid; an agent that
never sends one gets no such notice. The automatic rotation of a full session does not
name background work, because nobody may be present to answer. ego
0.5.9 lists no command after a turn because it ends its background commands with the
turn. A worker that TUIC started is not such work: it survives the change and reports to
the same bot.
Unread cursors belong to retained bot history. A persistence or stream failure
stops the connection and records a Needs-you reason instead of accepting more work.

Crew attribution follows retained bot bindings and contracted descendants. A
retained worker without a live process or terminal completion is **lost**, not
automatically resumed. Workflow runs retain their initiating session identity and
are projected from the workflow ledger. These identities do not turn Bots into
PTY `AgentType` values or introduce another worker scheduler.

See [Bots](../user-guide/bots.md), [engagement contracts](engagement-contracts.md)
and [persistence](persistence.md) for user controls, launch instructions and retention.

These rules moved here from `AGENTS.md` to keep that file inside the
32,768-byte project-instruction budget. They stay binding for every agent;
`AGENTS.md` keeps a summary and a link to this page.

## Agent Session Management

Windows discovery ignores `conhost.exe` and `OpenConsole.exe` before it follows a single child from the shell. A saved console host command from an older version cannot resume an agent. Start the agent again to record its command. On Windows, restore adds `&` before a quoted executable for PowerShell and pwsh only. The stored command does not include that shell operator. For cmd.exe, restore expands `%NAME%` references once against the child environment before it passes the command through `TUIC_STARTUP_COMMAND`. Unknown names remain unchanged; `%CD%` uses the child working directory unless an environment entry overrides it. This expansion preserves carets and quoted ampersands and does not implement cmd substring or replacement syntax.

### Automatic delivery to managed Codex terminals

The terminal is not an automatic delivery transport. Normal mail and lifecycle events stay in the inbox if an active reader does not take them. Urgent mail falls back to the same inbox, without sending Escape or typing the message. An `inbox_only` reply reports storage, not turn acceptance: its `warning` says that the recipient was not told and names `session action=submit`. The warning reports non-delivery; it is not a wake, and TUIC does not submit for the sender. Parent mail opens the report obligation of a Codex child only when an active `wait` takes it. Compose labels background completions as held for Codex. They remain readable and cancellable, but cannot drain or be steered after an idle transition or a foreground agent change in the same PTY. Deliberate holds do not trigger the overdue-wake probe. The runner receipt retains the original completion independently of the live session. Held entries do not block explicit submits.

<!-- DEFERRED (2026-12-01) — deliver through an exact app-server/thread/generation binding only after verifying ownership and distinguishing queue acceptance from turn acceptance. -->


TUIC tracks each agent's session ID for resume-after-restart. Two strategies coexist:

**Discovery-based (Claude, agy, Codex, Grok).** TUIC does NOT inject `--session-id` at launch — the agent creates its own ID. TUIC discovers the active session and re-checks it on every idle↔busy transition and every 30s poll, so an agent that starts a replacement session is picked up. Resume uses `agentSessionId` (disk-discovered), not `tuicSession`.

Discovery has two tiers, and the difference is not cosmetic:

| Tier | Agents | Source |
|---|---|---|
| **Exact** | Claude, grok | the agent's own pid→session registry: `$CLAUDE_CONFIG_DIR/sessions/<pid>.json`, `~/.grok/active_sessions.json`. `get_session_leaf_pid` returns the agent's pid (verified: it stays the agent even while a tool subprocess runs) |
| **Exact** | Codex with TUIC hooks | the binding that Codex reports for its own process and tab (`codex_binding::reported`), confirmed by its transcript |
| **Heuristic** | agy, Codex without that report, and any Claude/grok too old to publish a registry | newest unclaimed session file under the project dir |

**The heuristic is not a binding, and no amount of tuning makes it one.** N agent tabs in one folder all scan the same directory, so whichever tab polls first takes the newest file regardless of whose it is; the rest take another tab's session or nothing. `claimed_ids` only stops two tabs holding the *same* id — it cannot tell whose is whose. That is issue #119: measured on a live instance, 3 of 6 Claude tabs held no id and one held a different tab's, so every tab resumed with `claude --continue` into the same conversation.

**A reported Codex conversation wins over the search.** When the running Codex reported its conversation, discovery and suspend use that id. If its transcript is not confirmed, discovery answers nothing instead of the newest file of the folder. A tab without a report never gets a conversation that another tab reported (#3850-188e).

**A resumed Codex carries its id in its command.** It sends its report only with the first prompt, so a resumed idle tab has none. Until the report comes, discovery and suspend use the id in the arguments of the live process (`codex resume <id>`) before the folder search. Other agents do not use their launch id: an empty discovery keeps the known id of the tab, which can be newer. A Codex without TUIC hooks never reports, so after `/new` it keeps the id it was resumed with, also when a newer rollout exists.

**A known id outlives an empty discovery.** The Codex search accepts only a rollout that changed in the last 300 seconds, so an idle resumed conversation is not found again. From the restore of a tab until its agent runs in the new PTY, `resumePending` is true, and the frontend keeps the saved session id and the saved record through every change of the detected agent. Only the foreground process ends that state, or a refusal of the offer, which clears the id of that offer. A click on Resume starts it again with the id of the saved record, because another command of the agent can have run in the tab before the click. An agent that never starts leaves the record, so the next restart offers it again. Without a known id, a resume never asks for the newest conversation of the folder, because it can belong to another tab: Claude runs `claude --resume` and Codex runs `codex resume`, which show their session list. Grok and agy have no command for a list of the folder and start without a conversation. OpenCode, Amp, Cursor and pi have no session tracking and still continue their last conversation.

**Session-owned transcript reads.** Terminal Chat, Discussion and Progress Flow use the process registry, not the newest-file heuristic. The recorded PID and current cwd must match. If the exact UUID transcript is absent from the current project bucket, these reads check the other project buckets in the same config directory for that UUID. Claude can keep the transcript in its original bucket after a cwd change. Child lanes come from the directory beside that resolved transcript. Resume discovery keeps its existing cwd-scoped rules.

**The launch command does not depend on the conversation (#3919-41bf).** Claude names its project folder after the real path, so TUIC resolves symbolic links in the folder of the tab before it looks there. When the conversation is still unknown, discovery answers `sessionId: null` with the launch command, if the foreground process is the agent. Without a saved command, a tab that the user opened resumes with the default run configuration, or else the first one. A child of another agent takes nothing from a configuration then, also when its caller had no identity and so is not recorded as its parent: it runs the plain program with its resume command, so it can ask for more permissions, loses its model, and is not resumed if its conversation is in another profile folder. The log has a warning with the reason at suspend, and an info line with the run configuration at resume.

**Finding the id is only half of a resume — the other half is which store holds it.** A shell alias is expanded before `exec`, so a run config that reads `c2` with an empty `env` is not what runs: the process is `claude --dangerously-skip-permissions` under `CLAUDE_CONFIG_DIR=~/.claude-private`, and TUIC never sees the assignment. While the agent lives, discovery reads argv and env off the process and rebuilds the real command into `agentLaunchCommand`; at restore time the pid is gone and that string is the only record left. The rebuilt command leaves out the prompt that started the agent, because the conversation already holds it: the exact argument of a TUIC spawn, found through the `sessionId` of the PTY, and everything after `--`. A prompt that the user typed without `--`, or that a run config puts inside another argument, cannot be told from a flag value and stays. For a child of any agent TUIC does not depend on argv: it saves the program and the options the caller chose at spawn, without the prompt and without its own arguments (`SavedLaunch`), and the resume uses them. The saved command starts with `TUIC_RUN_CONFIG=<name>`, the run config that started the child, or an empty value. The resume takes the environment from that run config, so the record holds no value of it; only the folders in `AGENT_ENV_VARS` are written. Variables that the caller of the spawn set are not saved. A launch through a subcommand, an option that contains the task and an option whose name or value looks like a secret and an option with inline JSON or a list are not saved, not even from the process, and the log gives the reason. The check prefers to refuse: it also refuses some harmless options, such as `model_auto_compact_token_limit=200000`. Do not re-derive the config dir from the run config: `c` and `c2` differ *only* in an env var neither one declares, so the default config verifies an id in `~/.claude` and then sends `--resume` to a binary that reads `~/.claude-private` — Claude answers `No conversation found with session ID`, and the transcript is sitting untouched in the other directory.

So when you add a discovery-based agent, look for a pid registry *first*. Codex 0.153 has none — `session_index.jsonl` carries only id/name/updated_at, the rollout `session_meta` has no pid, and there is no `--session-id` flag — so it stays heuristic on purpose, cwd-scoped by the rollout's recorded `cwd`. agy is worse and knowingly so: its conversation files (`~/.gemini/antigravity-cli/conversations/<uuid>.db`) carry no readable cwd or pid, so it is not even cwd-scoped (see the `DEFERRED` note on `discover_agy_session`; the hook payload's `conversationId` is the exact path). Resume is `agy --conversation <id>`. Do not close either gap by guessing a path-hashing scheme — verify against a real install.

**Forced injection (Goose).** Shell wrapper injects `--name $TUIC_SESSION` into `goose session/run` commands. The TUIC tab UUID IS the goose session name. Discovery returns `None` (SQLite storage, no filesystem scan). Resume uses `tuicSession`.

**No session tracking (Amp, Cursor, Droid, OpenCode, pi).** Either no local session files, cloud-only, or no UUID-based resume. `TUIC_SESSION` env var is available but unused.

When adding a new agent: choose discovery-based if the agent writes session files to disk (add `sessionDiscovery` to `agents.ts` and a Rust `discover_*_session` to `agent_session.rs`). Choose forced injection only when discovery is impossible (e.g., SQLite-only storage).

All of the above describes the **PTY** transport. The AI Chat `ego` uses ACP and is not an `AgentType`. Read SPEC.md → "PTY versus ACP routing" before wiring either transport: a session has exactly one transport, with no fallback.

`ego` has three distinct faces: standalone CLI outside TUIC; AI Chat over ACP as an orchestration peer with a host-issued, durable `TUIC_SESSION` but **no** tab, PTY or terminal parser; and a separately launched terminal CLI over PTY, which may have an `AgentType`. The ACP peer reaches terminals and repositories through TUIC's MCP bridge. Its peer identity permits mail and child-parent routing, but does not turn the AI Chat conversation into a terminal or place it in tab routing, split panes or PTY agent-state detection.

### Browser page lifetime

Closing or reloading a browser page does not end its sessions. They remain live and
count toward the session limit until their terminal tab is closed. Browser startup
re-adopts surviving PTYs. The unload handler only saves metadata, so a saved agent's
resume offer cannot become an explicit tab close on another client.
