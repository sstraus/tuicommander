# Claude 2.1.358 turn end with a background subagent, 3814-5cfb

Recorded on 2026-12-27 with Claude Code 2.1.358 (Haiku 5.5) on macOS, in a PTY of 40
rows and 120 columns that a small recorder owned. No TUICommander instance took part.
The TUICCAP3 capture keeps the original read chunks. The CLI ran with its normal login,
without user or project settings, without MCP servers, and with one hook per event that
saved the native payload.

The prompt asked for one background subagent that writes a long text without tools, and
for an immediate end of the turn.

| Time | Event |
|---|---|
| 0.5 s | `UserPromptSubmit` |
| 3.4 s | `PreToolUse` and `PostToolUse` of `Agent`, `SubagentStart` |
| 3.9 s | `Stop` with `background_tasks: [{type: "subagent", status: "running"}]` |
| 3.9 to 44.6 s | no hook of the main agent or of the subagent; the only child process of the CLI is `caffeinate` |
| 44.7 s | `SubagentStop` |
| 44.8 s | `UserPromptSubmit` with the result of the subagent |
| 45.8 s | `Stop` with `background_tasks: []` |

So only the `Stop` payload shows the open work. The four receipts of the main agent
are in `../claude_hooks_3814/background-subagent.json`. The user name in their paths was
replaced by a name of the same length, the unused `scratchpad_dir` field was removed and
the second prompt text was cut to 60 characters.

Not recorded: other types in `background_tasks`, and a `Stop` with entries in
`session_crons`. TUIC does not read them.

Tests: `pty/claude_turn_end_tests.rs`.

SHA-256: `04e6db748ba01589da0980a262d777b988fadbb20820258e6e9c0ed7585ae6d9`.
