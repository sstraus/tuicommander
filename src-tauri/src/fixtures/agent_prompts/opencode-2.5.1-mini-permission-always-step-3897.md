# OpenCode 2.5.1 mini capture: the `Always allow` step (story 3897-57d6)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 80 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: one prompt, `Permission required`, Right, Enter on `Always allow`, Escape. The
request is open again at the end. The command did not run.

## Shape this capture proves

- `  △ Always allow`, the patterns, and the row
  `Confirm   Cancel                       ⇆ select  enter confirm  esc cancel`.
- Escape goes back to `Permission required`.
- Not recorded: `Confirm`.

The project path is replaced with a value of the same length. The other bytes, the record
boundaries and the times are not changed.

SHA-256: `67f303334c366fb1e9a95f348bf87e542ad94c9a181f37a3a987c85e727b5f29`

Tests: `src/pty/opencode_capture_tests.rs`, `src/pty/dialog_answer_tests.rs`.
