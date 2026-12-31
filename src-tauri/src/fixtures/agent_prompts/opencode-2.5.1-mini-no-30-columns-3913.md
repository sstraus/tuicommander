# OpenCode 2.5.1 mini capture: a permission request rejected with Escape and Enter (story 3913-8847)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 30 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: one prompt, `Permission required`, Escape, `Reject permission` with an empty
field, Enter 0.4 s later, `Step interrupted`, the empty composer.

## Shape this capture proves

- Escape on the request rejects nothing: it opens the reject step.
- Enter in that step with an empty field ends the request as rejected.

Seen, not committed: the same at 80 columns, and at both widths with Enter 0.03 to 0.09 s after
Escape. Escape in the reject step goes back to the request, where Enter would confirm the
selected option.

The recording holds no user name and no full path. No byte is changed.

SHA-256: `cdf01f1ccd08def4e7127f0916149646e97cdba85dfbc1e5d586e7885a7f1621`

Test: `src/pty/dialog_answer_tests.rs`, the replay oracle in `src/pty`.
