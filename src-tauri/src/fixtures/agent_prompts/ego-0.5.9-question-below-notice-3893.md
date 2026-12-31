# ego 0.5.9 question directly below a startup notice (story 3893-a925)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap, 40 rows by 120 columns.
The recording starts at the shell command and ends with the question open and unanswered.

## Shapes this capture proves

- The notice `! mcp      1 server needs attention: …` can stand on the row directly above
  the question, without a blank row.
- The `modal_open` event of the same question has the prompt `Which size?` alone.

## Changes to the recorded bytes

- The user name, the host, the directories of the project path and the name of the MCP
  server are replaced with values of the same length, also inside the base64 payloads, so
  no column and no record moves.
- The end is cut before the answer, at 100 seconds.

## Not recorded

- A notice that wraps in a narrow terminal. Its rows in the unit test follow the layout
  code of ego: further rows start at column 11.

Test: `src/pty/ego_question_parity_tests.rs`.

SHA-256: `5a853b5067da2e5867d7a706edcfb7724bb8a301487e52b3b3db5e8d1d77ff48`
