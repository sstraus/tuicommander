# Recorded native permission request and sibling calls

Source: the isolated issue-to-plan case on December 30, 2026, TUIC baseline
`601b78ea23`, ego `0.5.11`. No request or execution was replayed against the live app.

Local evidence:
`~/Gits/.tmp/github-e2e-c23-1230/recordings/ego-1-3977/raw/bot-history.jsonl`.
The adjacent `run.json` records the runtime versions and build hash.

`ego-0.5.11-native-story-permission.json` is the complete recorded request from
`permissionRequested`, request id `01a2c680-465b-70c5-b49c-b03be4161163`, at
`2026-12-30T10:30:25.134Z`. Its canonical JSON SHA-256 (sorted object keys, compact
separators) is `a1c5924c83bfc1a1a842ce7c364aacedadd633ba5fe6d5705c7b2dfe9e41a58d`.
The bot requested `story.create_plan` without the required `source` field.
The server identity, wrapper and arguments were present. Input validation was
incorrectly used as an approval condition, so the malformed request asked a human
instead of returning the existing `invalid_arguments`, `not_started` correction.

`ego-0.5.11-native-calls-20261230.json` contains the five distinct recorded native
MCP calls from the same run. Each `toolCall` retains the recorded id, name, title,
raw input and MCP metadata when present; output and unrelated event fields are
omitted. Updates for an id are merged to retain its input and identity. The
`expected` fields are independent literal effective-call identities for review.
The local `exec` and built-in catalogue search have no MCP server metadata and are
not relabelled as native MCP calls. No extra request shapes are invented.

The December 29 corpus was replayed once during the repair (122 effective native
inputs, 18 action shapes). Its result remains in the story worklog; the redundant
committed corpus and replay were removed after review.
