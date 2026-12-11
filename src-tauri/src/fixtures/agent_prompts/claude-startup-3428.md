# Claude startup confirmations, 3428-ff2a

Recorded on 2026-12-09 local time with Claude Code 2.1.339 on macOS, through
an isolated `make agent-test AGENT_TEST_INSTANCE=agent-test-3428` instance.
The throwaway Git repository was `~/Gits/.tmp/3428-startup/repo`.
The CLI used its existing sign-in. No credentials were copied or edited.

The native capture tap recorded the workspace trust dialog, the additional
attachment directory trust dialog (`Enter to confirm · Esc to exit`), and the
external imports dialog (`Enter to confirm · Esc to disable`), followed by the
ready composer. The operator explicitly answered these owned test dialogs with
Down+Enter, Down+Enter, and Enter. No prompt was submitted to the model. The
session was deleted after recording. These input records are evidence, not
answers that TUIC should generate for a user's session.

The TCAP is copied without modification from the isolated instance capture.
SHA-256: `8132afe6dcd54b6eb34cb566f9665a2e80488c8110df4eba26161cf1e3e0cace`.

## Ready-composer process evidence

`claude-startup-helper-processes-3428.txt` is an unmodified macOS `ps -ww -p
63348,79293,79294 -o pid=,ppid=,etime=,ucomm=,args=` capture from the owned
isolated instance on 2026-12-09. Claude PID 63348 spawned mdkb PID 79293 and
TUIC's installed MCP bridge PID 79294 after the operator left added-directory
trust open for more than 60 seconds. No model prompt was submitted. Fifteen
one-second samples retained `background_work=true` after the ready composer
appeared; only those two helpers remained. The previous `comm` column returned
`/Users/stefano.s` for all three executable names. The bridge's argv starts in
`Application Support`, so whitespace splitting cannot recover its basename.
The native `ucomm` column returns `tuic-bridge`; the existing helper exclusion
then applies without changing the startup window or adding a helper matcher.
