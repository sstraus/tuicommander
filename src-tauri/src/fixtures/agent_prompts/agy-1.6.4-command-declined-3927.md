# Antigravity 1.6.4 declined command (story 3927-8854)

Recorded 2026-12-28 on macOS with a PTY recorder that answers the support query of
OSC 7501 as TUIC does, 40 rows by 100 columns, with `agy --mode accept-edits` in a folder
that agy already trusts. Inputs: the prompt text, Enter, `4` on `No, cancel`.

## Shapes this capture proves

- After the refusal the rows `⎿  User declined the tool call` and `⎿  Interrupted · ...`
  stand directly above the rule of the composer, with a blank row between them.
- The command did not run: `made.txt` was not created.

## Changes to the recorded bytes

The mail address is replaced with text of the same length in 1 record. Record boundaries
and times are not changed.

Test: `src/mcp_http/session.rs`, `captured_tool_results_above_the_composer_stay_on_the_phone`.

SHA-256: `03f529ae00c0e3fa157ec9ea4a6402ef13fc8874000e5ec3121d7910b9579e5f`
