# Claude Code 2.1.358 question with its text row selected (story 3897-57d6)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 104 columns,
with the model Haiku 5.5. The question has two options and the row `Type something else`.
Four arrow keys move the selection to that row and back. Nobody answered.

## Shapes this capture proves

- With an option selected the footer is `↑/↓ to navigate · enter to select · esc to cancel`.
- With the text row selected (31.29 s to 34.41 s) it is
  `↑/↓ to navigate · enter to submit · ctrl+g to edit in VS Code · esc to cancel`.
- The MCP form of Codex also has `enter to submit`, but it has no `↑/↓ to navigate`.

## Changes to the recorded bytes

The user name, the host name and the directories of the project path are replaced with
values of the same length, also inside the base64 hook payloads, so no column and no record
moves. Nothing else is changed.

Test: `src/pty/question_parity_tests.rs`.

SHA-256: `6b7217f077556b2e777fc18064e25702d7571843e724701f6880373f9b9ca12f`
