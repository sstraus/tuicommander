# OpenCode 2.5.1 mini capture: the short interrupt hint next to the menu hint (story 3910-a79b)

Captured 2026-12-28 on macOS from a PTY, 24 rows by 44 columns, with an isolated home, a
local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin took
part. The recorder answered the terminal queries and wrote the framed file.

Recorded sequence: a prompt, an answer that names the options and the key of a permission
dialog, a second prompt that asks for a shell command, `Permission required`, Right, Enter on
`Always allow`, Escape back, Right, Enter on `Reject`, a typed reason, Enter, an answer, the
empty composer. The command did not run.

## Shape this capture proves

- A running turn shows `esc stop · Build · m1 · Fake · ctrl+p menu` below the composer: the
  long `esc interrupt` does not fit, but the menu hint does. At 52 columns the long form is
  back, at 38 columns the menu hint is gone (seen, not committed).

The recording holds no user name and no full path. No byte is changed.

SHA-256: `a16cfde31862aedda995c652b88c971432f016f5fe2982eccb74ed7c7587ba5a`

Tests: `src/pty/opencode_capture_tests.rs`, the replay oracle in `src/pty`.
