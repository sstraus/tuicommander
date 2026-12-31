# Ego echo of the start prompt (3943-0620)

- Retained raw output of ego 0.5.9 (4f07e6c53, release) on 2026-12-29, 40 rows by 136 columns: a
  managed child that resumes a session with its first prompt in the arguments.
- Record 0: start screen and echo of the prompt (`> ` before the first line, `… ` before the
  others). Record 1: the goal of the resumed session. Next came `session_start` and the replay.
- TUIC sent `awaiting_input` of kind `unrecognised` 14 seconds after the spinner started. The logo
  was no longer on the screen, so the rule of #3925-3f69 did not match.
- Changed: the middle of the prompt, which was above the screen, is removed. The session ID and the
  user name are replaced. The two records are cut by hand and their times are not recorded.
- Capture SHA-256: `c4692d4cfde310d74cda6769b5405e34afa3334e1e111e9a20bf05c409f1185b` (5063 bytes).
