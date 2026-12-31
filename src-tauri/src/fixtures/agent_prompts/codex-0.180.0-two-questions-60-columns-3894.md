# Codex 0.180.0 form with two questions, 60 columns (story 3894-7e7d)

Captured 2026-12-28 on macOS in a PTY of 40 rows by 60 columns, with an empty Codex home and
`default_mode_request_user_input = true`. A local test server gave the model answer, so the
text of the questions is from the test and the screens are from the real Codex program.

| Time | Key |
|---|---|
| 3.32 s | Right: the second question |
| 5.33 s | `2`: `Blue`. The first question is still open, so Codex asks `Submit with unanswered questions?` |
| 7.34 s | `2`: only selects `Go back` |
| 9.35 s | Enter: the first question again |
| 11.35 s | `1`: `Small`. The second question again, now with the bare counter `Question 2/2` |

No key closes the form. The capture ends while Codex still waits.

## Shapes this capture proves

- The footer adds `←/→ to navigate questions`. On the last question Enter reads
  `enter to submit all`. At 60 columns the footer uses two rows.
- A digit answers a question and goes to the next one.
- In `Submit with unanswered questions?` a digit only selects. Enter confirms.
- Without an unanswered question the counter has no `(N unanswered)`.

## Changes to the recorded bytes

The user name in the project path is replaced with a value of the same length, so no column
and no record moves. Nothing else is changed.

Test: `src/pty/codex_question_parity_tests.rs`.

SHA-256: `3ec4871ad2298a59479070726d4cbf256bd2321edca1531235b0a8b44ad8eaad`
