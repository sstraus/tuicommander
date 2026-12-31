# Native multi-question digit capture

Captured on 2026-12-25 from the real installed CLI 2.1.358, 40 rows by 120 columns.
Original PTY output reads and monotonic timestamps are retained in TUICCAP3.
No output is synthesized and no existing capture is changed.

SHA-256: `bc75c7b880b98954c70a8ac8f1efe13c8aa21ccc699277391c57bb1246b3b5c9`.

The owned recorder requests two single-select questions in one form. It sends
only digit `2`, digit `3`, then digit `1`: South, Blue, Submit answers. No Enter
or cursor movement is sent. The Submit review displays South and Blue. After
submission the CLI explicitly confirms both those answers and returns to its
composer. The recorder stops and reaps only its own recorded process.

Stable snapshot output-record counts: `28, 29, 30, 52` (first
question, second question, Submit review, submitted result). The fixture test
asserts the independently rendered options and submitted answer text at those
boundaries. Input actions are recorded separately, not inserted into this
output-only capture.

Evidence and recorder provenance: `~/Gits/.tmp/native-dialogs/3679/fix-r1/`:
`record-multi.py`, `multi-digits.meta.json`, `multi-check.json`,
`provenance.json`, raw output, original base64 chunks and rendered snapshots.
The real CLI executable SHA-256 is
`82c0947e258f28cc8531d6d37fb367f06f2731c9bc06368a54038250c34b8d89`.
The production sender evaluated against each snapshot emits exactly the three
recorded digit bytes. Other agents' number-then-Enter and checkbox protocols are
not generalized from this single-select recording.
