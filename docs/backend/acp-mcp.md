# ACP MCP transport

How an AI Chat session reaches the `tuicommander` MCP server; part of
[ACP Client for ego](acp.md).

Every attended session is given one MCP server named `tuicommander`.

**Priority: MCP-over-ACP** (Boss, 2026-11-29, story 3255-b9ed). When the agent
advertises `capabilities.session.mcp.acp` (ego 0.4.25 and later), the session
is given `{"type":"acp","name":"tuicommander","serverId":"tuicommander"}` and
nothing else, whatever the stdio bridge says. This is the
stateless form of the MCP-over-ACP Draft RFD (SDK feature
`unstable_mcp_over_acp`): every MCP request arrives as an `mcp/message` request
on the ACP connection with `serverId`, `requestId`, `method`, `params` and the
`sessionId` of the session whose work sent it; a request a tool call sends also
carries that `toolCallId`. MCP notifications in either direction are
`mcp/message` notifications. There is no `mcp/connect` or `mcp/disconnect`.

`acp/mcp_over_acp.rs` answers through one `McpGrant` per ACP connection, on the
same `McpBridgeHost` the stdio bridge reaches, so the tool surface and the
caller identity (peer id and host-issued origin) are the same. The grant opens
its host link on the first request and releases it when the connection ends; no
credential exists. A request
that names another server, or no `sessionId`, is refused with `-32602`; a host
error is the inner MCP error of a successful `mcp/message` answer. A call is
answered `-32800` when the agent withdraws it (`$/cancel_request`, which ego
sends for every call of a turn it cancels) or when the host cancels its
session's turn. ego 0.4.25 refuses `tool_call/cancel` for an MCP tool call
(`-32602`, "not a running exec"), so `session/cancel` is how a host stops one.
When the ACP connection ends, including `kill`, its supervisor closes the MCP
link, removes its host route and cancels any remaining calls.
Recorded from ego 0.4.25 with the recorder answering through the installed
tuic-bridge: `recordings/acp-mcp.rec.jsonl` (a `repo` call),
`recordings/acp-mcp-cancel.rec.jsonl` (a held call and `session/cancel`).

An agent that does not advertise `session.mcp.acp` (any ego before 0.4.25)
gets the stdio transport below. There is no http transport: the opt-in loopback
listener, its per-connection bearer credential and the `ai_chat_mcp_http` setting
were removed (Boss decision 2026-12-05, story 3341-0099), so AI Chat binds no TCP
port in any configuration. An agent that advertises `mcp.http` and not
`mcp.acp` still gets stdio, never an http entry.

**stdio through the installed `tuic-bridge`** (Boss, 2026-11-29). The
entry is `{"type":"stdio","name":"tuicommander","command":"<config_dir>/mcp-bridge/<sha256>/tuic-bridge","env":[TUIC_SESSION, TUIC_SOCKET, TUIC_APP_INSTANCE?, TUIC_CONFIG_DIR]}`:
the same content-addressed bridge copy agent configs name, the peer id as
`TUIC_SESSION`, and the socket this instance bound. It opens no network surface.
`acp_mcp::install` gives the manager a `StdioBridgeSource` that resolves the
installed copy at each `session/new`; a workflow-mediated connection gets no
stdio server, and a machine without a usable bridge gets none. Recorded from
ego 0.4.23 calling `repo` through it: `recordings/stdio-mcp.rec.jsonl`.

The stdio entry needs `capabilities.session.mcp.stdio`; a server the agent never
advertised is refused with `CapabilityUnavailable` before a byte is written, and
an entry of any other transport (including `http`) is refused as unknown.
`granted` builds the entry and replaces whatever a caller named; a connection
with neither MCP-over-ACP nor a usable bridge (no host installed, or no peer) is
given no server at all.

The connection layer holds only the `McpBridgeHost` contract and the `McpGrant`
per ACP connection (`acp/mcp_bridge.rs`); `McpBridgeHost` is injected with
`set_mcp_host` because the handler needs the application state the manager must
not hold. `AcpMcpHost` opens one MCP protocol session per connection, bound to
the peer id ego was launched under (its `TUIC_SESSION`), and sends every request
through `mcp_post` - the same handler, tool registry and collapsed surface as
HTTP `/mcp`.

Two resources exist only on the MCP-over-ACP connection (its `initialize`/`server/discover`
add `"resources":{"subscribe":true}`; HTTP `/mcp` does not):

| URI | Contents |
|-----|----------|
| `tuic://workspace` | `{repos:[{name,path,branch,liveAgents:[{sessionId,name,agentType}]}],viewedRepo}` — `repositories.json` order, agents by PTY cwd, `activeRepoPath` |
| `tuic://inbox` | `{messages:[{id,from:{session,name},body,timestamp}],nextSince}` — unread mail after the peer's cursor; reading does not advance it, `agent action=inbox` does |

`resources/subscribe {uri}` opts in; a subscribed resource gets one
`notifications/resources/updated {uri}` per 250 ms burst, and the workspace only
when its content changed. Mail also wakes an **idle** ego: two seconds after the
first message of a burst, if any of it is still unread and no turn is running on
the connection, `wake_idle_peer` sends one `session/prompt` carrying
`PEER_MAIL_WAKE`. A busy ego hears about mail at its next tool boundary through
`resources/updated` instead.

