# ego 0.5.9 permission of a child agent at 40 columns (story 3893-a925)

Recorded 2026-12-28 on macOS with a PTY recorder, 30 rows by 40 columns, with
`ego --mode default`, a new ego home and a local test provider that asks for one child
agent and one command. The child has the name `writer of the parser tests`. The recording ends with the permission open. Nobody
answered.

## Shapes this capture proves

- The title wraps between the name of the child and `Allow`.
- ego leaves the command out of the title (`Allow run ?`). Only the `[a]` rule shows it.

## Changes to the recorded bytes

None. The recording has no user name and no private path.

## Not recorded

- The answer to the permission, and two child agents that ask at the same time.

Test: `src/pty/ego_question_parity_tests.rs`.

SHA-256: `cf13f887d55d5f21e366152b3f6f84729075f5349668e2790b852701dfc76e28`
