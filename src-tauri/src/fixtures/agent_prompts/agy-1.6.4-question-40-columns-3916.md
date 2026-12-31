# Antigravity 1.6.4 question form at 40 columns (story 3916-d826)

Recorded 2026-12-28 on macOS with a PTY recorder that answers the support query of
OSC 7501 as TUIC does, 40 rows by 40 columns, with `agy --mode accept-edits` in a folder
that agy already trusts. Inputs: the prompt text, Enter, Enter on `Yes, grant permission`,
Down, Enter.

## Shapes this capture proves

- After the grant agy draws the question form and reports
  `OSC 7501 state=blocked:kind=question`. agy 1.6.1 reported `state=working` and drew no form.
- The title `Question 1/1: ...` and a label that does not fit continue at column 0. A blank
  row stands between the title and the options.
- Down moves the selection. Enter answers, and the form leaves the screen.

## Changes to the recorded bytes

The mail address is replaced with text of the same length in 4 records. Record boundaries
and times are not changed.

## Not recorded

- More than one question in one form.

Test: `src/pty/agy_capture_tests.rs`.

SHA-256: `c405fa096d181205444662e3dbb86348441a33d8485bf76dc4900e6bd45f4f3d`
