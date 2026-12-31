# ego 0.5.9 answer above option 9 from a stale selection (story 3681-34e9)

Recorded 2026-12-28 on macOS with a PTY recorder, 40 rows by 100 columns, with a new ego home and
a local test provider that asks one question with twelve options.

## Shapes this capture proves

- A Down key moves the selection from option 1 to option 2.
- Then the keys that a client sends for a tap on option 10, counted from the stored option
  1: nine Downs and Enter in one write. The provider got the answer of option 11.

## Changes to the recorded bytes

None. The recording has no user name and no private path.

Test: `src/pty/dialog_answer_tests.rs`.

SHA-256: `fd73edcf8a74f661e92b5b5868aaa4f27afca974fdc2eebf8d6cb1ef9d927f05`
