# OpenCode 2.5.1 mini captures (story 3872-991a)

Recorded 2026-12-28 on macOS through the `/diagnostics/capture` tap, 24 rows by 80 columns,
with a local test provider (`Fake`) and its model `m1`. No TUIC plugin was active in the
first file; the spawned child of the second file sent no state report.

| File | Recorded sequence |
|---|---|
| `opencode-2.5.1-mini-permission-3872.tcap` | `opencode mini` typed in a shell, model loading, empty composer, one prompt, working, `Permission required` for a shell command, Enter on `Allow once` after 66 seconds, working, answer, empty composer |
| `opencode-2.5.1-mini-spawn-3872.tcap` | Managed spawn, model loading, empty composer; the queued first prompt was never typed |

## Changes to the recorded bytes

- The user name, the host name and one directory of the project path are replaced with
  values of the same length, so no column moves.
- The first file starts at the `OSC 133;C` of the `opencode` command. The shell part before
  it is replaced with 18 line feeds, which put the cursor on its recorded row 19.
- The OpenCode bytes, their record boundaries and their times are not changed otherwise.

## Shapes these captures prove

- Status row at column 0: `<agent> · <model> · <provider> · ctrl+p menu`. While the model
  loads it reads `Default · Default model · ctrl+p menu`, then `Build · Default model · ctrl+p menu`.
- A running turn puts a glyph and `esc interrupt` first in that row.
- Composer: `┃` at column 0, one blank row above the status row. A draft stands after `┃`.
- Permission dialog: `  △ Permission required`, the request with a scroll bar `█` at the right,
  and the options in one row: `Allow once   Always allow   Reject     ⇆ select  enter confirm  esc reject`.
  After Enter the hints of that row become `Waiting for permission event…`.

## Not recorded

- Another terminal width, a session without a configured model, the left and right keys,
  `Reject`, the question tool, and a menu above the composer.

Tests: `src/pty/opencode_capture_tests.rs`.

SHA-256:

- `opencode-2.5.1-mini-permission-3872.tcap`: `62ce737957b0ef8e56286f9823ef60df9c2097fe6ba4983bebc427cf1a6415ad`
