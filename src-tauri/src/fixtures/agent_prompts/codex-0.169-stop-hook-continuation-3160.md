# Codex 0.169.0 Stop hook that blocks and continues the turn (story 3160-8006)

Recorded 2026-11-23 with `scripts/agent_capture/run.py record` and
`scripts/agent_capture/codex-stop-continue.json`: an isolated debug `tuic-remote`
daemon built from `fix/3159-agent-state-single-path` (44bbe77de8), the
`/diagnostics/capture` tap, 41 rows by 128 columns, the normal authenticated HOME.
The user Codex hooks were active, including the TUIC-managed `Stop` hook that
writes `OSC 7770;state=idle`. The throwaway project added one Stop hook that
sleeps 8 s, then returns `{"decision":"block",...}` once.

Private paths were replaced before commit: the footer path `~/Gits/.tmp/tc3159-1`
became `~/work/proj/tc3159-1` (same length), and the home directory in the
base64 `codex-session` payloads became `/home/user` (payloads re-encoded,
record lengths rewritten). No other byte changed.

SHA-256: `006cfe1676f964bc4cb3a0a42eaf8328d548483070c94d6402e8fda9f4faf720`.

## Timeline (capture seconds)

| t | Event |
|---|---|
| 30.13 | prompt submitted |
| 32.63 | `codex-session` + `state=busy` (SessionStart) |
| 36.69 | `codex-session` + `state=prompt` (UserPromptSubmit) |
| 41.49 | answer `READY`, ready composer painted |
| 41.70 | `state=idle` (Stop hook round 1) |
| 41.98 | `Working (10s • esc to interrupt) · Running hooks` |
| 43.00 | second `state=idle`, while the blocking hook still sleeps |
| 49.71 | `Blocked by hook` with the reason; the turn continues |
| 53.49 | continued answer `READY` |
| 53.59 | `state=idle` (Stop hook round 2) |
| 53.88 | `Working (21s ...) · Running hooks` |
| 54.26 | ready composer, `state=idle` |

## Shapes this capture proves

- The Stop idle frame arrives about 0.3 s BEFORE the `Running hooks` footer:
  at the idle instant the screen shows the ready composer.
- A second identical idle frame arrives about 1.3 s later while another Stop
  hook still runs, so no hook frame marks the end of the Stop phase.
- The continuation sends no `state=prompt` frame and no tool frame.

`codex_stop_hook_tests.rs` replays it: no idle and no parent `state_change`
while the Stop phase runs, then one confirmed idle.

## Not recorded

- A model tool call inside the continuation: with three different reasons the
  model only repeated its answer.
