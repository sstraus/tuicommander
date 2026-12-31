# OpenCode 2.5.1 mini capture: words of a dialog in the answer at 30 columns (story 3907-4693)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 30 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: a prompt, an answer that names the options and the key of a permission
dialog, a second prompt that asks for a shell command, `Permission required`, Right, Enter on
`Always allow`, Escape back, Right, Enter on `Reject`, a typed reason, Enter, an answer, the
empty composer. The command did not run.

## Shapes this capture proves

- The status row is `Build · m1 · Fake`, and `esc stop · Build · m1 · Fake` during a turn.
- The answer keeps `△ Allow once, Always allow or Reject.` on the screen above the empty
  composer.
- No step of the dialog has a `┃` row. The options stand on two rows with `pgup/pgdn scroll`
  below them; the reject step ends with `enter reject  esc back`.

## Seen at other widths, not committed

| Status row | Shown from |
|---|---|
| `Build · m1 · Fake · ctrl+p menu` | 31 columns, not at 30 |
| `Build · Claude Opus 5.6 · Fake · ctrl+p menu` | 44 columns, not at 40 |
| `Default · Default model · ctrl+p menu` | 38 columns, not at 34 |
| `Default · Default…` | 20 columns, cut |

So OpenCode leaves the menu hint out only where the whole row does not fit.

The recording holds no user name and no full path. No byte is changed.

SHA-256: `07bb0db6e2915c2a31cd2651dc863f036d88a50e358d4e3c116f6553f2eeb5e5`

Tests: `src/pty/opencode_capture_tests.rs`, `src/pty/tests/agent_turns.rs`, the replay oracle in `src/pty`.
