# Antigravity 1.6.1 folder trust answered from a stale selection (story 3681-34e9)

Recorded 2026-12-28 on macOS with a PTY recorder, 40 rows by 100 columns, with
`agy --mode accept-edits` in a new folder.

## Shapes this capture proves

- A Down key moves the selection from `Yes, I trust this folder` to `No, exit`.
- Then the keys that the old client sent for a tap on `No, exit`, counted from the stored
  first option: Down and Enter in one write. The list wraps, and agy trusted the folder.

## Proven in separate recordings, not committed

- The digits 1 and 2 do nothing in this dialog (SHA-256
  `7c2f9e635d9d302f01b6d3554d110f5104ccd6bcd4dd554d5ca2336d2704a177` and
  `2d4cb940b2a6779fc6045df0e83c80a52e098e943d3f8f21a426388dc6494f17`).
- Enter on the selected `No, exit` closes agy
  (`98a6346fa93e4ff12c00af9deb6f33d43e17d24fcc3358e2fddade436d98b9aa`).

## Changes to the recorded bytes

The user name and the mail address are replaced with text of the same length. Record
boundaries and times are not changed.

Test: `src/pty/dialog_answer_tests.rs`.

SHA-256: `cf58152314bacf9a0abab3ab18621c779c4b720258ab51202bbd150f75c5fc13`
