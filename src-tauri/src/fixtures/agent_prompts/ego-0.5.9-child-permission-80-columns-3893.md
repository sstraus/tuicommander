# ego 0.5.9 permission of a child agent at 80 columns (story 3893-a925)

Recorded 2026-12-28 on macOS with a PTY recorder, 30 rows by 80 columns, with
`ego --mode default`, a new ego home and a local test provider that asks for one child
agent and one command. The child has the name `tests-writer`. The recording ends with the permission open. Nobody
answered.

## Shapes this capture proves

- The title is one row: `Child tests-writer: Allow run touch out.txt?`.

## Changes to the recorded bytes

None. The recording has no user name and no private path.

## Not recorded

- The answer to the permission, and two child agents that ask at the same time.

Test: `src/pty/ego_question_parity_tests.rs`.

SHA-256: `90eadd4b53fb315089529c8d737378ff7d417fc21b29540205b0813ddf727b6b`
