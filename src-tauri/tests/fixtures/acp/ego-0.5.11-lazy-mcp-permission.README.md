# Lazy MCP permission input

`ego-0.5.11-lazy-mcp-permission.json` is source-derived, not a live wire capture.
Its base is the recorded, non-secret `call_tool` request for `repo action=list`
from the GitHub workflow run on 2026-12-29. That recorded request already used
the direct member input. The fixture wraps that unchanged input with the lazy
catalogue call defined by ego commit `0a981b688220500bd8d7c08060f7314a9cce2176`:

- `crates/ego-core/src/turn/mcp_catalogue.rs`: `Request::Call` and `resolve`.
- `crates/ego-core/src/turn/tools.rs`: `prepare_selected` prepares the resolved
  member with its own arguments.
- `crates/ego-core/src/turn/streaming.rs`: `ToolCallStarted` retains the model input.
- `crates/ego-acp-durable/src/project/tool.rs`: `tool_raw_input` preserves that input.
- `crates/ego-acp-durable/src/permission.rs`: `mcp_tool_meta` names the first
  prepared opaque member, not the catalogue front end.

The host-owned `it.straus.tuicommander/mcpCall` field is the expected normalized
output. The normalizer test removes and regenerates it. The bot test checks the
effective `repo.list` decision and rejects incomplete, mismatched and upstream
variants. No source receipt or catalogue schema token is invented: the source
allows a call without a token for an inline catalogue member.
