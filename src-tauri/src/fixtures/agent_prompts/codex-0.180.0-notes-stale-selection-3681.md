# Codex 0.180.0 notes opened from a stale selection (story 3681-34e9)

Recorded 2026-12-28 on macOS with a PTY recorder, 40 rows by 120 columns, with a new Codex home,
a local test provider and `/plan`. The question has three options and `None of the above`.

## Shapes this capture proves

- A Down key moves the selection from option 1 to option 2.
- Then the keys that a client sends for a tap on `None of the above`, counted from the
  stored option 1: three Downs and Tab in one write. The list wraps, and the notes open on
  option 1.
- The typed note and Enter answer `North` with the note, not `None of the above`.

## Changes to the recorded bytes

The user name is replaced with text of the same length. Record boundaries and times are not
changed.

Test: `src/pty/dialog_answer_tests.rs`.

SHA-256: `85672a11db7454fd9187ea952bb097caa1608f6ad83a33b58a9ee3593beccb5d`
