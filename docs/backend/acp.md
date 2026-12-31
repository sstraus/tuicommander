# ACP Client for ego

TUICommander speaks the Agent Client Protocol **v2** as a **client**, to
[ego](https://github.com/sstraus/ego) as the agent. Two repositories, no shared
crate: both pin `agent-client-protocol` and agree on the wire, not on types.
The client asks for protocol v2 with `info` and refuses an agent that answers a
lower version with `unsupported_protocol` before anything else is sent.

AI Chat also offers the Codex and Claude ACP v2 adapters through a shared
`AcpAgentDefinition` (executable, literal argv, environment). Only the ego
argument template adds `acp -C`, profile and system-instruction arguments.
Conversation launches persist the selected template; old saves default to ego.
The same connection manager, v2 negotiation and host MCP grant serve both paths.
Adapter auth uses advertised read-only `auth/status`, retaining only the state,
not account identities. Missing or unknown status is rendered as unknown, never
inferred from successful session creation. See [adapter setup and validation
limits](../user-guide/ai-chat.md#acp-v2-adapters).

Workflow runtime selection also accepts the adapter definition shape, but adapter
model and worker starts remain refused until their existing tool, permission and
sandbox limits can be enforced. Worker ownership records use the shared launch
journal, binding peer identity to one connection generation and attachment. Missing
ACP inventory is not stop proof. See [workflow workers](workflows.md).

AI Chat uses this backend through `acp_*` Tauri commands and, identically,
through `/acp` HTTP routes.

An urgent local owner mail send may cancel the current ACP turn and submit a
replacement after the agent confirms cancellation. The actor admits that prompt
only if the cancelled turn is still the latest turn of the idle attachment.
Inbox delivery alone does not interrupt an ACP turn.

## Layout

| File | What lives there |
|------|------------------|
| `src-tauri/src/acp/mod.rs` | The vocabulary: ids, snapshots, events, errors, notices, and the capability snapshot taken at `initialize` |
| `src-tauri/src/acp/manager.rs` | `AcpClientManager` — one supervised child per connection, and every operation a caller can ask for |
| `src-tauri/src/acp/connection.rs` | The per-connection actor: decides and writes serially, waits concurrently |
| `src-tauri/src/acp/events.rs` | `AcpEventJournal` — the ordered, bounded record every subscriber reads from |
| `src-tauri/src/acp/ego_ext.rs` | `_it.straus.ego/pause`, `_it.straus.ego/resume`, `_it.straus.ego/compact` |
| `src-tauri/src/acp/mcp_bridge.rs` | The host contract and the per-connection grant |
| `src-tauri/src/acp/mcp_over_acp.rs` | `tuicommander` over MCP-over-ACP (`mcp/message`), the priority channel |
| `src-tauri/src/mcp_http/acp_mcp.rs` | The host: `tuicommander` served through the `/mcp` handler |
| `src-tauri/src/acp_commands.rs` | The Tauri surface: one command per manager method, nothing else |
| `src-tauri/src/mcp_http/acp_routes.rs` | The HTTP surface, calling the same cores |

## Conversational message actions

`acp_message_actions` is the shared IPC/HTTP service for AI Chat reactions and comments.
It sends the native source message ID, a quote capped at 4000 characters, and the action
as a prompt of the original attachment. The text states that the action is
conversational, not an evaluation or authorization. No provider-specific feedback path,
permission response, reconnect, or PTY fallback is used.

Accepted reactions are stored by session and native message ID in configuration deltas.
The service serializes acceptance through persistence per session. A pending
ACP submission does not hold up other sessions. Configuration deltas still
share the configuration writer. A refused prompt does not change marks. A persistence error after acceptance explicitly tells the client not to
resend. Marks mean prompt acceptance, not model consumption. Removing a mark sends a
new conversational turn and cannot retract earlier context. Clients reread marks after
settings invalidation, reconnect, and action receipts.

## MCP for an attended session

Every attended session is given one MCP server: `tuicommander`, or
`tuicommander_bot` for a Codex bot. The transport is
MCP-over-ACP (`mcp/message` on the ACP connection) when the agent advertises
`capabilities.session.mcp.acp`, otherwise (ego before 0.4.25) over stdio
through the installed `tuic-bridge`. There is no http listener and no bearer
credential. Transports and resources:
[ACP MCP transport](acp-mcp.md).

## The actor

One `ConnectionActor` per connection. Deciding and writing is serial — a single
task owns the decision of whether an operation is allowed and the write that
follows, so two callers cannot both pass a gate that only one of them should
have. Waiting is concurrent: replies are awaited in a `FuturesUnordered`, so a
turn that takes a minute does not hold up a cancel.

Agent→client requests (`session/request_permission`,
`session/create_elicitation`) arrive on the **same** channel as `session/update`.
That is deliberate: the question and the updates that explain what is being
asked about must stay in the order the agent sent them, and two channels would
reorder them.

The SDK hands a responder to a callback that holds the dispatch loop. Answering
there would freeze the connection for as long as a person takes to decide — so
the responder is carried out of the callback and parked. What the tests pin is
that it is always answered exactly once: by the person, by the cancel that took
the question away, or immediately when there was no seat to offer.

**A permission carries the input of its call.** Codex names the tool call of a
permission by id only. `ConnectionActor::add_call_input` puts the `rawInput` of an
earlier `tool_call_update` with that id on the request before it is published, so
`permissionRequested` and `acp_pending_interactions` give every host the same data.
The input of a call is kept only while the call is open in its turn.

**A permission states its MCP call in one shape.** Each program spells the server, the
tool and the arguments in its own way. `acp/mcp_call.rs` reads them once and puts
`{server?, tool, arguments}` on the request as
`_meta["it.straus.tuicommander/mcpCall"]`; no host reads `rawInput` for this. A value
that the agent put under the key is removed. When the request does not separate the
server from the tool, as in the joined name `mcp_<server>_<tool>`, the key is absent.

**The agent can take a question back.** A seated request is watched for
`$/cancel_request` (`Interaction::cancellation`). When the agent sends it, the
seat closes with the answer that grants nothing — `cancelled` for a permission,
`cancel` for a form — the request still gets that response, and hosts read the
ordinary `permissionSettled` / `elicitationSettled` event and drop the card.

**Capabilities are checked on the way in too.** `initialize` advertises
`elicitation.form` and nothing else, so an `elicitation/create` in `url` mode —
or in one from a version this client has never seen — is declined on arrival
rather than seated. Seating is how rendering happens here: the request lands on
the attachment and a frontend draws the form it knows how to draw, which is
precisely what the protocol says a client must not do with a mode it does not
understand. A URL elicitation drawn as a form is worse than a refusal, because
the address it is actually asking about is what a form has nowhere to put.

**A bad answer never costs the person their question.** An answer is validated
before the seat is taken, so a permission option the agent never offered, a
permission outcome outside `selected` and `cancelled`, or an
elicitation action outside the protocol's three, is refused with `invalid_input`
and the question stays open for a real answer. Forwarding either would spend the
seat on something the agent cannot read, and nobody could then try again.

## The journal

Every accepted callback and every local settlement is stamped with a sequence
number, appended, and only then fanned out. That gives a host two things a
snapshot cannot: the order the agent said things in, and the ability to join
late.

It is bounded (1024 events). A subscriber asking for a cursor that has fallen
off the end is told `stream_gap` rather than being resumed past the hole: the
missing chunks exist nowhere in this client, and a stream that silently skipped
them would render as a turn where part of what the model said never happened.
The client recovers on its own without replacing the process, because the
connection is shared by every window and a reconnect would end their running
turns: it reloads the connection snapshot and the pending interactions, adds a
notice to each conversation it shows to mark the hole, and subscribes again
from `0` (everything the journal still holds, which cannot gap). Only when that
reload fails, or the floor itself gaps before a frame arrives, does the gap stay
on screen, with a fresh connection and a replaying `session/resume` (Recover)
as the fallback.

Nothing in `append` can block the SDK reader: an uncontended lock and a
broadcast send that drops the slowest subscriber's view rather than waiting for
it.

## Capabilities are decided before the wire

The `initialize` response becomes an immutable capability snapshot. Every
operation is checked against it, and an unadvertised one is refused with
`capability_unavailable` **without sending a byte**. The same holds for content
blocks a session never said it accepts, for extra roots, and for ego's own
extensions — whose advertised version must match the one this client speaks.

This is why `capability_unavailable` is never retryable: the answer comes from a
snapshot taken once, so the identical request on this connection will refuse
identically. Reaching an agent that has it is a different action, not a retry.

There is no provider surface, and that is the same rule rather than a gap.
`providers/list|set|disable` are a draft the pinned schema keeps behind an
unstable feature, so ego does not serve them and never advertises them — and
`providers/set` would let whatever is connected rewrite the base URL that every
generation egresses to. Model, effort and mode arrive instead as
`session/set_config_option` options the session itself publishes, so a host
picks from what the agent offered rather than from a list this client made up.

A `config_option_update` may arrive after `session/new`, before any prompt.
When ego is still measuring the session it answers `session/new` (or
`session/resume`) without `configOptions` and with
`_meta["it.straus.ego/configOptions"].state = "pending"`; the attachment then
carries `configPending: true` and the composer shows **Settings loading…** until
exactly one `config_option_update` brings the offer (`state: ready`) or the
failure (`state: failed`, kept as `configFailure` and shown as **Settings
unavailable** with the reason). This is ego 1233's contract; ego 0.4.23 sends no
offer at all until the first `set_config_option` (`recordings/config.rec.jsonl`).
It replaces the matching attachment’s complete option set and publishes the
connection snapshot before the update enters the journal. The frontend refreshes
that snapshot on the update, using the same path as an explicit set-config reply.
An empty offer clears the controls; other session attachments keep their options.

The snapshot is also what makes `method_not_found` fatal. Nothing reaches the
wire that the snapshot did not allow, so a method-not-found coming back is not
the agent declining — it is the agent disowning what it published, and the one
thing this client knows about it is no longer true. The caller is answered with
`protocol_violation`, and only then does the connection settle as failed: a host
that asked deserves to be told why, not just that the connection is gone.

## Turns (ACP v2)

A turn ends only when the agent reports `state_update` `idle`. The answer to
`session/prompt` names the message the agent inserted (`messageId`) and nothing
more: it is journaled as `promptAccepted` and never settles the turn, because v2
does not order it against the updates. Its optional `duringTurn: true` means a non-starter was acknowledged while its dispatch turn was still active. The transcript matches the badge to the agent echo by session and message ID; the acknowledgement is not proof of model processing. An `idle` settles the turn when the turn
has shown it is the agent's — the agent reported it was working, or it inserted
the prompt that opened the turn. An earlier `idle` (a repeated snapshot from
before the prompt) is held until the insertion arrives, and settles the turn
only if it names a stop reason. A `running`, `requires_action` or `unknown` that
arrives first drops the held `idle`: the turn waits for a later one.

- `requires_action` shows the chat as waiting on a person; `running`, `unknown`
  and any state a later protocol adds count as busy, never as idle.
- Ordinary ACP v2 prompts sent while a turn runs use the agent-owned boundary
  handling; TUIC keeps no client prompt queue. The composer **Steer** action
  instead includes the displayed `steerTurnId` on `acp_session_prompt` / HTTP
  `POST .../prompt`. The Rust manager reuses the owner interrupt operation:
  cancel only that running turn, wait for its cancelled settlement, then submit
  exactly one replacement with the original content, context and idempotency key.
  HTTP steering requires a loopback owner; off-host callers cannot cancel and
  replace a turn, even when authenticated. Ordinary prompt admission is unchanged.
  Resend after a refused replacement keeps its payload and idempotency key but
  submits without cancelling the already-settled turn again.
  If the agent has not settled the cancel within 5 s, the replacement is refused
  as not sent (`invalid_input`, readable message): the host never dispatches it
  later, the attachment stays `cancelling` until the agent's own idle, and Resend
  submits an ordinary prompt. The client treats any structured host refusal as
  definitively not sent; only a reply lost without one is shown as unconfirmed.
  A stale turn id is refused, never retargeted to a successor; another turn
  starting before replacement also refuses it. This uses standard v2 cancel and
  prompt messages, not the v1-only steering extension.
- Every submission carries an `idempotencyKey`. A fresh UUID is minted per
  submission; a caller retrying one submission passes the key it used
  (`idempotencyKey` on `acp_session_prompt` and `POST .../prompt`), and ego
  answers the same `messageId` without inserting the prompt twice.
  A retry of a submission that this connection already accepted opens no turn:
  it answers the turn of the original submission. A resumed bot session also knows
  the submissions that earlier processes accepted, from the `promptAccepted` events
  in the bot history. An acceptance that never reached TUIC is not in the history: its
  retry opens a turn, and the idle state that ego sends after its answer ends it.
- A refused prompt that opened the turn ends it with `turnFailed`; one that
  joined a running turn is reported as `promptRefused` and the turn goes on.
- `idle` with `stopReason: error` is `turnFailed` with the agent's `code` and
  `data` (ego's `1020` with `data.kind`).
- A session resumed while it was working gets a turn the client did not start,
  which ends on the agent's `idle` like any other.

### Pause

A pause (`_it.straus.ego/pause`) answers `pending` until the hold lands at the
turn's next boundary; ego then ends the turn with the `_it.straus.ego/paused`
stop reason and the attachment becomes `paused`. If the client handles the
boundary first, a late `pending` reply still reaches its caller but does not
publish `pause_pending` or change the `paused` attachment. The stream reports
`paused` after `turnSettled`, so the AI Chat control bar keeps Resume available
until `_it.straus.ego/resume` reports `running`.

ego refuses a resume until the pause reaches its boundary. The connection actor
therefore keeps a resume asked for while the attachment is `pause_pending`: the
caller gets `state: "pending"` at once, and the actor sends the resume once when
the attachment becomes `paused`. IPC, HTTP and every view behave the same,
because the actor alone decides. The kept resume is dropped, with no late
effect, by a later pause, by a stop, by a close or delete of the session, by a
turn that ends without the pause, and with the connection. It lives in memory
only, so it does not survive a restart of the app. If the late resume fails, the
attachment stays `paused` and the stream reports `turnResumeFailed` with the same
error that the request would have returned.

A prompt ego refuses with its
`1011` (`data.kind: "session_held"`) code also leaves the attachment `paused`;
other errors leave it `idle`, whatever their message says.
Each failure emits `turnFailed` with the agent's diagnostic, the resulting
attachment state, and the agent's error `code` and `data`, under the turn's id.

### Agent errors are read by code and `data.kind`, never by text

ego's extension errors (ego story 1214) use reverse-DNS names and codes:
`1010` `session_busy`, `1011` `session_held`, `1012` `effect_uncertain`, each with
`data.kind`. A session ego does not have is `-32002` with `data.sessionId`
(a deleted session carries string data instead). An `AcpClientError` of code
`agent_error` keeps the agent's `agentCode` and `agentData`, so the frontend
decides from them:

- `-32002` on a replaying `session/resume`, with no `sessionId` or this
  session's, replaces the saved tab with a fresh conversation (`useAcpChat.ts`
  `missingSavedSession`).
- `data.kind: "effect_uncertain"` offers only "Start new chat" (`chatError.ts`).
- `turnFailed.data.kind: "context_overflow"` (an `idle` with `stopReason: error`)
  compacts and replays the prompt once, under a new idempotency key; the text is
  never matched.

Compaction has one entry, `AcpManager::compact`, for AI Chat and bots. It uses
`_it.straus.ego/compact` when the agent advertised it. Otherwise the connection
actor sends `/compact` as a turn of its own, only when the session announces that
command and is idle: these agents take a prompt during a turn as a part of it.
The automatic compaction after a `context_overflow` stays with ego, which reports
that kind.

The client opts in to `it.straus.ego/sessionFork` in `clientCapabilities._meta`;
ego serves `session/fork` only to clients that send it. ego's `$/cancel_request`
after `session/cancel` needs no client handling: the client already sweeps its
permission seats before it sends the cancel.

## Two transports, one set of judgements

`acp_commands.rs` and `acp_routes.rs` are both thin. Neither decides what is
allowed, validates a permission option, or invents a fallback — those are the
client's judgements, made once in `crate::acp`, so the desktop and a phone
cannot disagree.

The error body is the serialized `AcpClientError` on both. Over HTTP the status
is a translation of its `code`, never a second opinion: 400/404 for the caller,
501 when the agent never advertised the operation, 410 when the connection or
the cursor is genuinely gone, 502 when the agent answered with a refusal.

The one asymmetry is the stream, and it is a transport detail: a Tauri Channel
on the desktop, a WebSocket in the browser, carrying byte-identical frames.

## Lifecycle invariants

Written down because each of them is a variant the plan named and this client
deliberately does not have:

- **One live process per peer.** Concurrent connects for the same peer wait
  through launch and initialization, then reuse the registered connection.
  Connects for different peers remain independent.
- **A connection id is not public until initialization has succeeded.** It is
  minted inside `connect` and does not escape until v2 is negotiated, so there
  is no `starting` or `initializing` state — nothing that is still coming up can
  be named, listed, subscribed to, or asked about. Launch and negotiation are
  phases of the `connect` operation, not states of a connection.
- **The app quit disconnects, it does not kill.** ego runs each command in a
  process group of its own, so only ego can stop it: a killed ego leaves the
  command alive. `shutdown_all` closes stdin of every agent at once; the SDK
  sends `SIGTERM` after 1 s and `SIGKILL` 2 s later. One limit of 5 s covers all
  connections together, then their supervisors are aborted. The supervisor reads
  no update after the quit starts, so a turn that the quit stops has no terminal
  event and the next start reports it as interrupted.
- **A command that the agent leaves running ends with the connection.** The SDK
  kills the process group of the agent as soon as the agent exits. An adapter
  that exits without waiting for its CLI therefore gets that CLI killed before
  the CLI can stop its background shells, and those have process groups of their
  own. `disconnect` and `kill` (`acp/leftover.rs`) collect the descendants of the
  agent before its end, with their start times. After its end they send `SIGTERM`,
  then `SIGKILL` after 500 ms, to those that still run with the same PID and
  start time. The agent is the child of TUICommander whose environment has this
  connection's id in `TUIC_ACP_CONNECTION`. Not covered: an agent that dies by
  itself, a command that had already left the process tree of the agent, an agent
  whose environment the system does not let us read, and Windows, which reports
  no start time.
- **A failed attempt is never registered and never settles.** It is answered
  with `initialization_failed` as an *error code*; there is no settlement reason
  by that name, because there is nothing there to settle.
- **A settled connection stays readable, and then is forgotten.** Ending is
  exactly when a host wants to read one — the reason, the attachments it had,
  the tail of its stream — so the last eight are kept. Kept forever they would
  be a leak: each holds a journal of up to a thousand events, and a `reconnect`
  loop against an agent that keeps dying is an ordinary thing to happen.
- **`transport_error` covers write failures too.** A child that closes its pipes
  or exits produces a write failure, a stdout EOF and an SDK shutdown at once,
  and which one the supervisor sees first is a scheduling accident. A separate
  `write_error` would be an attribution no one here can make.
- **A line that is not a frame does not end the connection.** The SDK owns the
  framing: an unparseable line is answered with JSON-RPC's `-32700` and the
  reader carries on, and nothing about it reaches this client. So the mistake is
  reported to the only party that can do anything about it — the agent that made
  it — and the stream stays in sync, because a line is a frame boundary and the
  next one starts clean. The exception is a malformed line shaped like a
  *response*, which the SDK drops in silence: answering an answer is not a thing
  JSON-RPC can do, so a request it might have been for waits out the connection.

- **A session is attached to a connection at most once.** A `load` or `resume`
  naming a session this connection already holds is refused with
  `invalid_input`, not merged and not re-run. The attachment is where the
  running turn, the usage totals and the ids of the questions a person has open
  live, and attaching writes a fresh one — so a second attach would blank the
  turn, and the idle that settles it would arrive for a turn nothing names any
  more, leaving a host watching a turn that never ends. The seats, meanwhile, outlive the overwrite, so the two views would then
  disagree about what is being asked. A host that wants the history replayed
  detaches first, which says what it means. A fork is not affected: it names the
  session it forks *from* and comes back with an id of its own. A `load` or
  `resume` still waiting for its answer holds the session too, so a second one
  sent meanwhile is refused the same way: each load makes ego admit every MCP
  server again. Every attach is logged (`ACP attach`, with the wire method and
  session id) so a storm of them can be attributed. The AI Chat panel keeps one
  replay per tab in flight and does not replay a tab whose load failed until a
  person selects it or presses Retry.
- **Configured conversation reopen preserves live output.** `acp_chat_open`
  reports whether history was loaded using `replayed`. The client keeps the
  existing transcript while the request is pending or refused. On a genuine
  replay, it clears the projection before subscribing to the returned journal;
  an already attached conversation keeps chunks received during the request.
- **Reopening a tab is a replaying resume.** v2 has no `session/load`: a load
  sends `session/resume` with `replayFrom: {type: "start"}`, and a plain resume
  sends none. ego replays the transcript, ends it with one `replay_complete`,
  then sends its current `state_update` — all before the answer. The requested
  session ID is already known, so those updates enter the ordered journal before
  the attachment is published; updates for other unattached sessions are still
  discarded. Usage and the state received during the replay are applied when the
  attachment is recorded; the resume answer never resets the state to idle.
- **A replay cut short is reported, not hidden.** A replaying resume that fails
  before `replay_complete` answers with `replayTruncated: true` on the error and
  journals `replayTruncated`; the frontend keeps the prefix it already received
  and marks the history as incomplete instead of putting back the old copy.
- **A fork attaches its child by replay.** `session/fork` answers the child's id
  and no history, so the client sends a replaying `session/resume` for the child
  and attaches it when that is answered; nothing is copied from the parent on
  the client. While the parent's turn runs, a fork without a cutoff names the
  last turn this client saw complete, live or in the replay of a load
  (`it.straus.ego/atMessageId`); without one it is refused before the wire.
- **Attachments are listed in attach order.** Ids from one agent need not sort
  the way sessions were opened, and the last attachment is read as the session
  most recently opened.

Changing the first two means a different, asynchronous connect API — one that
hands back an id before there is a connection behind it, with its own
cancellation, retention and ownership rules. That is a decision to make when
something asks for it, not a set of enum variants to leave lying around.

## Process authority

**Shared runtime decision (2026-11-06, #2859-fdff):** AI Chat keeps separate processes for distinct peers. An isolated ego 0.4.3 raw ACP probe measured later same-process `session/new` calls at 37–41 ms, versus 109–255 ms for separate-process launch, initialization and first-session creation; these samples exclude MCP and model prompts and are not TUIC end-to-end measurements. Pooling is not implemented: `src-tauri/src/acp/manager.rs` sets the peer's `TUIC_SESSION` on the process launch (near line 304), while ego's `crates/ego-tools/src/exec/backend.rs:152–170` takes inherited tool environments from that process. Separate listener connections can preserve MCP peer identity, but cannot give simultaneous tool subprocesses different host identities. A future ego per-session host-environment extension would need an explicit negotiated contract that binds the host-issued identity to each session's execution and subprocess environment, keeps concurrent sessions isolated without process-global environment changes, and defines identity ownership across load, fork, compaction and reconnect. It would also need to preserve per-session MCP routing and cancellation. The coordinator rejected pooling without that capability; this is not a measured ego defect.

The ego binary is the `ego_executable` setting, read at each `connect`. It is
not held by the manager — a copy taken once would keep launching the previous
binary after somebody corrected the setting, without ever saying so — and it is
not an argument of any command or route, so no request body can name what this
machine runs. An empty setting refuses every connect, because "not configured"
and "configured wrongly" are different things to be told.

`POST /acp/connections` and `.../reconnect` are the only routes that launch a
process, and the only two that take the loopback-or-authenticated guard.

## Notices

`AcpEventJournal::append` is the single place every event is stamped, so it is
where the wake signal is derived. Four kinds — `ready`, `settled`,
`interaction_pending`, `interaction_settled` — become an `AppEvent::AcpNotice`
that `spawn_acp_notice_pump` mirrors to the desktop window and to `/events`.

A turn's chunks never ride that bus: one turn emits more of them per second than
the 256-entry broadcast can carry without lagging every unrelated subscriber in
the app. A notice says where to look; the payload stays on the stream, the
snapshot, or the interactions list.

`settled` covers both a turn finishing and a connection ending. They are told
apart by whether the notice names a session, not by a fifth kind.

## Tests

`src-tauri/tests/cases/story092_*.rs`, `acp_v2_*.rs` and their siblings run against
`tuic-acp-fixture-agent` — a non-bundled binary that replays a
`tests/fixtures/acp/*.jsonl` scenario through the exact production launch path.
Every agent frame a scenario replays comes from a recording of a real ego 0.4.23
v2 session (`tests/fixtures/acp/recordings/`, recorded by
`scripts/acp-fixtures/record_ego_v2.py`); `scripts/acp-fixtures/build_fixtures.py`
builds the scenarios from them, and `--check` fails on a hand edit. The few
derived or fault steps are listed in `recordings/README.md`.

## Repository profile ceiling

Desktop `acp_session_new`, HTTP session creation and new conversation-specific
chat launches call the same
`acp_commands::session_new` core. The manager reads `.tuic.json` at the canonical
session cwd. If it contains `ego_profile`, the request includes
`_meta["it.straus.ego/profile"]` and the machine Settings selection as `ceilingProfile`.
An empty machine selection refuses creation. TUIC does not calculate policy.
Ego resolves and restricts mode, sandbox, roots and executable paths.

TUIC requires ego to acknowledge both selected names, an effective policy object
and a string-array `warnings` result before attaching the session. This prevents
an older ego that ignores the extension from being exposed as a bounded session.
Attachment snapshots carry nonempty warnings as `profileWarnings` on both
transports. AI Chat shows them once per visible conversation through its existing
warning notice path. With no repo selection, requests and snapshots retain their
previous shape. Unattended sessions retain their existing launch behavior.
Load, resume, fork and compact rely on ego's durable ceiling, rather than sending
a replacement authority from the current repository file.

When ego reports a failed session setup (`config_option_update` with
`_meta["it.straus.ego/configOptions"].state = "failed"`), the attachment snapshot keeps ego's
reason as `configFailure` on both transports until a later config update
replaces it. The managed-launch readiness wait and the workflow model adapter
read it from the snapshot, so a failure sent before a wait subscribes ends that
wait at once with ego's error instead of at the config deadline.


Ego settings (#1775-330c): model/provider defaults and perimeter reads/writes now
share one captured trusted executable, configured profile and AI Chat workspace
per operation. These owner CLI calls do not change any live ACP session. The
internal settings adapter preserves this distinction; launch defaults stay in the
`app` store and apply to later launches.


### Session command offers

`AcpAttachmentSnapshot.availableCommands` holds the latest complete offer,
serialized identically over IPC and HTTP. The first offer is `availableCommands`
of the `session/new`, `session/resume` or `session/fork` answer: Codex names its
commands only there. An `available_commands_update` that already arrived wins over
the answer. A fork is resumed for its history; it keeps the commands of the fork
answer when the resume answer names none.
Every offer replaces the prior list, including an empty list. The ordered stream
continues to carry the original update; the frontend projects it into its owning
attachment, and a snapshot restores the list for a late subscriber.

Initial offers can reach the actor before a new/fork response settles, even when
the agent wrote the response first. The actor retains command metadata for those
pending attachments and for claimed load/resume ids, then adopts only the offer
whose id matches the successful attachment. The holding map is bounded by pending
attachments, never creates an attachment, and drops unclaimed entries when no
unidentified attachment remains. Normal unknown-session transcript updates remain
ignored. The composer sends advertised agent invocations as unchanged slash text;
its host actions call existing chat handlers instead.

## Workflow launch readiness

A workflow launch allows up to 30 seconds for its attached conversation to
advertise the requested effort and model values. Offers may arrive after
`session/new` through `config_option_update`. Effort is applied first because
it can change the model offer. Readiness waits release the global launch lock;
configuration reacquires it and reloads and validates the retained launch before
applying settings. Unrelated launches, receipt reads and prompt delivery remain
available during the wait. The absolute deadline is saved with the launch;
interrupted waits retain the same launch key, connection, generation and
conversation. Missing live inventory is uncertain and never starts a replacement.

The offer event wakes a fresh attachment check. Missing options or values still
return the existing not-offered error when the deadline expires. Binding commits
before prompt delivery. Once readiness succeeds, cancellation that won during
the wait prevents binding and disconnects the unbound child.

### No client prompt queue

ACP v2 prompt submissions go directly to the agent, even during work. The agent
owns their boundary handling. The host exposes no queued-prompt routes, commands,
snapshot list or change event. Turn cancellation and tool-call cancellation stay
separate. Parked composer drafts are local edits, not admitted prompts.

## Bot native-tool permission decisions

Bot connections keep the established fixed server names. Only ego currently proves that
its supplied session entry cannot be replaced by a same-named user or project entry;
other programs retain their normal permission path. At the permission boundary, the host uses the normalized structured
MCP call and the current saved bot mode. Only Auto (reviewed) can use the native-tool rule.
Wrappers are classified by their effective calls; upstream, unknown and permission-changing
calls retain the user question. Rule decisions are logged without arguments and are not
recorded as human answers. Malformed native inputs reach the server's validation error
before dispatch rather than asking a human to approve an input error. Execution-time
refusals and confirmations stay unchanged.
Missing retained MCP input does not establish an empty argument object. Only an
explicit object can establish the normalized call used for automatic permission;
otherwise the request keeps its existing user approval path.
See [Bot tool permission contract](bot-tool-permissions.md).
