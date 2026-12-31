# Trust question of Grok 1.0.116 (story 3881-1f6c)

Captured 2026-12-28 on macOS through the `/diagnostics/capture` tap from a managed spawn in
a new folder, 40 rows by 100 columns. The question was not answered: the capture ends with
the dialog open.

Grok paints the question, the folder and the options `y Yes, proceed` and `n No, quit`. Two
milliseconds later it reports `OSC 7501 state=blocked:kind=permission` with the short text
`Trust this folder?`, without the folder.

Change to the recorded bytes: the folder path is replaced with a path of the same length.
Record boundaries and times are not changed.

Test: `pty/first_turn_tests.rs`.

SHA-256: `a42f86eb36710d807770f39a8369109ba895e286da16480a2aefb99a92889122`.
