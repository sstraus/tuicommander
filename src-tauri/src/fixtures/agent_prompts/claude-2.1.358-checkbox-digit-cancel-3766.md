# Checkbox digit followed by Escape, 3766-4847

Recorded on 2026-12-27 from the installed Claude Code 2.1.358 in a private Python
standard-library PTY, 40 rows by 120 columns. No TUICommander instance took part.
The prompt asked for one multi-select question with three fruits.
TUICCAP3 keeps the original read chunks, input bytes and monotonic timestamps.
SHA-256: `3d9fa4a222cd5433575d2ec50136e66260c4edbfcfcabde91c4b2d4b984bc551`.

The recorder sent the single byte `2`, without Enter: the CLI checked Banana and kept
the dialog open. Escape then closed the dialog, the CLI printed that the question was
declined, and the composer was empty. The recorder then ended its own process.

`recorded_dialog_digits_leave_no_composer_draft` replays output and input through the
production reader and input bookkeeping. Recorder: `~/Gits/.tmp/3766/capture-checkbox/`.
