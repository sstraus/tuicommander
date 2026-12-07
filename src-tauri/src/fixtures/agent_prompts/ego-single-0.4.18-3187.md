# Real ego 0.4.18 single-choice question

Captured 2026-11-24 from installed ego 0.4.18 using Python pty.fork, 35 rows by 120 columns, default ego configuration, working directory under ~/Gits/.tmp/ego-3187. The provider generated the real ask_question call (Which fruit?, options Apple and Banana with descriptions); the question was left unanswered and the process was killed. Input records are terminal DSR replies only. No terminal bytes were fabricated and no credentials are included.

The 0.4.18 selector footer is "Number answers immediately; Up/Down selects; Enter answers; Esc cancels." — it differs from the 0.1.x footer "Up/Down or number selects; Enter answers; Esc cancels.", so the parser recovered no choice_prompt (story 3187-c2db).

SHA-256: `ca1a9059a190d2f20f2d4a21bfceab2ea217f22d8ea1febf12f7d397b37d4a30`
