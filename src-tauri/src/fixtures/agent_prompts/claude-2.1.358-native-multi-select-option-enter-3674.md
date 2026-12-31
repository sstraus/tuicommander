# Native multi-select option-enter capture — 2.1.358

Recorded from the real CLI on 2026-12-25 in a standard-library PTY.
Exact source: `~/Gits/.tmp/native-dialogs/3674/fix-r1/option-enter.tcap`.
SHA-256: `e22d06d934a8eb09efce72416d3a4fb3b36313b95514daff31900ef88ad935a8`.
Raw SHA-256: `674ac260282c327028215d6ee157690be9e84de0964f714be0a19942fc7a40d9`.

The recorder reuses the author recorder's output-only TUICCAP3 encoding,
original chunks, timestamps and 40×120 geometry. The companion raw, chunk,
metadata and rendered-screen files remain in that evidence directory.
Enter on option 1 checks Apple without closing the dialog. Four Down keys
then focus the unnumbered Submit row; its footer changes to enter to confirm.
Enter there submits Apple, recorded in `submitted.tcap` in the same directory.
The expected JSON is derived from the recorded screen, not parser output.
