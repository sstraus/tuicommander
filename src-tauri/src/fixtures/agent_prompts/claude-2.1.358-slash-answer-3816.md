# Claude 2.1.358 lines that start with a slash, 3816-88f2

Recorded on 2026-12-27 with Claude Code 2.1.358 (Haiku 5.5) on macOS, in a PTY of 40
rows and 120 columns that a small recorder owned. No TUICommander instance took part.
The TUICCAP3 capture keeps the original read chunks and the keys. The CLI ran with its
normal login, without user or project settings, without MCP servers, and with one hook
per event that saved the time and the native payload.

| Time | Event |
|---|---|
| 2.801 s | `Stop` of the first turn |
| 5.826 s | key: Enter after `/help`; the shortcuts open, no hook follows |
| 9.893 s | key: Escape |
| 12.851 s | key: Enter after `/model`; the model picker opens, no hook follows |
| 16.843 s | key: Escape |
| 19.887 s | key: Enter after `/srv/data/report.txt` |
| 19.919 s | `UserPromptSubmit` with that text, 32 ms after the key |
| 21.280 s | `Stop` |

So the text of the line does not separate a command of the client from an answer that is a
path. The native prompt does. Not recorded: skills and custom commands, which start a turn.

Tests: `pty/claude_turn_end_tests.rs`.

SHA-256: `6910a50c0288154d6496be50535953dc89e84e8d8cb3436d6bc2268326dd283b`.
