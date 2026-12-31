# Claude 2.1.358 recalled prompt, 3816-88f2

Recorded on 2026-12-27 with Claude Code 2.1.358 (Haiku 5.5) on macOS, in a PTY of 40
rows and 120 columns that a small recorder owned. No TUICommander instance took part.
The TUICCAP3 capture keeps the original read chunks and the keys. The CLI ran with its
normal login, without user or project settings, without MCP servers, and with one hook
per event that saved the time and the native payload.

| Time | Event |
|---|---|
| 1.383 s | `UserPromptSubmit` of the first prompt |
| 2.846 s | `Stop` |
| 4.876 s | key: Enter in the empty composer; no hook follows |
| 9.884 s | key: Up, which recalls the first prompt |
| 10.478 s | key: Enter |
| 10.517 s | `UserPromptSubmit` with the recalled text, 39 ms after the key |
| 11.571 s | `Stop` |

The recalled text never passes through the keyboard, so TUIC sees the same empty line for
both Enter keys. Only the native prompt just after the second one shows a submission.

Tests: `pty/claude_turn_end_tests.rs`.

SHA-256: `4d8fb42634c8e69ed5f459f22fb02ec8a917a618458e4842a8513a12eb0541ef`.
