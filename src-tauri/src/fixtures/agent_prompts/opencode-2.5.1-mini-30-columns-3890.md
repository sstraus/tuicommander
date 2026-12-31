# OpenCode 2.5.1 mini capture: a text turn at 30 columns (story 3890-a070)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 30 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: a prompt, an answer with an `intent:` row, three lines of text and a
`suggest:` row, a draft that is not submitted, one Ctrl+C that empties the draft.

## Shape this capture proves

- The status row is `Build · m1 · Fake`, without `ctrl+p menu`, and `esc stop` replaces
  `esc interrupt`. Only the `┃` frame shows where the composer is.
- The placeholder of the empty composer takes two `┃` rows.
- The `intent:` row and the `suggest:` row wrap.

## Known wrong value in the replay golden

The golden holds the intent `Writing` without a title. The row wraps after `Writing` and goes
on at column 0, and the parser joins only an indented row. The wanted result is `Writing a
haiku about Rust` with the title `Haiku` (story 3912-ebc9).

A project path in full, if present, is replaced with a value of the same length. The other
bytes, the record boundaries and the times are not changed.

SHA-256: `7f5e1320720dd4adcdb233bea4a9df20d91872fa074e63ba2938c01484eb9e6e`

Tests: the replay oracle in `src/pty`.
