# Multi-question form above a closing rule, Claude 2.1.358

Real PTY capture from an isolated TUICommander instance on 2026-12-26, taken
during the live check of 3755-db86. Session
`a837bdb5-a9c5-4124-bae1-5f4bfdb636e5`, 45 rows by 120 columns.

The fixture holds records 0 through 267 of the original. Record order,
directions, timestamps, lengths and chunk boundaries are unchanged. Later
records hold an unrelated file-write approval.

Two values were masked with text of equal length: the macOS account name in
paths, both in plain text and inside the base64 hook receipts (now
`example.person`), and the spend amounts of the user status line (now zeros).
No other byte was changed.

- Original SHA-256: `a159aa50bf6070727458dca495618f2f723be7ec7def813199fba75f744d7ba9`.
- Fixture SHA-256: `9fc287a8a0d8a6af6b4ae7563fa57644bd8872c9d026729854dfe0c9e11c98ae`.

## Recorded steps

Each input record is one Enter that answers the step then on screen:

| Record | Step | Rows between footer and closing rule |
| --- | --- | --- |
| 89 | Bash permission | 0 |
| 208 | Question 1, Formato | 0 |
| 211 | Question 2, Ordinamento | 0 |
| 214 | Question 3, Totale | 2 blank |
| 217 | Submit answers / Cancel | 2 blank |

Question 3 and the submit step are shorter than the steps before them. Claude
keeps the closing rule on its row, so blank rows stay above it. Every step has
the same arrow-first footer. The rule carries the session label
`main-sequential-melody`. After record 217 the form leaves the screen and the
composer returns.
