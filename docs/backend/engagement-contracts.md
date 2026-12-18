# Versioned bot engagement contracts

The 2.1.6 launch foundation ships `src-tauri/engagement-contracts/orchestrator-contract.md`
and `architect-contract.md` as embedded files. They describe reads, permitted work,
correspondents, wake sources and standing directives. These are instructions,
**not tool grants**; bot lifecycle and UI are separate concerns; there is no per-bot enforcement layer.

## Machine overrides and versions

Put a complete replacement at `<TUIC config directory>/engagement-contracts/orchestrator.md`
or `architect.md`. Omit the file to use the embedded contract. Keep these Markdown
headings, each with a nonempty body: `Reads`, `May do`, `Talks to`, `Wakes on`,
`Standing directives`, and `Worker standing directives` (all level two).
An unreadable or malformed override fails the launch rather than silently using
older/default instructions. Existing running processes are not changed.

The version is `sha256:<hex digest>` of the selected file bytes, not a caller's
`BotInput.contractVersion` or a modification timestamp. Any file edit creates a
new content-addressed version for new launches. Versions are opaque identifiers,
not numeric counters. The bot's configured notes folder is added as launch context.

## Launch integration

PTY `spawn_with_identity` and ordinary ACP `connect_with_peer` launches resolve a bot's existing `currentSessionBinding`. Backend-owned lifecycle launches resolve by the durable bot id before ACP allocates the first session id, and pin the contract text/version in their saved launch snapshot. Bot names, prompts and environment
variables do not select a role. The same launch resolution serves IPC, HTTP and MCP callers.

- PTY launches combine the effective existing launch instructions with the contract
  in an immutable file inside the existing per-session attachment directory. The
  existing harness-specific instruction flags consume it. Unsupported/headless
  launches and conflicting explicit instruction flags fail instead of omitting
  the contract. OpenCode uses its existing environment instruction channel and
  rejects a competing `OPENCODE_CONFIG_CONTENT` for an engagement launch.
- ACP launches append the resolved contract to the existing system-instruction
  argument. A request reusing a live connection returns its existing snapshot;
  it does not reload the contract. Ordinary new launches resolve the file anew. Bot lifecycle reconnects instead reuse the persisted contract text/version, arguments, environment and workspace, so an override cannot change an existing bot session.
- Workers spawned by a bot inherit only its `Worker standing directives` section,
  not its bot role or permission to coordinate. They reload the current contract
  for the new launch. Ad-hoc agents without a bot parent remain unchanged.

PTY session state includes `engagement_contract` (`botId`, `botType`, `version`,
`worker`); ACP connection snapshots include `contractVersion`. Both are shared by
the existing IPC and HTTP transports. Changing an override never rewrites an
existing session's metadata or instruction file. Session-local files follow the
existing attachment-directory cleanup; there is no new history store or sweeper.

## Contract ownership

The Orchestrator contract owns delegation policy: work by reference, workflow-run
overload relief, exactly-once criterion coverage, no TUIC capacity scheduler,
lost outcomes without automatic resume, standing validation/resource rules,
authorized prerequisite repairs, release procedure, visible-change evidence,
terminal reporting, isolated live-test rules, and attributable user decisions.
Briefs carry only the pinned work reference, task scope and a marked engagement
note; they must not restate these standing directives. Shipped contracts also carry
ready-to-run return calls: bots answer in their current conversation, the Orchestrator
registers its mail role once per session under the existing repository-set cutover,
and the Architect mails `orchestrator` normally. Generic workers send their terminal
report to `parent` using the native, collapsed-client or shell form supplied once
by the shared child launch instructions, without peer discovery. The owner-side retirement
of duplicated delegation guidance belongs to the orchestrator repository.

The Architect uses current source work items and normal mail for changes, without
pinned revisions or addenda. It reads repositories but never edits repository code. It may write
its configured notes folder, stories and plans, and perform authorized configuration
micro-operations. It talks only to the user and Orchestrator. This prose does not
implement or change authentication, tool grants or access controls.

### Reference handoffs (2.1.6)

Agent spawn (MCP `agent spawn`, IPC `spawn_agent`, HTTP `POST /sessions/agent`)
and neutral workflow start accept optional `work_item: {source, id}` and
`engagement_note`. Sources are `story`, `plan`, `issue`, `pr`, and `request`.
The note requires a reference and is capped at 4,000 Unicode characters.

The launch brief contains the reference, the engagement-contract content version,
and a separately headed, JSON-quoted **Engagement note (not the source item)**.
TUIC does not fetch, copy, summarize or pin the source document in that brief.
The worker is instructed to read the current source item itself before starting
and to re-read it when needed; there is no stale-worker or revision protocol.
MCP spawn may omit `prompt` when a reference is supplied; free-text launches
remain available. Workflow start retains these fields in its existing run request
and adds the brief at PTY worker and mediated-model launch boundaries.

The bot form's optional `boundary` is appended as configured engagement guidance
to the main bot's next launch. It does not alter worker standing directives,
tool access or a running session's retained launch snapshot (#3492-5f8b).
