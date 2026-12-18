# Agent Session Management

## Backend-owned Bot sessions (2.1.6)

Bots are separate from the PTY discovery rules below. One active Orchestrator and
one active Architect may exist. Their main sessions use the ego ACP harness and
are owned by `bots/runtime.rs`, not a terminal tab or an open conversation view.
The persisted launch snapshot retains workspace, executable, arguments,
environment, model and engagement-contract content/version. Startup resumes that
binding; the maintenance loop retries disconnected sessions every 30 seconds.
A changed override does not rewrite a retained session's snapshot.

Pause refuses new work, including inbox wakes and automatic rotation, with a
bot-attributed Needs-you reason. Stop-children includes contracted descendants
even after an intermediate parent exits, without stopping the main bot. Confirmed
delete drains committed events, stops connections and retains history for 30 days.

Rotation waits for idle and carries at most 24,000 UTF-8 bytes of recent retained
conversation text, excluding tool output. The binding chain and dated divider
stitch readable history without reopening or rewriting harness transcripts.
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

Windows discovery ignores `conhost.exe` and `OpenConsole.exe` before it follows a single child from the shell. A saved console host command from an older version cannot resume an agent. Start the agent again to record its command. On Windows, restore adds `&` before a quoted executable for PowerShell and pwsh only. The stored command does not include that shell operator.

### Automatic delivery to managed Codex terminals

The terminal is not an automatic delivery transport. Normal mail and lifecycle events stay in the inbox if an active reader does not take them. Urgent mail falls back to the same inbox, without sending Escape or typing the message. An `inbox_only` reply reports storage, not turn acceptance. Compose labels background completions as held for Codex. They remain readable and cancellable, but cannot drain or be steered after an idle transition or a foreground agent change in the same PTY. Deliberate holds do not trigger the overdue-wake probe. The runner receipt retains the original completion independently of the live session. Held entries do not block explicit submits.

<!-- DEFERRED (2026-12-01) — deliver through an exact app-server/thread/generation binding only after verifying ownership and distinguishing queue acceptance from turn acceptance. -->


TUIC tracks each agent's session ID for resume-after-restart. Two strategies coexist:

**Discovery-based (Claude, agy, Codex, Grok).** TUIC does NOT inject `--session-id` at launch — the agent creates its own ID. TUIC discovers the active session and re-checks it on every idle↔busy transition and every 30s poll, so an agent that starts a replacement session is picked up. Resume uses `agentSessionId` (disk-discovered), not `tuicSession`.

Discovery has two tiers, and the difference is not cosmetic:

| Tier | Agents | Source |
|---|---|---|
| **Exact** | Claude, grok | the agent's own pid→session registry: `$CLAUDE_CONFIG_DIR/sessions/<pid>.json`, `~/.grok/active_sessions.json`. `get_session_leaf_pid` returns the agent's pid (verified: it stays the agent even while a tool subprocess runs) |
| **Heuristic** | agy, Codex, and any Claude/grok too old to publish a registry | newest unclaimed session file under the project dir |

**The heuristic is not a binding, and no amount of tuning makes it one.** N agent tabs in one folder all scan the same directory, so whichever tab polls first takes the newest file regardless of whose it is; the rest take another tab's session or nothing. `claimed_ids` only stops two tabs holding the *same* id — it cannot tell whose is whose. That is issue #119: measured on a live instance, 3 of 6 Claude tabs held no id and one held a different tab's, so every tab resumed with `claude --continue` into the same conversation.

**Finding the id is only half of a resume — the other half is which store holds it.** A shell alias is expanded before `exec`, so a run config that reads `c2` with an empty `env` is not what runs: the process is `claude --dangerously-skip-permissions` under `CLAUDE_CONFIG_DIR=~/.claude-private`, and TUIC never sees the assignment. While the agent lives, discovery reads argv and env off the process and rebuilds the real command into `agentLaunchCommand`; at restore time the pid is gone and that string is the only record left. Do not re-derive the config dir from the run config: `c` and `c2` differ *only* in an env var neither one declares, so the default config verifies an id in `~/.claude` and then sends `--resume` to a binary that reads `~/.claude-private` — Claude answers `No conversation found with session ID`, and the transcript is sitting untouched in the other directory.

So when you add a discovery-based agent, look for a pid registry *first*. Codex 0.153 has none — `session_index.jsonl` carries only id/name/updated_at, the rollout `session_meta` has no pid, and there is no `--session-id` flag — so it stays heuristic on purpose, cwd-scoped by the rollout's recorded `cwd`. agy is worse and knowingly so: its conversation files (`~/.gemini/antigravity-cli/conversations/<uuid>.db`) carry no readable cwd or pid, so it is not even cwd-scoped (see the `DEFERRED` note on `discover_agy_session`; the hook payload's `conversationId` is the exact path). Resume is `agy --conversation <id>`. Do not close either gap by guessing a path-hashing scheme — verify against a real install.

**Forced injection (Goose).** Shell wrapper injects `--name $TUIC_SESSION` into `goose session/run` commands. The TUIC tab UUID IS the goose session name. Discovery returns `None` (SQLite storage, no filesystem scan). Resume uses `tuicSession`.

**No session tracking (Amp, Cursor, Droid, OpenCode, pi).** Either no local session files, cloud-only, or no UUID-based resume. `TUIC_SESSION` env var is available but unused.

When adding a new agent: choose discovery-based if the agent writes session files to disk (add `sessionDiscovery` to `agents.ts` and a Rust `discover_*_session` to `agent_session.rs`). Choose forced injection only when discovery is impossible (e.g., SQLite-only storage).

All of the above describes the **PTY** transport. The AI Chat `ego` uses ACP and is not an `AgentType`. Read SPEC.md → "PTY versus ACP routing" before wiring either transport: a session has exactly one transport, with no fallback.

`ego` has three distinct faces: standalone CLI outside TUIC; AI Chat over ACP as an orchestration peer with a host-issued, durable `TUIC_SESSION` but **no** tab, PTY or terminal parser; and a separately launched terminal CLI over PTY, which may have an `AgentType`. The ACP peer reaches terminals and repositories through TUIC's MCP bridge. Its peer identity permits mail and child-parent routing, but does not turn the AI Chat conversation into a terminal or place it in tab routing, split panes or PTY agent-state detection.
