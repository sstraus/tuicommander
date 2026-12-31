# Refused logins, 3780-f90b

Recorded on 2026-12-27 from the installed CLIs in a private Python PTY, 40 rows by
120 columns, with an empty home folder for each CLI and the prompt `say hi`. No
TUICommander instance took part. All credentials were fabricated strings. The
HTTPS proxy was closed; the `rejected` cases used a local server that answers
every request with HTTP 401. TUICCAP3 keeps the original read chunks and times.
The user name in recorded paths was replaced by a name of the same length.

| Capture | State | Native result |
|---|---|---|
| `codex-0.180.0-login-missing-3780.tcap` | no login | sign-in menu; process stays alive |
| `codex-0.180.0-login-rejected-3780.tcap` | key refused with 401 | five reconnects, then the `■ unexpected status 401` row; stays alive |
| `ego-0.5.9-login-missing-3780.tcap` | no login | `not signed in to the subscription`; exits with status 2 |
| `ego-0.5.9-login-rejected-3780.tcap` | key refused with 401 | `the provider returned HTTP 401` row; stays alive |

Claude Code 2.1.358 reports the refusal through its `StopFailure` hook. The two
recorded receipts are in `../claude_hooks_3780/login-refused.json`: a home without
a login, and an expired login that the local server refused with 401.
The unused `scratchpad_dir` field was removed from the second pair.

An ego home that holds its own expired-login marker for `openai-codex` or
`anthropic` prints the same `not signed in to the subscription` row (observed, no
capture kept). Not recorded and not recognized: the `login expired` text of ego,
which needs a refusal from the real token server, and an HTTP 401 without a body.

Only Claude, Codex and ego have a recorded rejection, so only they have a signal.
A run of any other agent whose login is unavailable ends as before.

Tests: `pty/login_refusal_tests.rs`.
