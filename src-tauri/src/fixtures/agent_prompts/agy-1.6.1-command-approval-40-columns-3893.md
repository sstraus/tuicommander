# Antigravity 1.6.1 approval of a command at 40 columns (story 3893-a925)

Recorded 2026-12-28 on macOS with a PTY recorder that answers the support query of
OSC 7501 as TUIC does, 40 rows by 40 columns, with `agy --mode accept-edits` in a new
folder. Inputs: Enter on the folder trust, the prompt text, Enter. The
recording ends with the approval of `date -u` open.

## Shapes this capture proves

- The footer is cut at the width of the terminal: `↑/↓ Navigate · tab Amend`.
- A label that does not fit continues at column 0.
- The rows above the options are `Requesting permission for:` and the command.
- agy reports `OSC 7501 state=blocked:kind=permission` with the dialog.

## Changes to the recorded bytes

The user name and the mail address are replaced with text of the same length in 2
records. Record boundaries and times are not changed.

## Not recorded

- A question form at this width. In a separate recording agy showed `Waiting...` and
  `⚑ 1 needs you` after the grant, reported `state=working`, and drew no form.

Test: `src/pty/agy_capture_tests.rs`.

SHA-256: `5ddc190b69ff642fc95cad2749a57ccc2c4b785a57de5187e48a0dd1829c5c6d`
