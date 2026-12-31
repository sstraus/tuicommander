# ACP MCP transport

How an AI Chat session reaches the `tuicommander` MCP server; part of
[ACP Client for ego](acp.md).

Every attended session is given one MCP server named `tuicommander`, except
a Codex bot, which uses the established `tuicommander_bot` name.

Desktop and daemon install the ACP MCP host as the first shared background
service, before bot restoration can open a connection. Each connection captures
that host once. HTTP listener startup and restart do not install or replace it.
New, load and resume requests use the same `AcpManager::granted` server selection.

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

## Adapter exclusions and setup diagnostics

The shared v2 launcher does not change this grant policy. Startup notices and
tool-call updates received before `session/new` answers are retained only for
the exact session id in a successful response (up to 16 updates of 16 KiB each
per pending setup). Other session output remains excluded. This preserves an
adapter's MCP policy failure in the transcript instead of losing it during setup.
A refused MCP request missing `sessionId` also sets the connection capability
snapshot's `mcpMissingSessionId` diagnostic, rendered explicitly in AI Chat; it
never relaxes the refusal.

Unpaid probes on December 19, 2026 found Codex ACP 2.16.1 excluded the offered
`tuicommander` server because its own configuration already defined that name
(for a bot, see [the Codex bot server name](#codex-bot-server-name)).
Claude ACP 0.118.1 attempted `server/discover` without `sessionId` and therefore
meets the existing `-32602` refusal above. Both created a session with model and
mode options; no paid prompt or tool call was sent. Successful tool discovery and
execution are not claimed. Neither account policy nor the host boundary was
changed; changing the latter requires the normal explicit security approval.

### Codex bot server name

codex-acp drops an offered server whose name the Codex configuration already has.
A Codex bot is therefore offered the server as `tuicommander_bot`, with the same
`serverId` and host-issued origin. Every other connection keeps `tuicommander`.

TUIC also switches the configured `tuicommander` server off for the Codex process,
through the `CODEX_CONFIG` variable that codex-acp reads. It merges the entry into a
value that the bot's run configuration or the TUIC environment already sets, and
refuses the launch when that value is not a JSON object. It neither reads nor changes
the user's Codex files. Limit: Codex refuses to start when the user wrote the
`tuicommander` entry with a `url` instead of a command.

The host's native-tool permission rule applies only to Auto (reviewed) bots on ego;
a Codex bot keeps its normal permission path.
See [Bot tool permission contract](bot-tool-permissions.md).

### stdio transport

An agent that does not advertise `session.mcp.acp` (any ego before 0.4.25)
gets the stdio transport below. There is no http transport: the opt-in loopback
listener, its per-connection bearer credential and the `ai_chat_mcp_http` setting
were removed (Boss decision 2026-12-05, story 3341-0099), so AI Chat binds no TCP
port in any configuration. An agent that advertises `mcp.http` and not
`mcp.acp` still gets stdio, never an http entry.

**stdio through the installed `tuic-bridge`** (Boss, 2026-11-29). The
entry is `{"type":"stdio","name":"tuicommander","command":"<config_dir>/mcp-bridge/<sha256>/tuic-bridge","env":[TUIC_SESSION, TUIC_SOCKET, TUIC_APP_INSTANCE?, TUIC_CONFIG_DIR]}`:
the same content-addressed bridge copy agent configs name (bot entries use their
fresh connection name instead of `tuicommander`), the peer id as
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

### Live bot bridge scope

For `story`, `workflow` and `voice`, a stdio bridge bound through `TUIC_SESSION`
to a live TUIC bot uses that bot's identity. The shared resolver checks the
retained bot record and the ACP manager's current live connection on each call.
An unknown, deleted or stopped bot does not gain access from an old MCP binding.
No per-start secret is added. Native MCP-over-ACP channels keep their exact
connection and generation check; terminal and external caller rules do not change.

Bot story calls still require an explicit registered repository. Bot workflow
calls keep the existing selected-project rules and the Owner's delivery permissions;
recognizing the caller grants no push or merge permission. Voice still requires
that exact conversation to be the armed voice target.

An agent can also load a TUIC server from its own configuration. That entry and
TUIC's session entry can both be visible: an isolated agy recording on
2026-12-29 showed `tuicommander` and `tuicommander_820c3278`, both reaching the
same instance and bot. TUIC does not edit the user's agent configuration to remove
one. The program's suffix selection was not established by that recording.

Two resources exist only on the MCP-over-ACP connection (its `initialize`/`server/discover`
add `"resources":{"subscribe":true}`; HTTP `/mcp` does not):

| URI | Contents |
|-----|----------|
| `tuic://workspace` | `{repos:[{name,path,branch,liveAgents:[{sessionId,name,agentType}]}],viewedRepo}` — `repositories.json` order, agents by PTY cwd, `activeRepoPath` |
| `tuic://inbox` | `{messages:[{id,from:{session,name},body,timestamp}],nextSince}` — unread mail after the peer's cursor; reading does not advance it, `agent action=inbox` does |

`resources/subscribe {uri}` opts in; a subscribed resource gets one
`notifications/resources/updated {uri}` per 250 ms burst, and the workspace only
when its content changed. The attended ACP connection owns the mail watcher,
independent of MCP transport. Two seconds after the first message of a burst,
if any mail is still unread and no turn is running, `wake_idle_peer` sends one
`session/prompt` carrying `PEER_MAIL_WAKE`. The same path serves MCP over ACP
and the stdio bridge, checks retained mail on connection and idle attachment,
and retries unread mail after a busy turn settles. It stops with the ACP
connection; an MCP link reconnect does not create another watcher. Resource
notifications remain specific to MCP over ACP. See
[bot report delivery](agent-state-detection.md#delivery-to-an-orchestrator-bot).

