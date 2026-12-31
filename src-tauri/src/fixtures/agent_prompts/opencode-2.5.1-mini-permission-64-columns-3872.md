# OpenCode 2.5.1 mini permission dialog below 80 columns (story 3872-991a)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 64 columns,
without the TUIC plugin, with a local test provider (`Fake`) and its model `m1`.

| File | Content |
|---|---|
| `opencode-2.5.1-mini-permission-64-columns-3872.tcap` | Start, one prompt, working, `Permission required` for a shell command, the typed reply `no` and its Enter, answer, empty composer |
| `opencode-2.5.1-mini-permission-widths-3872.json` | The rows of the open dialog at 64, 72, 76, 80, 84, 90 and 100 columns, from the same recording |

The reply `no` ran the command: its Enter confirmed the selected `Allow once`.

## Shapes these captures prove

- From 80 columns the options and the key hints share the last row.
- Below 80 columns the options stand on one row and `⇆ select  enter confirm  esc reject`
  on the next row, which is the last content.

## Changes to the recorded bytes

- The user name and the directories of the project path are replaced with values of the
  same length, so no column moves.
- Between the open dialog and the reply, the recording holds seven changes of the width and
  their repaints. They are cut from the `.tcap`, because a capture has one geometry; the
  last one was back at 64 columns with the same screen. The JSON file has the screen of
  each width, rebuilt from those repaints with a terminal emulator.

## Not recorded

- Less than 64 columns, or a dialog with a broken title or stacked labels.

Test: `src/pty/opencode_capture_tests.rs`.

SHA-256:

- `opencode-2.5.1-mini-permission-64-columns-3872.tcap`: `cb0b12525c63ca4fcdaca6cfd32c0d6866d9ebe7c47d819e66b8cbac3588142a`
- `opencode-2.5.1-mini-permission-widths-3872.json`: `41c0538c966e3a1123498c85482c0d6a7e98fb399e55759c7adddbdac411d473`
