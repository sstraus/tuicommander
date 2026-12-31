# OpenCode 2.5.1 mini capture: the `Reject permission` step (story 3897-57d6)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 80 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: one prompt, `Permission required`, Right twice, Enter on `Reject`, Enter on
`Reject permission`, empty composer. The command did not run.

## Shape this capture proves

- `  △ Reject permission`, then `Tell OpenCode what to do differently`, and an input field with
  the same words as its placeholder. From 80 columns the key hints `enter confirm  esc cancel`
  stand on the row of the field; at 64 columns they stand on their own row (seen, not committed).
- The first paint of the step shows `esc reject` for one record, then `esc cancel`.
- Not recorded: a typed reason.

The project path is replaced with a value of the same length. The other bytes, the record
boundaries and the times are not changed.

SHA-256: `3580fe13dafe419701909564f110e070658f42a49c82585b136d053cd400e9df`

Tests: `src/pty/opencode_capture_tests.rs`, `src/pty/dialog_answer_tests.rs`.
