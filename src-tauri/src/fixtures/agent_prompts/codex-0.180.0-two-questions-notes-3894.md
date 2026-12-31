# Codex 0.180.0 form with two questions, 60 columns (story 3894-7e7d)

Captured 2026-12-28 on macOS in a PTY of 40 rows by 60 columns, with an empty Codex home and
`default_mode_request_user_input = true`. A local test server gave the model answer, so the
text of the questions is from the test and the screens are from the real Codex program.

| Time | Key |
|---|---|
| 3.41 s | Right: the second question |
| 5.42 s | Tab: its notes open |

No key closes the form. The capture ends while Codex still waits.

## Shapes this capture proves

- Open notes on the last question end with `tab or esc to clear notes | enter to submit all`.

## Changes to the recorded bytes

The user name in the project path is replaced with a value of the same length, so no column
and no record moves. Nothing else is changed.

Test: `src/pty/codex_question_parity_tests.rs`.

SHA-256: `2be21436144f63cfe1ed4450910e9af66e3481d2ecea501e674388ec7aa21d5d`
