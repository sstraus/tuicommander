# Claude Code 2.1.358 question: the text row at 60 columns (story 3897-57d6)

Captured 2026-12-28 on macOS from a PTY, 40 rows by 60 columns, with the model Haiku 5.5.
No TUIC process and no hook took part. The question has two options and the row
`Type something else`. The recorded inputs are `3` and then `1`. Nobody answered.

## Shapes this capture proves

- The digit of the text row only selects that row. The question stays open.
- Any digit after that goes into the text: the row reads `3. 1` and option 1 is not chosen.
- At 60 columns the footer has no `↑/↓ to navigate` and stands on two rows:
  `enter to submit · ctrl+g to edit in VS Code · esc to` and `cancel`.

## Seen in the same session at 100 columns, not committed

- Up and a digit in one write choose the option of the digit, also when the field has a
  text. Claude then sends that text as a note.
- Up and the digit of the text row itself paint nothing while the field is empty. With a
  text in the field they send that text as the answer.
- Enter in the empty field does nothing and paints nothing.
- In a question with several answers a digit toggles its row and does not move the
  selection. On the text row it goes into the text there as well, and the footer is
  `↑/↓ to navigate · enter to confirm · ctrl+g to edit in VS Code · esc to cancel`.

No byte is changed.

SHA-256: `d535af93973f1efa961240cd89cb4cdb761af5ca3029c7243fe53946af1cfff3`

Tests: `src/pty/question_parity_tests.rs`, `src/pty/dialog_answer_tests.rs`.
