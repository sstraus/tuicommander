# Command approval answered with a digit, 3766-4847

Recorded on 2026-12-26 from the installed Claude Code 2.1.358 in a private Python
standard-library PTY, 40 rows by 120 columns. No TUICommander instance took part.
The prompt asked for one `touch approved.txt` in an empty work directory.
TUICCAP3 keeps the original read chunks, input bytes and monotonic timestamps.
SHA-256: `44bb4e7a6633997205c1b01f91e64290786a040f01d9dd7dffd35c6f380a6864`.

The approval was answered with the single byte `1`, without Enter. The CLI ran the
command, printed `DONE` and returned to an empty composer: the digit answers the
dialog and never reaches the composer. The recorder then ended its own process.

`recorded_dialog_digits_leave_no_composer_draft` replays output and input through
the production reader and input bookkeeping. Recorder: `~/Gits/.tmp/3766/capture/`.
