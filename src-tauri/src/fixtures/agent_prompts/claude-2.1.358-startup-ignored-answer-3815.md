# Claude 2.1.358 startup dialogs that ignored an answer, 3815-7957

Recorded on 2026-12-28 with Claude Code 2.1.358 on macOS by the capture tap of a
TUICommander build of commit aead4124fd, in a managed child of 24 rows and 80
columns. The TUICCAP3 capture keeps the original read chunks. It is an
unchanged copy. The scratch repository was `~/Gits/.tmp/night-1228/scratch/imports2`;
its `CLAUDE.md` imports a file of a sibling folder. No prompt was submitted.

The input records are the keys of the tester. TUICommander did not record its own
keys; they show in the output:

1. 93.090 s: the trust dialog is painted with `No, exit` selected.
2. 93.091 s: the selection moves to `Yes` after the Down of TUICommander.
3. 93.242 s: Claude moves the selection back to `No, exit`. The Enter had no effect.
4. 94.384 s and 94.687 s: the tester types Down and Enter, and the dialog closes.
5. 94.772 s: the imports dialog is painted. TUICommander typed Enter at once. It had
   no effect: this is the last record, and the dialog stayed open.

A control in an owned PTY on the same day gave the limit. Enter on the imports dialog
was ignored at 0, 50, 100 and 200 ms after the paint and closed the dialog at 300,
500, 700 and 1000 ms. Down at 100 ms and Enter at 150 ms on the trust dialog ended
Claude twice, because the selection had moved back to `No, exit`.

SHA-256: `537e347aaab78968aaedb49883d5ff65c326cf3e7ed87e89ad4f0f49b4ca210b`.
