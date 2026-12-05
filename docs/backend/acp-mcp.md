# ACP MCP transport

How an AI Chat session reaches the `tuicommander` MCP server; part of
[ACP Client for ego](acp.md).

Every attended session is given one MCP server named `tuicommander`.

**Priority: MCP-over-ACP** (Boss, 2026-11-29, story 3255-b9ed). When the agent
advertises `capabilities.session.mcp.acp` (ego 0.4.25 and later), the session
is given `{"type":"acp","name":"tuicommander","serverId":"tuicommander"}` and
nothing else, whatever the http setting and the stdio bridge say. This is the
stateless form of the MCP-over-ACP Draft RFD (SDK feature
`unstable_mcp_over_acp`): every MCP request arrives as an `mcp/message` request
on the ACP connection with `serverId`, `requestId`, `method`, `params` and the
`sessionId` of the session whose work sent it; a request a tool call sends also
carries that `toolCallId`. MCP notifications in either direction are
`mcp/message` notifications. There is no `mcp/connect` or `mcp/disconnect`.

`acp/mcp_over_acp.rs` answers through one `McpGrant` per ACP connection, on the
same `McpBridgeHost` the other transports reach, so the tool surface and the
caller identity (peer id and host-issued origin) are the same. The grant opens
its host link on the first request and releases it when the connection ends; no
credential exists on this transport, and none is minted for the http listener
either: the http bearer token is minted after `initialize`, only for a
connection whose sessions are offered the http entry. A request
that names another server, or no `sessionId`, is refused with `-32602`; a host
error is the inner MCP error of a successful `mcp/message` answer. A call is
answered `-32800` when the agent withdraws it (`$/cancel_request`, which ego
sends for every call of a turn it cancels) or when the host cancels its
session's turn. ego 0.4.25 refuses `tool_call/cancel` for an MCP tool call
(`-32602`, "not a running exec"), so `session/cancel` is how a host stops one.
Recorded from ego 0.4.25 with the recorder answering through the installed
tuic-bridge: `recordings/acp-mcp.rec.jsonl` (a `repo` call),
`recordings/acp-mcp-cancel.rec.jsonl` (a held call and `session/cancel`).

An agent that does not advertise `session.mcp.acp` gets one of the standard
transports below.

**Default: stdio through the installed `tuic-bridge`** (Boss, 2026-11-29). The
entry is `{"type":"stdio","name":"tuicommander","command":"<config_dir>/mcp-bridge/<sha256>/tuic-bridge","env":[TUIC_SESSION, TUIC_SOCKET, TUIC_APP_INSTANCE?, TUIC_CONFIG_DIR]}`:
the same content-addressed bridge copy agent configs name, the peer id as
`TUIC_SESSION`, and the socket this instance bound. It opens no network surface.
`acp_mcp::install` gives the manager a `StdioBridgeSource` that resolves the
installed copy at each `session/new`; a workflow-mediated connection gets no
stdio server, and a machine without a usable bridge gets none. Recorded from
ego 0.4.23 calling `repo` through it: `recordings/stdio-mcp.rec.jsonl`.

**Opt-in: loopback http** (`ai_chat_mcp_http` in `config.json`, default `false`,
read when the service starts; the security change was confirmed by Boss three
times on 2026-11-29, story 3236-3918). On, `acp_mcp::install` runs
`serve_mcp_bridge` and each connection is given the `http` entry
`{"type":"http","name":"tuicommander","url":"<loopback>/mcp",
"headers":[{"name":"Authorization","value":"Bearer tuic_…"}]}` instead, where
`<loopback>` is `127.0.0.1` and an OS-assigned port. Off, nothing listens at all.

Either transport must be advertised (`capabilities.session.mcp.stdio` or
`.http`); a server the agent never advertised is refused with
`CapabilityUnavailable` before a byte is written.

With the opt-in on, the bearer value is the identity. ego cannot assert a peer over plain http, so
one credential is minted per ACP connection (one ego process, one peer) and maps
to the peer id ego was launched under and the immutable origin the host issued.
`granted` builds the entry from that credential and replaces whatever a caller
named; a connection without a credential (no host installed, or no listener yet)
is given no server at all.

| Request to `/mcp` | Answer |
|-------------------|--------|
| no `Authorization`, a wrong scheme, or a token this process never minted or has revoked | `401`, `WWW-Authenticate: Bearer`; nothing is parsed and nothing reaches the host |
| POST, one JSON-RPC request | `200` with the JSON-RPC `result` or `error`; dropping the HTTP request drops the call at its next await |
| POST, one JSON-RPC notification | `202`, nothing sent back |
| GET | an SSE stream of what the server says unprompted: `notifications/tools/list_changed`, `resources/updated`, channel notifications |

The token is revoked when the connection ends, however it ends (the supervisor
returns, or `kill` aborts it), and the link the first request opened is released
with it. It is never printed: `McpCredential`'s `Debug` redacts it, and nothing on
the connection path formats an authority.

The listener (`mcp_http/mcp_bridge_listener.rs`) is its own loopback socket on
`127.0.0.1` and an OS-assigned port serving only `/mcp`; it is not the
application router. The connection layer holds only the credential registry
(`acp/mcp_bridge.rs`); `McpBridgeHost` is injected with `set_mcp_host` because the
handler needs the application state the manager must not hold. `AcpMcpHost` opens
one MCP protocol session per credential, bound to the peer id ego was launched
under (its `TUIC_SESSION`), and sends every request through `mcp_post` — the
same handler, tool registry and collapsed surface as HTTP `/mcp`. There is no
`tuic-bridge` process.

Two resources exist only on this listener (its `initialize`/`server/discover`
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

