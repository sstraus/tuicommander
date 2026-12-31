# Codex 0.180.0 question with open notes (story 3897-57d6)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 104 columns,
with `-c features.default_mode_request_user_input=true`. The question was answered with a note.

| Time | Content |
|---|---|
| 12.04 s | The question opens with its options |
| 38.69 s | Down, Down, Tab: the notes of `None of the above` open |
| 42.59 s | The text `medium please` goes into the notes |
| 44.05 s | Enter sends the answer, and the turn continues |

## Shapes this capture proves

- Open notes add the row `› Add notes`, or `›` and the typed text, below the options.
- The footer changes to `tab or esc to clear notes | enter to submit answer`.
- The counter, the title and the options stay on the screen.

## Not recorded

- Open notes in a form with more than one question, or in a narrower terminal.

## Changes to the recorded bytes

The user name, the host name and the directories of the project path are replaced with
values of the same length, also inside the base64 hook payloads, so no column and no record
moves. Nothing else is changed.

Test: `src/pty/codex_question_parity_tests.rs`.

SHA-256: `db03afb143d80e6c06f05264ef8175ddded3713e7476f130128a2a04e5bc44a5`
