# OpenCode 2.5.1 mini permission dialog with the TUIC plugin (story 3872-991a)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 100 columns,
with the TUIC plugin, a local test provider (`Fake`) and its model `m1`. The capture ends
with the dialog open.

The plugin reports `OSC 7770 state=awaiting` without a text, 6 milliseconds before the first
chunk of the dialog. The dialog needs four chunks; the last one paints the key hints.

Change to the recorded bytes: the user name and the directories of the project path are
replaced with values of the same length.

Test: `src/pty/opencode_capture_tests.rs`.

SHA-256: `57d32be907ca3011828bf5a6a54aa93ccd1d421dc589c97ea7d51a06c4e7c9f7`.
