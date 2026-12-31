# OpenCode 2.5.1 mini: the steps of a permission dialog from 20 to 52 columns (story 3911-e8fd)

Captured 2026-12-28 on macOS from a PTY, 24 rows, one recording per width, with an isolated
home, a local test provider (`Fake`) and its model `m1`. No TUIC process and no TUIC plugin
took part. The file holds the screen rows, rebuilt from each recording with a terminal
emulator. The recordings of 30 and 44 columns are committed whole
(`opencode-2.5.1-mini-dialog-words-30-columns-3907.tcap`, `opencode-2.5.1-mini-44-columns-3910.tcap`).

| Key | Screen |
|---|---|
| `request` | `Permission required` for a shell command |
| `always` | the second step of `Always allow` |
| `reject` | the second step of `Reject`, with an empty field |
| `reason` | the same step with a typed reason |
| `answer` | the finished turn, with the words of a dialog in an older answer above the composer |

## Shapes these screens prove

- The last row of `request` and `always` is `pgup/pgdn scroll`, or ends with it, not the key
  hints. At 20 columns the options stand on three rows and the title is cut to `Permission`
  and `Reject`.
- `reject` ends with `enter reject esc back`, on two rows at 20 columns. The reason text is the
  placeholder of the field, so a typed reason replaces it.

Also seen, not committed: the compact form at 30, 44 and 52 columns with 40 rows, and the wide
form at 56, 60 and 80 columns with 14 and 24 rows. So the width decides, not the height.

SHA-256: `53d2786a5be8b73d9263937e8c7aa92dffca487aa8dc442659777f02cd884eea`

Test: `src/pty/opencode_capture_tests.rs`.
