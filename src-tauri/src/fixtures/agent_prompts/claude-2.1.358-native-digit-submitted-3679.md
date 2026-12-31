# Native single-digit submitted capture

Captured on 2026-12-25 from the real installed CLI 2.1.358 in an owned 40x120 PTY.
TUICCAP3 retains the original read chunks and monotonic timestamps.
SHA-256: `bbc4c778b7aac3ee26f6e6d9889df8d345334b3a37cea91d46eb4b366207f781`.

This is the GREEN counterpart to `claude-2.1.358-native-digit-draft-3679.tcap`.
The real HTTP write path sends only digit `2`, without Enter. The CLI confirms
South and returns to an empty composer. Write-side bookkeeping reports empty
tracked draft, no held choice, agent_error false, turn epoch 1 and one empty
UserInput event. The native driver reads its own PTY, derives the prompt with
the production parser, and measures the production HTTP bookkeeping. It does
not run the asynchronous reader or accumulator. Its recorded PID is reaped.

Evidence: `~/Gits/.tmp/native-dialogs/3679/fix-r1/green-report.json`,
`green-after.txt`, `green-cleanup.json`, `live_bookkeeping.rs` and
`provenance.json`. The later permission-ownership refinement leaves this
recorded native immediate-answer route unchanged; the final N2 regression
checks the same effects while preserving permission and old agent protocols.
No existing capture, trace or baseline is changed.
