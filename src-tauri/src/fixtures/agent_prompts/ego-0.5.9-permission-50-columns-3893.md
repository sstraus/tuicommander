# ego 0.5.9 permission with a Risk text on two rows (story 3893-a925)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 50 columns,
with `ego --mode default`. The recording starts during the turn and ends with the
permission for `sh -c 'touch nar-50.txt'` open. Nobody answered.

## Shapes this capture proves

- `Risk: unknown - runs a program, runs code from its arguments` wraps, so `[y]` does not
  start on the row below `Risk:`. The width alone is not the cause: at 40 columns a command
  with a short Risk text keeps `[y]` on that row.
- `[k] keep blocked` stands between `[n]` and `[e]`.

## Changes to the recorded bytes

None. The recording has no user name and no path.

## Not recorded

- The keys `[g]`, or a notice between `Risk:` and `[y]`.

Test: `src/pty/ego_question_parity_tests.rs`.

SHA-256: `44fd32d56ef0dee6a8fd73f621324a2b0d55c29677db2589714fe3fecee6ac6a`
