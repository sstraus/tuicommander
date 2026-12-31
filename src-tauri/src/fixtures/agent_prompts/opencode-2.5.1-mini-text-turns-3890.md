# OpenCode 2.5.1 mini capture: two text turns and a draft (story 3890-a070)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 80 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: a prompt whose answer has an `intent:` row, three lines of text and a
`suggest:` row; a second prompt with an answer in two parts; a draft of two rows that is
not submitted.

## Shape this capture proves

- The submitted prompt stays on the screen as `› write a haiku`, and the answer stands below it.
- The composer is one `┃` row per draft row. The status row stands two rows below it.
- The second prompt scrolls the `suggest:` row of the first turn up, so the row is painted again.

The project path is replaced with a value of the same length. The other bytes, the record
boundaries and the times are not changed.

SHA-256: `140364a59af4ea6ea93bc52c3647b49c36947537e06a760d63dd32aac81c7449`

Tests: the replay oracle in `src/pty`.
