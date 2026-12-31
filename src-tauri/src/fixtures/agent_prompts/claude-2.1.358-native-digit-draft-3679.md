# Native digit-answer draft-residue capture

Captured on 2026-12-25 from the real installed CLI 2.1.358, in an owned 40x120 PTY.
TUICCAP3 contains the original output chunks and monotonic read timestamps.
SHA-256: `fffef139d7c921918d73edf2384cec0608c8b6c33d71c5f7d2de7f822ccb106c`.

The temporary native driver renders the real prompt through the production grid
and native parser, installs that screen-derived payload in a test AppState, then
sends digit `2` through the actual HTTP `write_pty_input` path. The CLI confirms
South and returns to an empty composer. Before the fix, bookkeeping retains
tracked draft `2`, no UserInput event, an active choice, agent_error true and turn
epoch 0. The draft gate remains blocked. After the fix the same real write has
an empty tracked draft, one empty UserInput, no active choice, agent_error false
and turn epoch 1. The input digit is logged separately from this output capture.

The driver measures write-side bookkeeping, not the asynchronous reader or
accumulator. In the application the reader clears the choice when it disappears;
it does not clear this agent's tracked draft. The N2 seam regression derives its
question from this real failure capture and asserts submission effects.

Evidence and executable/recorder SHA-256 provenance:
`~/Gits/.tmp/native-dialogs/3679/fix-r1/` (`red-report.json`, `red-after.txt`,
`red-cleanup.json`, `green-report.json`, `live_bookkeeping.rs`, `provenance.json`).
The owned recorded child is stopped and reaped. No desktop instance or daily
session is used. No existing capture, trace or baseline is changed.
