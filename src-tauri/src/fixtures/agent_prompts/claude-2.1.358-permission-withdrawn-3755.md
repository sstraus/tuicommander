# Native permission withdrawal, 3755-db86

Recorded on 2026-12-26 from installed Claude Code 2.1.358 in a private Python
standard-library PTY, at 40 rows by 120 columns. No TUICommander instance was
started. The command could remove only an empty directory prepared for this
check under `~/Gits/.tmp/3755/`. A temporary PermissionRequest hook refused it;
no permission was granted and the command did not run. The same turn then
used Read on a prepared text file and finished.

`claude-2.1.358-permission-withdrawn-3755.tcap` is the exact TUICCAP3 recording,
with original output chunks and timestamps. SHA-256:
`182aba92b5ee92d979414206280c69f14d3aa1e25b1e13231feee7f985f1ea8f`.

The companion `../claude_hooks_3755/withdrawn.json` contains the real native
receipts in order. It retains the session, prompt, tool ids and consumed payload
fields; unrelated context, model and filesystem metadata are omitted. The full
receipts and recording script remain in
`~/Gits/.tmp/3755/native-capture/hook-deny/` and its parent directory.

Observed sequence: UserPromptSubmit, PreToolUse A, PermissionRequest A,
PostToolBatch naming A, PreToolUse B, PostToolUse B, PostToolBatch naming B,
Stop. A has no PostToolUse or PostToolUseFailure. In this CLI version the batch
array is named `tool_calls`. The hook receiver must settle A from that batch,
not from tool B or its output. The tests also reorder the recorded B receipts
before A's batch, and perturb a prompt id; these are explicit correlation cases,
not claimed recordings of parallel execution.

This records an external hook refusal, not the exact historical timeout. A
separate unanswered prompt remained open for 225 seconds, and native No and Esc
checks ended the turn without post-tool or batch settlement. Those captures
remain local. The historical error says the prompt timed out **or was not
shown**; its wording alone does not establish a timeout. No timeout duration or
historical producer is inferred from this fixture.
