# ego 0.5.9 checkbox above option 9 from a stale selection (story 3681-34e9)

Recorded 2026-12-28 on macOS with a PTY recorder, 40 rows by 100 columns, with a new ego home and
a local test provider that asks one question with twelve options.

## Shapes this capture proves

- A Down key moves the selection from option 1 to option 2.
- Then the keys that a client sends for a tap on option 10, counted from the stored option
  1: nine Downs and Space in one write. ego checked option 11, and after Enter the provider
  got the answer of option 11.

## Changes to the recorded bytes

None. The recording has no user name and no private path.

Test: `src/pty/dialog_answer_tests.rs`.

SHA-256: `d0dbc129f74120dd8892d0b9480a1f6060e2e9eae5b377b50d63b75af8cab8f6`
