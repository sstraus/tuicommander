# Multiline Bash permission, Claude 2.1.358

## Source

Real PTY capture from the isolated `agent-test-live-c` incident on 2026-12-26.
Session: `f075e0ff-7ca9-4399-ab23-71a73a2be9dd`.
The original is `captures/f075e0ff-7ca9-4399-ab23-71a73a2be9dd.tcap` under that instance.
Its path is recorded in incident log 207. The coordinator also preserved the same
SHA-256 snapshot in `~/Gits/.tmp/live-c/native-captures/`. The rendered JSON is not
a raw capture.

The fixture is the original TCAP header and records 0 through 338, inclusive.
No bytes, timestamps, directions or chunk boundaries were changed. Later records
include cancellation and other requests and are not part of this fixture.

- Original snapshot SHA-256: `6a582bb4e38eda0c5b284a16b2184489a414c6ca73f94b588edecc0a9923b9d8`.
- Fixture SHA-256: `2894f315b08f206a79bdfe96f9c966d5622b3cba895973daf791168672a4def3`.
- Original geometry: 24 rows, 80 columns.
- Incident log 250 records a resize to 37 rows, 132 columns before record 334.
  TCAP does not record resize events. Both replays apply that logged geometry
  before the complete redraw in records 334 through 338. Earlier geometry is
  not needed to recover that complete screen.
- Record 307: UserPromptSubmit.
- Record 323: Bash PreToolUse, including the complete multiline command.
- Record 331: matching Bash PermissionRequest.

## Boundary

The permission ends with `tab to amend · esc to cancel`, followed by a horizontal
rule labelled `main-typed-locket`. The command box and all four options remain
above that footer. Derived negative checks append a composer, custom status or
ordinary output below the frame, or remove its footer; these are not claimed as
additional real captures.

Command display must still come from the owned hook receipts, never from the
boxed screen text. The PTY replay checks the command, including all line breaks.

## Reproduction and history

Before the fix, the complete recorded screen returns no choice prompt. Removing
only the closing rule makes the same screen return its four options and cancel
and amend controls. This keeps the boxed command, dashed rules, option 3 middle
dot, footer order and screen height in the control case.

The shared native reader rejected every nonblank row below its footer from its
introduction in `6b4a07cf0c` (2026-12-24). The generic choice parser also stopped
at the bottom rule. That bottom-up scan has not supported this closing rule
since `b1b77d2eef` (2026-04-15). A historical harness-specific path skipped a
separator only after recognizing a footer, not a rule below that footer.
This layout was unsupported; the command-readout change did not introduce it.
