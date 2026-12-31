# Codex 0.180.0 native question in a narrow terminal (story 3893-a925)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 50 and by
38 columns, with `-c features.default_mode_request_user_input=true`. Nobody answered.

| File | Content |
|---|---|
| `codex-0.180.0-question-50-columns-3893.tcap` | Start, one prompt, the open question, the countdown, the automatic end after two minutes, idle |
| `codex-0.180.0-question-38-columns-3893.tcap` | The same at 38 columns; ends four seconds after the start of the countdown, with the question open |

## Shapes these captures prove

- The footer `tab to add notes | enter to submit answer | esc to interrupt` stands on two
  rows at 50 columns and on three rows at 38 columns.
- The question wraps to a second row below its counter.
- One minute after the question opens, Codex adds `· auto-resolves in …` to the counter row
  and cuts that text at the width of the terminal: `· auto-resolves in` at 50 columns,
  `· auto` at 38 columns. The question still takes an answer.
- After one more minute Codex closes the question itself and continues.

## Changes to the recorded bytes

- The user name and the directories of the project path are replaced with values of the
  same length, also inside the base64 hook payloads, so no column and no record moves.
- The end of both recordings is cut: at 148 seconds, and at 82 seconds.

## Not recorded

- A form with more than one question, or with the selected number before the footer, at
  these widths.

Test: `src/pty/codex_question_parity_tests.rs`.

SHA-256:

- `codex-0.180.0-question-50-columns-3893.tcap`: `60aacbf58747dddbc90463a3ed967aecba0056db2797108936e3fa1ac1e93103`
- `codex-0.180.0-question-38-columns-3893.tcap`: `96c907e1289e679fcfc67a9b3064b8af4de7026c15338c0f813094416f095e8a`
