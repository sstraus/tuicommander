# Codex 0.180.0: a footer of four rows in the alternate screen, 3869-8477

Captured on 2026-12-28 from a live Codex 0.180.0 on macOS through the `/diagnostics/capture`
tap, 40 rows by 80 columns, in the alternate screen, in a folder with a 73-character name.

| Time | Screen |
|---|---|
| 245.0 s | Codex starts: composer above one footer row |
| 254.8 s | `OSC 7501 state=idle:app=codex`, then the status line wraps: four footer rows |
| 261.3 s | The panel **Your 2026 Codex Recap** opens above the composer |
| 279.5 s | Input Escape; the panel closes, the footer keeps its four rows |

## Changes to the recorded bytes

- The file starts at the `OSC 133;C` of the `codex` command. The shell part before it is cut.
- The first directories of the project path are replaced with text of the same length, so no
  column moves. The record boundaries and times are not changed otherwise.

## Measured on the same day, not in this file

- With `--no-alt-screen` Codex cuts the status line with `…`: two footer rows in 14 of 14 starts.
- In the alternate screen it wraps the line to at most three rows, plus the hint row: up to
  four footer rows at 60 to 120 columns.
- With the panel open, text plus Enter was submitted whole in 4 of 4 tries, and the panel
  closed at the Enter. TUICommander therefore does not hold a prompt for this panel.

Test: `pty/core_tests.rs`.

SHA-256: `4e5d0dafa24427a64f099565bd63d5c6de6b32a064cf4b6cd8dcdb5c632194cb`.
