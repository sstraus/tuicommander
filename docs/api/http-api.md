# HTTP API Reference

## Bot contract editor

`POST /bots/contract` is the HTTP twin of `bot_contract(request)`; HTTP sends the request
object directly and IPC wraps it in `{request}`. All work runs on the blocking backend.

- `{action:"read", botType}` returns `{text, defaultText, overridePath, isOverride,
  differsFromDefault, headings:[{name, issue}]}`. `issue` is `null`, `missing` or `empty`.
  Invalid override text is returned for repair; unreadable files return a typed store error.
- `{action:"validate", botType, text}` returns the same document shape for a draft,
  without writing it. `isOverride` describes the file on disk, not the draft.
- `{action:"save", id, input, text, expectedText}` returns the saved Bot. `input` is
  BotInput; a null `id` creates a bot, otherwise it edits that bot. The existing per-role
  override is atomically replaced, or removed when `text` equals the shipped default.
  Required-heading failures and stale `expectedText` return `invalid_input` without
  saving. A refused bot write restores the old override. Running snapshots stay unchanged.

The endpoint uses the same BotError shape/status mapping as Bot CRUD. Role contracts are
instructions, not changes to tool authorization.

## Bot records (2.1.6 foundation)

Bot CRUD persists one active Orchestrator and one active Architect in `tuic.sqlite3`.
On creation, an absent or empty `workingFolder` allocates a distinct
`bot-workspaces/<bot-id>` folder beside `tuic.sqlite3`; the returned record saves its
absolute path. Explicit values must name an existing absolute folder. An empty
folder on update is refused. Existing records keep their saved folder; legacy
records without a field keep their previous home default. Folder creation failure
rolls back the new bot record. Deletion never removes the working folder or its files.
Saved edits apply on the next connection launch, including resume. Live session
rotation retains the connection’s authority.
Only the form-facing Bot CRUD and contract-save endpoints accept this setting;
there is no agent or bot tool for it.

The record stores `id`, `name`, `botType` (`orchestrator` or `architect`), `harness`,
`runConfig` (the existing AgentRunConfig shape), `repositoryScope`, `workingFolder`, `notesFolder`,
`triggersPaused`, `contractVersion`, `permissionMode?`,
`currentSessionBinding`, backend-maintained `previousBindings`, and creation/update/deletion milliseconds.
`permissionMode` is `ask`, `edits`, `auto` or `full`; TUIC sets it on every ego, Codex and Claude
session of the bot. Creation without it stores `edits` for these programs. An update without it
keeps the stored value. It is absent for an older bot until its next start stores the mode of its
session; `Bot.permissionKept` is then `true` until the mode or the harness changes.
`Bot.deliveryLimits` maps canonical registered project paths to `{id, revision, publish?, review?}`
delivery pins. It is not part of `BotInput`: form replacement and rotation preserve
it, and deletion clears it. Only Owner can change it through `delivery_limit` and `delivery_publication`; see
[story delivery](../backend/workflows.md#plan-and-story-delivery-workflow).
Owner installation updates expose `updated_scripts` and the new publication in the
`delivery_limit` result without granting permission for that new revision. Owner
`start_delivery` inspection results also expose replaced script names. IPC and HTTP
return the same fields.
Scopes are `all_registered_read_write` for Orchestrator and `all_registered_read` for Architect;
these are engagement metadata, not enforced tool grants. Updating a binding appends the old non-null
binding to history. This API does not launch a bot. Create and update accept only the `ego`
harness; unsupported values return `invalid_input`. Existing unsupported records remain readable,
can be deleted, and can be repaired by updating the harness to `ego`.

The existing Hand to target projection includes `disabledReason: string | null` alongside
`disabled`. Agent profiles are disabled when the active Orchestrator is missing, paused, has a
persisted runtime fault, or has an invalid saved definition. Bot targets also require repository
coverage and their own readiness. An unstarted, valid bot is ready: opening the target menu does
not launch a session or record a refusal. These reasons are advisory; dispatch retains its own
repository coverage and runtime admission checks.

The shared bot workspace adds `settingsState: {hasLaunchSnapshot: boolean,
pendingSettings: string[], comparisonAvailable: boolean}`. Pending field names are limited to
`workspaceRoot`, `executable`, `arguments`, `environment`, `model`, `permissionMode`, and `engagement`; active launch
values are not returned. Engagement is compared as one snapshot, not parsed into notes or boundary
fields. Without a launch snapshot, the result is `false`, `[]`, `true`: the first launch will use
the saved definition. A malformed snapshot or unavailable comparison returns `true`, `[]`, `false`,
not a claim that saved settings are active. Reading this projection does not create workspace
folders, start sessions, save snapshots, or change bindings. It provides no apply/relaunch action.

| IPC command | HTTP twin | Input | Result |
|---|---|---|---|
| `create_bot` | `POST /bots` | IPC `{input: BotInput}`; HTTP body `BotInput` | Bot |
| `get_bot` | `GET /bots/{id}` | `id` | Bot, including deleted history |
| `list_bots` | `GET /bots?includeDeleted=false` | optional `includeDeleted` | Bot[]; active only by default |
| `update_bot` | `PUT /bots/{id}` | IPC `{id,input: BotInput}`; HTTP body `BotInput` | Bot; full replacement of editable fields |
| `delete_bot` | `DELETE /bots/{id}` | `id` | Soft-deleted Bot; retry preserves original deletion time |

Both transports return the same camel-case Bot fields and typed errors:
`{code:"type_exists",error:string,botType:"architect"|"orchestrator"}` (HTTP 409),
`{code:"not_found",error:string}` (404), `{code:"invalid_input",error:string}` (422), or
`{code:"store",error:string}` (500). Duplicate types are refused atomically, including
updates to an occupied type. A changed `harness` rotates an unpaused bot into a new session
of that program after the response: at once when the session is at rest, otherwise when its
turn ends. If the program cannot start, TUIC restores the previous `harness` and `runConfig`
and resumes the previous session. A bot that has a binding but was
never launched loses the binding to `previousBindings`, because nothing records which
program owns it. Deleted bots cannot be updated; a replacement may use their type.
Deleted history is retained for 30 days, then removed by the shared cleanup job.


Coded story, neutral workflow, and GitHub merge RPC errors include a `code` field beside the display `error` string. The corresponding desktop IPC commands use the same fields. Use `code` for control flow and `error` for display; not every refusal has a code.

App config reads (`GET /config` and `load_config`) can include the transient `config_recovery: { fields: string[], backup_path: string }` diagnostic after startup recovery. It names reset fields and the preserved original; it is never persisted.

### Bot engagement versions (2.1.6 launch foundation)

Existing session status responses expose the launch's pinned `engagement_contract`
object (`botId`, `botType`, `version`, `worker`) for PTY sessions. Existing ACP
connection snapshots expose optional `contractVersion`. These are transport-shared
metadata, not new endpoints or tool grants. See
[engagement contracts](../backend/engagement-contracts.md). The defaults contain generic role text only;
existing pinned snapshots and complete user overrides are unchanged.

## Workflow executor health

`GET /health` includes `workflow_executor: { state: "owned" | "standby" | "failed", diagnostic?: string }`.
`failed` includes the most recent startup diagnostic while the executor retries.
The server's `ok` field describes HTTP availability, not workflow ownership.
Workflow cancel keeps command-id idempotency but accepts a stale sequence;
other neutral commands still require the current sequence.

## Build identity

`GET /api/version` returns `version`, `git_hash` and `phone` in all builds. `phone` tells an
installed phone app whether it fits this host:

| Field | Meaning |
|---|---|
| `api` | Raised only by a change that an app of the previous number cannot read. A new field or event does not raise it |
| `min_app_api` | The oldest app number that this host still serves |
| `capabilities` | Names of features that an older host lacks. An app hides the control of an absent one. Empty today |

`protocol_version` on `/health` is for remote computers and has no relation to `phone`. The desktop
debug WebView also receives `window.__TUIC_DEV_BACKEND__` before frontend scripts:
`exe` (current executable), `build_exe` (original Cargo artifact when the copy
runner is used), `bridge_exe` (the used bridge build artifact, when present),
`started_at_ms` (application-entry Unix milliseconds), and `git_hash`.

Vite alone serves `GET /__tuic_backend_identity?backend=<URL-encoded launch JSON>`,
uncached. It returns `status` (`current`, `stale`, or `unavailable`), a dismissal
`key`, and, when available, `backend_id`, `tree_id`, and the checked input count.
It reads Cargo's final binary dep-info and compares mtimes. This development
endpoint is not part of the packaged HTTP server; release builds expose neither
the launch global nor the warning module.

Planner Ideas use the same `StoryAction` envelope as plans and stories: `add_idea {text,source?}`, `list_ideas`, and `update_idea {idea_id,text}`. IPC `story_action_command`, HTTP `POST /stories/action?path=<project>` (`{action:<StoryAction>,sessionId?:string}`), CLI `tuic story`, and MCP `workflow action=story input=<StoryAction>` share the Rust owner. Add/update return `{type:"idea",value:<camelCase Idea>}`; list returns `{type:"ideas",value:[...]}`. The project sets `repoPath`; list also includes global Ideas, while update requires project ownership. Source defaults to the bound session id or `local-api`. Text is trimmed to a nonblank maximum of 16000 characters; source is nonblank with a maximum of 256. Writes use the strict locked `notes.json` owner and publish payload-free `ideas-changed` on desktop and `/events` SSE. UI `save_notes(base,config)` / `PUT /config/notes` applies per-id and per-field intent instead of replacing stale arrays. See [Ideas through the planner](../user-guide/native-stories.md#ideas-through-the-planner).

Native plans have a stored `revision`. `update_plan` takes `plan_id`, `expected_revision`, and `patch` with optional `title` and `source`. At least one field is required. The shared service validates both fields and commits them with one revision increment in one transaction; stale revisions leave the plan unchanged. Existing records start at revision 1. A metadata change changes the workflow planning and verification fingerprints, including plans with no stories. Source prose stays in the external document; the update does not move or rewrite that file. Source-changing edits are refused with a user error while a plan coordinator/planner attempt is running, including an unbound attempt or a paused run. Finish the coordinator or cancel its run first. Title-only and unchanged-source edits remain allowed. The same action is available through MCP, HTTP, desktop IPC, and `tuic story`.

## Scoped plugin settings

`POST /api/plugins/{id}/settings` accepts the same tagged PluginAction body as IPC: describe, get, set, reset, patch. Get takes paths; writes take expectedRevision. It returns descriptors, a redacted snapshot or a commit reply. Errors are structured settings failures: 400 invalid path/value, 404 unloaded owner, 409 stale revision. Existing API authentication applies. No caller-selected target, store or file is accepted.

`POST /sessions/:id/queue` optionally accepts `expectedDraft`. It must match the tracked live composer and trim to `text`; the server clears that draft before using the existing ready-window queue. Preflight rejection writes nothing. A later error may have cleared the composer, so clients must report uncertainty and must not automatically retry this transfer.

## Request authentication and browser boundary

Every TCP request validates its Host and Origin before reaching a handler, including login, health and preflight requests. Unknown/missing/duplicate Host or foreign/opaque Origin returns 403. Allowed hosts are localhost, loopback/private IP literals, local interface IPs and the detected Tailscale FQDN. Allowed origins are the exact bundled WebView origins, Vite `http://127.0.0.1:1421`/`http://localhost:1421`, and the HTTP/HTTPS origin of the validated Host. Cross-site requests are rejected except for the explicit WebView/development origins.

Loopback HTTP connections (`127.0.0.1` and `::1`) need no credentials by default. Set `services.auth.require_local_auth` to `true` to require the existing `?token=...`, `tui-session` cookie or Basic Auth on local protected routes. The flag defaults to `false` when omitted and is read on each request. Non-loopback clients still require credentials. Native HTTP clients may omit Origin, but must send Host. Explicit credentials retain verified caller provenance; anonymous loopback admission does not mark a caller as credential-verified. Host/Origin and endpoint-specific access checks are unchanged. Login assets and valid preflight remain public; `GET /health` remains public on every TCP listener, desktop and headless, so a Remote Machines client can probe either before it authenticates. Local Unix socket and Windows named-pipe clients keep their existing IPC access.

HTML GET navigation to `/` and `/mobile` uses `/mobile/login` when credentials are missing and a password is configured. After login, `next` may return to `/` (including its query) or a mobile path. API calls and non-HTML requests keep the existing 401 Basic challenge.

## Native stories

`POST /stories/action?path=<project>` also accepts `{action:{action:"backend_status"}}`. It returns `{type:"backend_status",value:{backend,label,provenance,reason,availability,installation,version,error,generation}}`, including unavailable configuration. `{action:{action:"approve_connector",installation:"/resolved/install",expected_identity:"displayed-version:entry-sha256"}}` saves global installed-Wiz approval only for an authenticated human caller, not a managed session. It uses the same action service as IPC. See the story backend protocol for approval drift and detection rules.
`set_backend {backend:"native"|"automatic"|"wiz-stories"}` is also an authenticated-human-only shared action. Without an explicit selection or a usable connector command, automatic detection keeps a project on native if it has a non-archived native plan and no connector approval has ever been saved on this host. This includes plans whose stories are all done and missing connectors. The reason shows pending approval only when a connector identity is available; otherwise it shows the connector error. A saved approval, including a broken approval file, prevents this native continuity rule. Approved connectors and explicit selections keep precedence. Projects without non-archived native plans keep the usual detection behavior. Explicit native selection exposes retained records. Do not change backends during a workflow run: the neutral engine does not pin story backend identity. Approval compares the displayed `generation` (entry/version), not a full installation-tree digest.

Native stories expose `qa` for work that waits on manual checks. A criterion starts with `[MANUAL]`, or is marked through `set_criterion_manual {index,manual}`. Active work automatically enters QA when all unchecked criteria are manual; `submit_qa` explicitly requests that state. `reject_qa` returns QA to In progress; `approve` requires every criterion checked. QA keeps plans Active and dependencies blocked. All transitions retain expected-revision checks. See the [native stories guide](../user-guide/native-stories.md#manual-qa).

### Reversible native record archival

All native story transports share `archive_story`, `unarchive_story`, `archive_plan`, and `unarchive_plan`. Story actions take `story_id`; plan actions take `plan_id`. Each requires `expected_revision` and returns the updated record with its incremented `revision` and `archived` flag. Stale revisions fail without a write. Archival preserves status, criteria, dependencies, and child archive flags; it never deletes records or cascades to children.

`list_plans` and `list_stories` default to `archived: false`. Set `archived: true` to select archived records. The story filter combines with the other filters and is bound into pagination cursors. `filtered_plan_view` also accepts camel-case `filter.archived` (default false), which selects archived list ids and board columns without changing the active-plan state calculation. Direct reads remain available. Default plan views and workflow dispatch omit archived stories; archived plans and stories cannot start manual or workflow work. Restore the parent plan before starting its stories.

Both archive and restore refuse claimed stories and plans that contain a claimed story. Story archival also refuses any prerequisite that is not Done while an open dependent references it, including inside an archived plan. The refusal lists the dependent IDs and leaves the record and history unchanged. WontFix does not satisfy dependencies. Done prerequisites and unresolved stories with only closed dependents remain archivable. Adding a dependency to an archived unresolved story requires restoring it first; both dependency editors enforce this rule. Whole-plan archival does not change dependency readiness. An active or paused plan-root workflow owns the plan's story set. A story-root workflow owns its target and execution stories, not unrelated siblings. Cleanup of an owned story or its parent plan is refused until the run ends. The workflow writer lock remains held through the archive transaction, so a concurrent run cannot start between the ownership check and the write.

`story_archive_history` (`story_id`) and `plan_archive_history` (`plan_id`) return `{type:"archive_history",value:[{revision,archived,actor}]}` in revision order. Events commit atomically with the record and retain caller provenance. Existing status transition history remains separate. Consecutive archive-only revisions preserve accepted-work integration receipts; a work change or a moved canonical Git ref still invalidates them. Example: `tuic story '{"action":"archive_story","story_id":"<id>","expected_revision":1}' --project /absolute/project`.

`GET /stories/capabilities?path=<project>` returns the story capability descriptor of the project's backend, `{ "backend": "native" | "external:<adapter id>", "operations": { ... } }`, with one boolean per operation (without `path`: the native descriptor; an external adapter that cannot start answers 503, never the native descriptor); a plain `true` comes from a backend older than the story backend port and is treated as outdated. The frontend refreshes capabilities on dialog opening, project/backend refresh and repository revisions, recognizes a missing route by HTTP 404, and preserves other HTTP failures as errors.

`POST /stories/action?path=<absolute-project>` accepts `{ "action": StoryAction, "sessionId"?: string }` and returns a tagged `StoryReply` (`{type, value}`). `StoryAction` uses a snake-case `action` discriminator: `create_plan`, `list_plans`, `list_plan_sources`, `add_plan_source`, `get_plan`, `plan_state`, `plan_view`, `filtered_plan_view`, `create_story`, `update_story`, `list_stories`, `get_story`, `transition_history`, `add_dependency`, `remove_dependency`, `claim`, or `transition`. Create-story input uses the shared camel-case `NewStory` fields. `create_plan` takes `title` and `source`; `add_plan_source` takes a local document `source` and derives its title from front matter or the first heading. `list_plan_sources` reads top-level Markdown files in `plans/` and `.claude/plans/`, so a new file appears on the next call. It returns `{type:"plan_sources",value:[{title,source}]}`. `get_plan`, `plan_state`, `plan_view`, and `list_stories` take `plan_id`; `get_story` and `transition_history` take `story_id`; `claim` takes `story_id` and `expected_revision`; `transition` also takes a `command`; both dependency actions take `story_id`, `dependency_id`, and `expected_revision`. `transition_history` returns committed transitions with their resulting revisions, commands, and actor provenance.

`add_plan_source` reuses an active plan with the same source. If only an archived plan matches, it returns an error that identifies the plan and gives explicit restore instructions; it does not create another record or change archive state.

Story transition provenance comes from host-validated credentials: desktop IPC and credential-authenticated HTTP record `human`; sessionless local HTTP records `local_api`. Managed calls record their session identity, including when the claiming session approves its own story. Actor identity never restricts actions; state, revision, project and claim-conflict rules remain enforced.

`plan_view` returns `{type:"plan_view",value:{stories,state,wontFixCount,allCancelled,visibleStoryIds,columns}}`. Each story in `stories` includes a read-only `abandoned` boolean, derived from whether that story or any dependency reachable from it is WontFix. The summary and state are derived from the same read; no abandonment flag is persisted.

`list_stories` accepts optional snake-case `state` (a native story status), `priority` (1–3), and `story_type` (feature, fix, refactor, chore, task). Filters combine with AND; omitted filters match all values, including untyped records. The type filter reads persisted `storyType`, not origin. With no `limit`, the reply remains the complete filtered `{type:"stories",value:Story[]}` in ascending id order. A `limit` of 1–100 opts into keyset pagination; `next_cursor` is an optional sibling of `value` and is absent on the final page. Send it as `cursor` with a limit and the same plan and filters. Cursors are versioned, limited to 1024 bytes, and rejected for another plan/query; invalid priority, limit, or cursor values return HTTP 422 user errors. Page size may change between requests. These are live reads, not retained snapshots: changes at or before an already consumed id require starting again without a cursor. Internal workflow dispatch still reads the full plan and retains priority/id ordering. Archive filtering uses the `archived` flag described below.

`project_story_view` takes `archived_plans` (default false) and a camel-case `filter` with the same fields and defaults as `filtered_plan_view`. It returns `{type:"project_story_view",value:{stories,visibleStoryIds,columns}}` across every plan in the envelope project and selected plan archive scope. `archived_plans:true` selects archived plans only; `filter.archived:true` independently selects archived stories. Full records remain available for detail and dependency reads; only display ids and columns are filtered. The reply has no combined plan state. For a bot caller over MCP, the value also has `openQuestions` (`{id,bot,question,options,project?,createdMs}`, oldest first): the unanswered questions of every bot, without delivery permission requests of other projects. An ordinary question records no project, so it has no `project` field. The shared StoryAction service exposes this action through IPC, HTTP, MCP and CLI.

`filtered_plan_view` takes `plan_id` and a camel-case `filter`: `{visibility:"all"|"open"|"closed",storyType?:"feature"|"fix"|"refactor"|"chore"|"task"|null,untypedOnly?:boolean}`. Defaults are all statuses and all types. Open excludes only `done` and `wont_fix`; closed includes those two states. `untypedOnly:true` cannot be combined with a non-null `storyType`. The reply is the same `plan_view` shape. Full `stories` and plan summary remain unfiltered for detail and dependency reads; `visibleStoryIds` and `columns:[{status,storyIds}]` are the Rust-owned display projection. The unfiltered action supplies the all-stories projection. Creation input and stored story JSON accept optional `storyType`; omitted historical values stay absent and untyped. No database migration assigns a type.

`GET /stories/capabilities` also exposes additive `operations.story_edits`:
`{title,priority,problem,criteria_add,single_change}`. `update_story` remains the
legacy aggregate flag (native true; external `apply && set_fields`). For a
restricted external adapter, the shared update action accepts one supported
metadata field or one appended criterion only, never a split multi-op save;
unsupported patches refuse with zero applies. Dedicated dependency actions are
separate. Native behavior is unchanged. External multi-operation saves require
`set_fields_multiple:true`; `set_fields:true` alone does not permit them, and
the existing multi-op sequence is not atomic. See the [protocol mapping](../backend/story-backend-protocol.md).

Native `update_story` takes `story_id`, `expected_revision`, and a camel-case `patch`. Omitted fields stay unchanged. The patch accepts `title`, `priority` (1–3), `fileScope`, `origin` (including a plan step), nullable `storyType` (`feature`, `fix`, `refactor`, `chore`, `task`), optional `problem` and `risk` (`low`, `medium`, `high`), ordered `criteria`, and the final `dependencies` set. Null clears `storyType`, `problem` or `risk`; old story records default both to absent. Unknown fields, invalid values, cross-plan dependencies, duplicates, cycles and stale revisions are rejected without partial story writes. Only unclaimed Backlog/Ready stories without active or paused workflow ownership can be amended. Unique byte-identical criteria retain their checks after reorder; changed, new or ambiguous duplicate criteria become unchecked. A priority-only patch preserves all checks. Dependency changes recompute readiness. Planning and execution fingerprints include the amended requirements/revision, so existing evidence cannot certify changed work.

`summary` returns `{type:"summary",value:{activePlans,ready,inProgress,qa,done,total}}` for the project: plans whose derived state is active, and over their stories those `in_progress`, those waiting in `qa`, those `done`, and all except `wont_fix` and abandoned ones. The Plans and Stories toolbar button reads it; it is also available over IPC through `story_action_command`.

The project path is resolved to its canonical owner, so a managed worktree shares its parent project's plans. Unknown action and create-story fields are rejected. Claim requires a live PTY session in that project. `transition` accepts the `start_manual` command to begin a Ready story without a terminal. Actor identity is tracking only; managed, local API and human callers use the same transition rules. `remove_dependency` accepts only a Backlog dependent with a direct WontFix prerequisite; it returns the revised story, Ready only when all remaining prerequisites are Done. WontFix never satisfies dependencies. A nonempty plan with only Done/WontFix stories has `plan_state: done`, while an empty plan is `draft`. Reads and writes verify the stored plan's project; a story ID alone grants no cross-project access. Revisions are required for mutations to detect stale clients. The same service backs desktop IPC and MCP. There is no import or export endpoint.

## Project Progress

Eight `POST` routes and one `GET` route, all with normal route authentication.
The mobile PWA uses `GET /progress/projects` to discover journal projects,
newest activity first. The `POST` routes other than `/progress/recent` and `/progress/flow/detail`
require an explicit `path` query naming a registered project.

| Route | Body | Response |
|---|---|---|
| `/progress/report` | `{ type, text, step? }`, `type` is `done` or `blocked` | `{ id }` |
| `/progress/reply` | `{ entryId, requestId, text? or answer? }` | `{ entryId, requestId, delivery: "queued" or "delivered" }` |
| `/progress/list` | `{ progressOnly?, blockedOnly?, ptyId?, limit?, cursor? }` | `{ project, entries, total, nextCursor, ptyIds, lastViewedMs? }` |
| `GET /progress/projects` | none | Array of project paths with journal entries, newest first |
| `/progress/recent` | `{ kind?, unreadOnly?, limit?, cursor?, inbox? }` | Array of entries with `unread`, newest first across projects |
| `/progress/delete` | `{ ids }` | `{ deleted }` |
| `/progress/viewed?ptyId=<id>` | none | `{ lastViewedMs }` |
| `/progress/flow` | `{ ptyId? }` | `ProgressFlow` |
| `/progress/flow/detail` | `{ ptyId, agentId, part }`, `part` is `prompt` or `report` | `{ text }` |

`POST /progress/recent` requires Owner access. Set `inbox: true` to replace the kind filter with completed work, answers, untargeted messages and answered yes/no requests. The latter return as `question` with the choice in the text when available. Page backwards with the oldest returned ID as `cursor`. The `unread` field and `unreadOnly` use the project Progress view, not the device-local Inbox dots.

`POST /progress/reply?path=<project>` matches IPC `progress_reply(project,input)`.
Exactly one nonempty text or boolean answer is required. Boolean answers require
stored `question: {kind:"yes_no"}` metadata. The backend uses the report's stored
author and normal peer-mail delivery, never the focused terminal. Reuse
`requestId` for an identical retry; use a new ID for a new text comment. A binary
question accepts one answer. Unknown or closed authors return an error instead
of selecting another recipient. `queued` means inbox acceptance; `delivered`
means the existing wake/delivery path accepted it, not that the agent read it.
List entries can include `question`, `replyTargetAvailable` and `answered`.

Unknown fields are rejected. `text` is capped at 500 characters and `step` at 80.
All Progress entry kinds redact secret-shaped text and step fields before
storage; agent and target names are redacted and capped at 80 characters.
Omit `ptyId` on `/progress/viewed` to mark the repository aggregate; supply it
to mark one PTY. Each scope keeps a separate last-visit timestamp.
`intent` is a valid entry *kind* but not a reportable one — TUIC writes those
itself from the agent's `intent:` marker, and `/progress/report` refuses one.

`ptyId` selects one PTY; omitting it returns the repository aggregate. Each
entry includes `ptyId` when TUIC knows its source. Older entries and direct
IPC/HTTP reports have no PTY ID and remain visible in the aggregate. `ptyIds`
lists the 32 most recently active PTYs with stored history, including closed PTYs;
older PTYs' entries stay in the aggregate. The list is
newest-first in pages of 8 entries by default. `limit` is clamped to 1–100;
`total` counts entries matching the filters before the cursor, and `nextCursor`
is `null` after the last page. Pass it back as `cursor` to read older entries.
There is no revision: the journal is append-only, so an entry is written once
and either kept or deleted. The one exception is a host-written `intent` that
repeats that PTY's newest intent (same text, same agent): it returns the
existing entry, because a screen repaint is not a new intent. `delete` is scoped
to the project in the query, so one project cannot delete another project's row
by id.

Recorded entries are published as `progress-recorded` on `/events` with
`{ entry }` as the payload.

`delegated` and `message` are host-written like `intent`. TUIC writes a
`delegated` entry when a terminal runs `agent action=spawn` and a `message`
entry when it runs `agent action=send` to a peer that has a terminal. The entry
is attributed to the sender's PTY and adds `targetPtyId` and `targetName`. Its
text is the prompt or message, redacted first and then cut to 500 characters;
the full text is not stored. `/progress/report` refuses both kinds.

`/progress/flow` draws the journal as a delegation sequence. All ordering,
joining and redaction happen in Rust:

```
ProgressFlow = {
  project, truncated,                    // truncated: journal > 500 entries
  warnings: ["<terminal title>: exact Claude transcript not found, its subagents are not shown"],
  participants: [{ id, kind: "terminal"|"subagent", title, agentType?,
                   state: "busy"|"idle"|"awaiting"|"closed"|"running"|"done"|"interrupted",
                   parent?, intent?, toolCalls, ptyId, agentId? }],
  events: [{ id, kind: "intent"|"done"|"blocked"|"delegated"|"message"
                  |"subagent_spawn"|"subagent_return",
             from, to?, summary, text?, detail?: { ptyId, agentId, part },
             step?, atMs }]              // oldest first
}
```

A terminal is a participant when it wrote an entry or was the target of one. A
subagent id is `<ptyId>/<agentId>`. Participants come parents first. A child's
`done`/`blocked` has `to` set to the terminal that delegated to it; without a
parent, `to` is absent and the event is a note on its own column. Subagent
spawns and returns are read from the Claude transcripts of open terminals only.
`warnings` lists terminals without an exact transcript binding. Only their transcript
lanes are omitted; journal events and other terminals remain in the response.
With `ptyId`, only terminals in the scoped flow are listed.
The list is empty when every transcript binding is available.
`summary` is redacted and at most 200 characters. `text` is the whole redacted
journal text, present only when the summary is shorter. `detail` marks a
subagent arrow whose full prompt or report must be fetched from
`/progress/flow/detail`; that route looks `ptyId` up in `AppState` and compares
`agentId` with the subagents listed on disk, so neither value can reach a path.
An event `id` is stable across reads (`entry:<journal id>`, or
`<ptyId>/<agentId>:spawn` / `:return`); key client state by it, never by
position. Past 64 subagents per terminal, the newest are kept plus every one
still running. Both routes run on the blocking pool.
With `ptyId`, the flow keeps that terminal, its direct parent and its direct
children.

REST API served by the Axum HTTP server when MCP server is enabled. All Tauri commands are accessible as HTTP endpoints.

`progressOnly: true` selects only `intent`, `done`, and `blocked` before counting and pagination. It intersects with `blockedOnly` and `ptyId`; omitted or false keeps all five kinds. The mobile list enables it by default. Flow is not filtered.

## Base URL

- **Local (Unix socket):** `<config_dir>/mcp.sock` — always started on macOS/Linux. No auth, MCP always enabled. Used by the local MCP bridge binary.
- **Remote (TCP):** `http://<host>:{remote_access_port}` — only started when remote access is enabled in settings. HTTP Basic Auth required.

## Authentication

- **MCP mode (localhost):** No authentication
- **Remote access mode:** HTTP Basic Auth with configured username/password, or
  the `?token=` session token the QR code embeds.

Both halves of the credential pair are required: `validate_basic_auth`
(`mcp_http/auth.rs`) reports `NotConfigured` when either the username or the
password hash is empty, and the server then answers **every** Basic Auth attempt
with `401` and the body `Scan the QR code or authenticate with Basic Auth` — the
same response a request with no `Authorization` header gets. A 401 carrying that
body while credentials were sent means the pair is incomplete, not wrong.

### `GET /api/auth/session-token`

Trades an authenticated Basic Auth call for the running session token:

```json
{ "token": "b0b9…" }
```

It is in `shared_routes()`, not the desktop router, on purpose — the daemon
`run_remote` starts builds `build_remote_router`, so a route registered only in
`build_router` would 404 on the one server that needs it.

This is how a client escapes header-only Basic Auth. A WebSocket upgrade cannot
carry an `Authorization` header, and with `remote_auth` on the server answers
`Access-Control-Allow-Origin: *`, which forbids credentialed cookies; `?token=`
is the only credential HTTP, WS and SSE can all carry. `503` means the server
has no session token configured.

`tuic-remote` generates its token on the first start and stores it in the
credential vault like the desktop does, so a restart keeps the token and every
paired phone stays logged in. A host with no usable vault falls back to a token
that lives for one run (logged as a warning); a client re-fetches the token on
every connect either way.

### Session cookie

A successful login (QR token, Basic Auth or the form below) sets the
`tui-session` cookie. It is **sliding**: every authenticated request re-issues
it with a fresh `Max-Age`, so a device in use never expires. The lifetime is
`services.auth.session_token_duration_secs`, **30 days** (2592000) by default —
the longest a device may sit unused before it must log in again. Rotating the
session token logs every device out.

### Mobile login form: `/mobile/login` and `POST /auth/login`

A page navigation of the mobile app (`GET /mobile`, `/mobile/*`, `Accept:
text/html`) without a valid session is redirected (`302`) to
`/mobile/login?next=<path>` when a username and password are configured. An iOS
home-screen app never shows the native Basic dialog, so the in-app form is the
only way back in. Every other unauthenticated request keeps the `401` +
`WWW-Authenticate: Basic` contract, and so does a navigation when no password is
configured.

Public without a session: `GET /mobile/login`, `GET /mobile-login.js` and
`POST /auth/login` (nothing else).

```
POST /auth/login
Content-Type: application/json
{ "username": "…", "password": "…", "next": "/mobile/session/a" }
```

- `200 {"ok":true,"next":"/mobile/session/a"}` + `Set-Cookie: tui-session=…`.
  `next` is returned only if it is inside `/mobile`, otherwise `/mobile`.
- `401` wrong credentials or no password configured; no `WWW-Authenticate`.
- `403` cross-origin: `Sec-Fetch-Site` must be `same-origin`, or, when the
  browser sends none (plain HTTP on a LAN address), `Origin` must match `Host`.
- `415` not `application/json`; `400` malformed body; `413` body over 4 KiB.
- `429` + `Retry-After`: the per-IP failure budget is spent. The body is
  `{"error":"…"}`; `error` names the wait and the QR
  recovery, and the login page shows it. The Basic fallback answers the same
  text as a plain body.

**Lockout and recovery.** At most `services.auth.auth_rate_limit_max` (default
5) new credentials per IP reach bcrypt in each
`services.auth.auth_rate_limit_window_secs` window (default 300 s; `0` max turns
the limit off). A repeat of a cached wrong credential answers `401` and spends
nothing. Once the budget is spent, every new credential gets `429`, the correct
password included, until the window ends. The QR `?token=` and the session
cookie are checked before admission, so they still sign in, and a QR sign-in
clears the IP's budget. A wrong token is a plain `401` and opens no extra
budget.

Credentials are checked by the same code as the Basic fallback (per-IP rate
limit, failed-credential cache, bcrypt on a blocking thread), so form and Basic
failures spend one shared budget. The service worker never caches
`/mobile/login` or a non-200 response as the offline shell.

## Server Limits

Both the desktop and remote routers apply request bounds
(`with_server_limits` in `mcp_http/mod.rs`):

- **`408 Request Timeout`** — a handler that has not produced a response within
  301 s is cut off. This includes slow worktree creation with warm build artifacts
  while still bounding a wedged handler. 301 s is a deliberate 1 s margin above
  `ui action=confirm`'s own 300 s answer window, so that handler's own timeout
  body always wins the race instead of a bare 408 (`docs/backend/mcp-http.md` →
  "Server Limits"). SSE (`/events`) and WebSocket endpoints return their
  headers immediately and then stream for as long as they like, unaffected.
  Streamed `/fs/upload-copy` uses a 30 s idle deadline per body chunk instead
  of this total response deadline. A separate 17-minute total receive budget
  also prevents trickling clients from retaining an upload slot.
- **`413 Payload Too Large`** — a request body over 2 MB is refused rather than
  buffered. Exceptions: `/fs/write` and `/fs/write-external` accept up to the
  twice the editor large-file cap plus 64 KiB (500 MiB + 64 KiB; JSON escaping can double the text) so the remote editor can
  save any file it opens; `/fs/write-if-unchanged` keeps 2 MB.

See [`docs/backend/mcp-http.md`](../backend/mcp-http.md) → "Server Limits" for
the rationale and the tests that pin both.

## Unknown Paths

The desktop server also serves the frontend, so any path that matches no route
falls through to a catch-all. That catch-all splits on the first path segment:

- **API path** — the first segment is one of `agent`, `agents`, `ai`, `api`,
  `attachments`, `audio`, `claude`, `codex`, `config`, `debug`, `diagnostics`, `dictation`,
  `events`, `exec`, `fs`, `generators`, `github`, `health`, `logs`, `mcp`,
  `metrics`, `plugins`, `process`, `prompt`, `registry`, `repo`, `sessions`,
  `stats`, `system`, `tasks`, `terminal`, `tunnels`, `watchers`, `worktrees`. The
  response is `404` with `{ "error": "no such endpoint: /<path>" }`.
- **Anything else** — a deep link such as `/settings` or `/mobile/session/<id>`.
  The response is `200` with the SPA shell (`index.html`, or `mobile.html` under
  `/mobile`), so client-side routing takes over.

A registered path called with the wrong method still returns `405`, not `404`.
The catch-all is the router's fallback, so it answers on **every** method: an
unregistered path returns `404` whether it was reached with `GET`, `POST` or
anything else. It used to be a `GET`-only route, which made any non-`GET` call
to a path that does not exist answer `405` — a reply that claims the path is
real. The parity gate below depends on telling those two apart.

Without this split an unregistered API path answered `200` with HTML, which the
client read as success and then failed to parse as a command result — every
missing route looked like a malformed response. The prefix list is checked
against the registered routes by a test, so a new route family cannot silently
drop back to the HTML answer.

The `tuic-remote` daemon embeds no frontend and has no catch-all: unknown paths
there return a bare `404`.

## Route Parity Gate

Every `COMMAND_TABLE` entry in `src/transport/commandTable.ts` must resolve to a registered
route. Two tests enforce it, one per language:

1. `src/__tests__/transport.test.ts` executes every mapper and snapshots the
   resulting paths to `src-tauri/src/mcp_http/command_table_paths.txt`.
2. `mcp_http::tests::command_table_paths_all_hit_a_registered_route` reads that
   file and `PATCH`-probes each path against `build_router`. `PATCH` is used
   because no route accepts it, so a registered path answers `405` without
   running its handler, while an unregistered one falls through to the
   catch-all. A `404` or an HTML body fails the test.

Adding a command therefore fails the Vitest half first (stale snapshot).
Regenerate with:

```bash
pnpm vitest run src/__tests__/transport.test.ts -u
```

If the route was never registered, the Rust half then fails. Both run in
`make check`. The gate proves the **path** exists, not that it accepts the
method the table declares — probing the declared method would execute the
handler, which is what the technique avoids.

`INTENTIONALLY_UNMAPPED` commands never enter the snapshot: they are not
`COMMAND_TABLE` entries, and the Vitest half asserts the two sets stay disjoint.

A separate test in `transport.test.ts` checks that every desktop Tauri command,
including renamed and feature-gated entries, has exactly one TypeScript dispatch
class: mapper, host-only, or dedicated WebSocket. The browser-only `answer_yes_no`,
`detect_agents`, `submit_agent_reply` and `spawn_agent` mapper keys are explicit exceptions. The test executes
mappers and compares their HTTP methods and paths (including both methods for
config defaults and GitHub diagnostics) and WebSocket upgrade paths against
literal Axum registrations in the desktop router. It ignores query strings and
normalizes route parameters. This source check does not invoke handlers, assert
argument or response parity, include headless-only routes, or require unrelated
HTTP endpoints to have Tauri equivalents. The existing runtime path probe still
checks that the router actually mounts the mapped paths.

## Session Endpoints

### List Sessions

```
GET /sessions
```

Session rows include optional `child_pid`: the live PTY child PID, not the foreground agent leaf. It is omitted when unavailable or exited. `list_active_sessions` returns the same field over desktop IPC; mirrored rows retain their owning `connection_id`.

Returns array of active session info (ID, cwd, worktree path, branch,
`display_name`, `display_name_is_custom`, `display_name_from_spawn`,
`is_remote`, optional `pty_description`, optional terminal `alias`, optional
`parent_session`, optional `tuic_session`, and nested state). The
`alias` field is the only record of a tab's alias after a WebView reload, because
`term-alias-assigned` fires once, at spawn; `parent_session` is the same for the
sub-agent tag, which `session-created` publishes once. It holds only a resolved
parent, never a `pending-mcp:` placeholder.
`tuic_session` identifies the live agent bound to this PTY, which may differ from
`session_id`; clients use it to name a spawned child's parent. It is omitted
when no live identity is bound. `display_name_from_spawn` is true when
`agent action=spawn` named the session and no user rename has replaced it; a
non-custom name synced back from an OSC or intent title does not set it. The
origin fields let browser and desktop clients preserve manual-title protection
and remote-completion muting across reconnects. For detected agents,
`state.agent_state` distinguishes PTY
silence (`idle`) from explicit protocol completion (`completed`); the latter
requires a parsed `suggest: [ ... ]` marker. Other values are `starting`,
`working`, and `awaiting_input`. `state.background_work` is true when meaningful
non-helper descendants keep autonomous work alive despite an input-ready
terminal (`state.shell_state == "idle"`).

Sessions running on a **connected remote machine** are in this list too, each
with `connection_id` naming the connection that owns it; a local row has no such
field (#791-055e). The rows come from `remote_mirror.rs`, which reads the remote
daemon's own `GET /sessions` and then follows its `/events`. The Tauri command
`list_active_sessions` answers with the same rows, from the same builder.

### Create Session

```
POST /sessions
Content-Type: application/json

{
  "rows": 24,
  "cols": 80,
  "shell": "/bin/zsh",    // optional
  "cwd": "/path/to/dir",  // optional
  "alias": "tu-1"         // optional — reclaim a persisted alias
}
```

Returns `{ "session_id": "..." }`.

When `cwd` is missing or names a file, the server returns `400` with `{ "error": "Working directory ..." }` before registering a PTY session.

`alias` lets a client restore the short address a tab had before a restart. The server
honours it only when it still has the `<prefix>-<number>` shape and no live session
holds it, and then raises the per-prefix counter past that number so the next
auto-assigned alias cannot collide. Anything else is ignored and the session receives a
freshly minted alias.

### Create Session with Worktree

```
POST /sessions/worktree
Content-Type: application/json

{ "pty_config": { ... }, "worktree_config": { ... } }
```

Creates a git worktree and a PTY session in one call.

### Spawn Agent Session

```
POST /sessions/agent
Content-Type: application/json

{ "agent_type": "codex", "prompt": "Fix the bug", "args": ["resume"] }
```

Spawns an AI agent in a PTY session. The request is flat; browser transport sends
only the HTTP spawn fields from the desktop `pty_config` and `agent_config` objects.
It uses `agent_config.cwd` when present, otherwise `pty_config.cwd`. Desktop-only
PTY fields such as `shell`, `tuic_session`, and `alias` are omitted. The optional
`env` map and `model` string use the same field names as desktop IPC spawn. By default,
supported interactive CLIs use native scrollback according to the agent's
`prevent_alt_screen` setting.
The child receives its own `TUIC_SESSION`, equal to the returned `session_id`,
and `GET /sessions` exposes that identity as `tuic_session` immediately.

### Write to Session

```
POST /sessions/:id/write
Content-Type: application/json

{ "data": "ls -la\n" }
```

`/write` and `/write-parts` accept optional `expected_choice_signature`: JSON of
`[dialog_id, title, selection_mode, dismiss_key, [[key, label], ...]]` (absent fields are null).
`choice_prompt.dialog_id` identifies one opened dialog; a clear followed by a new opening
assigns another id, even when a partial repaint caused the clear. The id also changes when
`choice_prompt.command` arrives, changes or goes away, because an approval that directly
replaces another one can have the same title and options. Treat the id as opaque. The phone fallback uses
its existing native request id. The live prompt is checked once under the writer lock
before the first part; a mismatch returns `{"error":"choice_changed"}` without writing bytes. The digit of a
Claude text row that is selected already returns `{"error":"choice_already_open"}`, also
without writing bytes: the dialog stays open.
Highlight movement does not change the signature. Desktop and phone native answers send
the `key` of the tapped option as the only part of one guarded `/write-parts` request. The
host writes that key, or arrows from the row that the live screen shows as selected and the
key that confirms, when the agent does not take the option's own key. It returns
`choice_changed` without writing bytes when the live dialog is not the stored one, and also
for a guarded answer that starts with arrows. Only the Submit row of a Claude checkbox form
is still sent as Downs and Enter. Omitting the signature preserves raw writes.
Guarded answers are never coalesced with unrelated keystrokes.

Both also accept optional `composer_text: true`: the input is text that a person typed in
a composer, or the Enter that sends it. While a dialog would take that text as keys (see
`/submit`), the host writes nothing and returns HTTP 409 with `reason: "selection_required"`
and its text in `error`, because that Enter would confirm the selected option. Keys that a
person chose, such as the arrows and Enter of the phone key bar, are sent without it. A batch
is marked when any of its parts is composer text. Only browser and phone clients send it.

Raw `/write` and `/write-parts` calls leave the runtime thread free and return
an error after two seconds if PTY input has not finished. Delivery is uncertain:
a started kernel write may still complete, so clients must not automatically
resend the data. WebSocket input uses the same bound and closes the connection
on a write error. Session close bypasses the writer and can terminate a blocked
session.

### Forward MCP Session Input

```
POST /sessions/:id/mcp-input
Content-Type: application/json

{ "input": "echo $HOME", "special_key": "enter", "wait_ms": 5000 }
```

The owning host runs MCP `session action=input` for a desktop that routes a
remote session to it. The body holds the MCP arguments; the host sets `action`
and `session_id` itself. It returns the native result: `{ "ok": true }`, the `wait_ms`
read (`output`, `settled`, `truncated`), or `{ "error": ... }`. Unlike raw
`/write`, the special key, agent input framing and `pty_description` keep their
MCP meaning.

### Submit One Managed-Agent Reply

```
POST /sessions/:id/submit
Content-Type: application/json

{ "input": "Please wait for my approval", "idempotency_key": "phone-generated-id" }
```

Authenticated browser/PWA counterpart of `session action=submit`. Phone callers use a stable
`idempotency_key` across retries. The optional revision-checked composer operation below
replaces or submits a known native draft without trusting a client-saved baseline. Without
that operation the host requires an empty composer. It checks the managed agent,
writes the whole reply and Enter atomically,
and returns the same submission receipt. An explicit human reply can answer an
`awaiting_input` session even while its shell is busy. Otherwise confirmed idle is
required. A recognized picker returns `selection_required`: use its answer controls
instead of submitting prose. When the text names exactly one option, by its key or its
label, or as a plain yes or no, the refusal also has
`option: { "dialog_id": "…", "key": "…" }`. Nothing is written: the client answers with
that key through `/write-parts` and its `expected_choice_signature`, and only when it still
shows the dialog that it showed when the person began to type the text. `dialog_id` alone does not
prove that, because a dialog without a known command that directly replaces another one keeps it. There is no
`option` when one key does not answer the dialog. "Yes" never means an option that also allows later
requests. The text field of a Claude question ("Type something else") takes a reply only
while its row is selected on the live screen. A wait without a question text returns
`selection_required` too, because no reader could read the question and it can be an option
list; the exception is a question that the program describes as text without options. An open
startup dialog, for example a folder, hook or model question, returns the same reason,
because the Enter of the reply would confirm its selected option; use the terminal keys
there. A startup screen that TUIC does not know accepts a reply only when it shows no
option list. A closed session returns
HTTP 404 with `submitted: false` and `reason: "session_not_found"`; another
rejection returns HTTP 409 and its precise `reason`. A successful write can
still have `acknowledged: false`: the client must not retry blindly. While a
question is awaiting human input, a human reply can pass queued automated messages;
behind a native dialog those messages remain parked until it clears. The mobile client shows
the returned `detail` on refusal and keeps the draft. Foreground ownership,
unfinished drafts and uncertain prior writes still block submission. Automated
`session action=submit` may answer confirmed-idle conversational questions,
including `progress blocked` reports, but cannot answer native dialogs. Native
refusals include `prompt_kind`: `choice`, `approval`, `free_text`, or `question`.
The human HTTP reply path retains its busy-question behavior. A revision-checked phone
`reply` for a declared question is accepted into the existing user queue when its owner
is busy and no native dialog owns input. This also covers a phone that still shows the
old awaiting snapshot. A parked reply returns `status: "queued"`, `submitted: true`,
`accepted: true`, `typed: false`, `acknowledged: false` and the `queued` count. This is
queue acceptance, not agent acknowledgement. The phone refreshes the queue instead of
showing an unacknowledged-turn warning. Each user entry retains the question identity for
settlement. Only an explicit queued `reply` waits for that exact declared question; an
ordinary `queue` message is never held by a question. While a different question is open,
the old answer stays visible with `held_reason: "question_changed"` and cannot use Send now.
It does not block a new submission. If no question is open, it can drain as ordinary input. A confirmed delivery settles that question and its journal row. A partial native draft, an unknown
composer or a changed revision is still refused without writing or queueing the text.
Only an explicit declared `question: { "kind": "yes_no" }` offers Yes and No; plain blocked
reports take free text. Native dialog answer controls keep their existing behavior.

### Answer Yes or No

```
POST /sessions/:id/answer
Content-Type: application/json

{ "yes": true }
```

The Yes and No keys of the phone. The host reads the live screen. In a dialog it moves
the selection with one arrow at a time to the row that means the answer, waits until the
screen shows that row as selected for 300 ms, and then sends Enter. A question without a
dialog gets `y` or `n` and Enter. An idle declared `yes_no` question uses the framed
human reply path with `Yes` or `No` and settles the declared question and its journal row.
A stale tap while that owner is busy is refused without writing or queueing an answer.
The reply is `{ "submitted": true }` once the keys are written.

When the screen does not prove which row Enter would confirm, for example because the
labels do not say yes or no, the host sends no Enter and returns HTTP 409 with
`submitted: false`, a `reason` of `/submit` (`selection_required` or `agent_not_ready`) and
its text in `error`. A closed session returns HTTP 404 with `session_not_found`. Do not
retry after a lost response: the answer can already be given, and the next dialog would
get the second one. This route is for browser and phone clients only.

### Write Several Inputs at Once

```
POST /sessions/:id/write-parts
Content-Type: application/json

{ "parts": ["/", "help", "\r"] }
```

One round trip and one PTY writer lock for the whole batch, but the parts stay
separate: the backend applies its post-write bookkeeping once per part. This is
**not** the same as joining them into `/write` — that bookkeeping reads each part
as one keystroke, so a lone `/` opens slash mode and an exact option key answers
a choice prompt, and a joined payload matches neither. The transport uses this
route when keystrokes arrive while an earlier write is still in flight; a
solitary keystroke keeps the plain `/write` route.

### Queue a Command for the Next Idle Window

```
POST /sessions/:id/queue
Content-Type: application/json

{ "text": "run the tests", "idempotencyKey": "bg-job-1" }
                                  -> { "accepted": true, "typed": false, "queued": 2 }

GET /sessions/:id/queue            -> [ { "id": 7, "text": "run the tests", "kind": "user_command", "send_now": "interrupt" } ]

DELETE /sessions/:id/queue         -> 2   (commands dropped)

DELETE /sessions/:id/queue/:cmdId  -> true  (false when it already drained)
POST /sessions/:id/queue/:cmdId/send-now -> true (false when already claimed)

```

The explicit `send-now` action instead forces the selected item through the shared Claude Code, Codex and ego steer flow: Escape, confirmed idle (up to ten seconds), then full-text submission ahead of ordinary queued mail. It never uses busy Enter or backgrounds a running tool. A refusal restores an unwritten queued item; an uncertain write is not retried.

Hands the text to the same idle gate peer messages use instead of typing it now:
submitted immediately when the agent is idle (`typed: true`, `queued: 0`),
otherwise parked until the agent's next busy→idle transition, so a running turn
is never steered. User commands and peer messages share one typed FIFO and are
submitted one per idle window in backend acceptance order (a run of hands-free
voice entries at the head is joined into one submission). `queued`,
`state.queued_commands`, and `DELETE` count or remove only user commands;
clearing Compose commands never deletes pending peer/orchestrator delivery.

Automatic background completions additionally send `automaticCompletionOrigin`,
using `state.background_wake_origin` from the originating session's launch-time
`GET /sessions` row. A native user stop revokes that origin permanently, including
across later explicit turns. The queue checks origin at arrival, flush and the
serialized PTY write. A stale origin returns `accepted: true`, `typed: false`,
`retained: true`: keep the log and receipt; do not retry through mail or restore a
suspended session. Ordinary explicit commands omit this field and stay valid.
When a completion is next in the queue, all completions that wait for the session
are submitted with it as one text, one line for each. Ordinary commands are never
joined and keep their order.

`idempotencyKey` is optional. Use the same key for retries of one logical
command; distinct commands need distinct keys even when their text is identical.
Keys contain 1–128 UTF-8 bytes. The backend
remembers the last 128 accepted keys per live PTY, including drained or cancelled
entries. A recognized retry returns `accepted: true`, `typed: false` and the
current queue depth without appending or flushing again. `accepted` confirms
queue acceptance, not a model turn. Keys expire on eviction, PTY teardown or
backend restart; this is an in-memory retry window. Omitted keys preserve the
usual append behavior. HTTP and Tauri use the same request and response fields.

Agent sessions only — `400` for a plain shell (`"Session is not running an
agent"`) or empty text, `404` when the PTY is gone. The current depth is also on
every session snapshot as `state.queued_commands` (omitted when zero).

### Resize Session

```
POST /sessions/:id/resize
Content-Type: application/json

{ "rows": 30, "cols": 120 }
```

### Read Output

```
GET /sessions/:id/output?limit=4096&format=text
```

Returns recent output. Format controls what is returned:

| `format` | Response shape | Description |
|----------|----------------|-------------|
| (omit) | `{ "data": "<string>", "data_length": N, "total_written": N }` | Raw PTY output as a lossy-UTF-8 string (not base64), read from the ring buffer |
| `text` | `{ "data": "<string>", "data_length": N, "total_written": N }` | One canonical terminal-grid snapshot, joined by `\n` (not from the ring buffer) |
| `log` | `{ "lines": [...], "total_lines": N, "screen": [...], "input_line"? }` | VT100-extracted clean lines (no ANSI, no TUI garbage) plus current screen rows and optional input line |

| Param | Default | Description |
|-------|---------|-------------|
| `limit` | raw: 8192 bytes; text/log: all | `raw`: max bytes; `text`/`log`: max lines to return |
| `offset` | (tail) | `text`/`log`: absolute start row/line offset. When omitted, returns the newest `limit` rows/lines. When provided, returns data starting from that offset |
| `format` | (raw) | See table above |

`format=log` reads from `VtLogBuffer` — a VT100-aware buffer that extracts only scrolled-off lines, suppressing alternate-screen TUI apps (vim, htop, claude). Ideal for mobile clients.

The HTTP log response and log-WebSocket screen use the shared active agent identity.
After agent exit, they keep the shell prompt and subsequent output even if old
agent chrome remains on screen, and omit the historical agent `input_line`.

`format=text` is a point-in-time canonical grid view. It does not concatenate
the finalized log cursor with the visible screen, because growing a viewport can
move history rows back onto the screen and make that concatenation overlap.
`total_written` is the snapshot's total grid-row count for this format.

`total_lines` in the response is a monotonically increasing counter — it never decreases when old lines are evicted from the buffer. Use it as a stable cursor for paginated reads. The `offset` parameter operates in the same coordinate space.

### Foreground Process

```
GET /sessions/:id/foreground
```

Returns the foreground process info for a session. Detection uses the spawn-recorded root role and foreground process group. Returning to a shell root revokes an observed agent; a child of a direct agent holds unattended input without revoking its identity. Unknown root ownership refuses unattended input. Concurrent observations apply in generation order.

### PTY / Terminal Read State

```
GET  /sessions/:id/shell-state                         -> { "state": "busy"|"idle"|null }
GET  /sessions/:id/shell-family                        -> "posix"|"windows-native"|"unknown"|null
GET  /sessions/:id/last-prompt                         -> { "prompt": string|null }
GET  /sessions/:id/input-buffer                        -> { "content": string }
GET  /sessions/:id/leaf-pid                            -> { "pid": number|null }
GET  /sessions/:id/chat-view?from_seq=N&epoch=E        -> { epoch, nextSeq, reset, updates[], unknownRows, malformedRows, pendingTexts: [] }
POST /sessions/:id/chat-view { epoch?, fromSeq?, pendingTexts?: string[] } -> same snapshot with cleaned pendingTexts[]
GET  /sessions/:id/chat-view/messages/:message_id/full-text -> { text }   (the whole message the stream capped; Claude only)
POST /sessions/:id/discussion { question }   -> ProgressEntry (question)  (side question in a read-only fork; 422 when refused)
GET  /discussion/:entry_id                   -> ThreadDetail { threadId, project, ptyId, source, forkSessionId, running, turns[] }
POST /discussion/:entry_id/follow-up { question } -> ProgressEntry (question)
POST /discussion/:entry_id/cancel            -> null
POST /progress/recent { kind?, unreadOnly?, limit?, cursor?, inbox? } -> [ProgressEntry & { unread }]   (every project; cursor excludes this ID and newer entries; inbox selects user results)
(The answers arrive as `progress-recorded` events; list, read marks and delete use the Progress routes. All of these require loopback or an authenticated caller.)
(Once a Discussion turn is stored, it runs even if the request has disconnected. Use `/discussion/:entry_id/cancel` to stop it.)
GET  /sessions/:id/has-foreground                      -> { "process": string|null }
POST /sessions/:id/visible              { "visible": bool }   -> { "ok": true }
GET  /sessions/:id/terminal/selection-text?startRow=&startCol=&endRow=&endCol=&historyBase=  -> { "text": string }
GET  /sessions/:id/terminal/logical-line?row=N         -> [logicalStartRow, text]
GET  /sessions/:id/terminal/hyperlink-span?row=R&col=C -> [startCol, endCol, url] | null
GET  /sessions/:id/terminal/styled-rows?start=N&count=N -> application/octet-stream (packed rows)
GET  /process/stats                                    -> ProcessStats[]
```

`POST chat-view` accepts optional pending prompt candidates in its JSON body, not the URL. `pendingTexts` in the response preserves request order and uses the same Rust redaction-then-character-cap contract as native user messages. Desktop IPC accepts the same camelCase fields. Terminal Chat compares these forms while keeping original pending text for display; normalization adds no extra polling. The GET form remains available for readers without candidates.

`chat-view` is the transcript of a Claude or Grok terminal as ACP `SessionUpdate`s, tailed from the agent's own session file (never the grid). `updates` are the entries from `from_seq` in the `epoch` the client last saw; `reset: true` means the client holds a different conversation (`/clear`, new session, file truncated) or fell behind the bounded log, and must drop what it has and apply `updates` from scratch. A Grok terminal is bound only through its pid's `~/.grok/active_sessions.json` entry (never the newest session). A terminal with no bound Claude or Grok agent answers 500 `{"error":"not_bound: <reason>"}`. A read keeps the tail alive for 20 s; the server wakes clients with the `chat-view-changed` event while one reads.

The `/agents/map`, `/agents/map/data` and `/agents/map/prompt` routes were
removed on 2026-09-23. The Progress Flow view (`/progress/flow`, see Project
Progress above) replaced them.

`terminal/styled-rows` fills the CanvasTerminal client-side row cache and answers
**binary**, not JSON: a 64-row chunk is ~141 KB of packed cells, which as a JSON
number array becomes ~350 KB of decimal text for the client to parse back into the
bytes it started as. The desktop `terminal_styled_rows` command returns the same
payload raw (`tauri::ipc::Response`), and `rpcImpl` decides between
`arrayBuffer()` and `json()` on the content-type alone. An empty body means "no
such session or range" — a valid empty chunk, not an error.

`shell-family` classifies the session's shell so the client picks the right control
sequences (Ctrl-U is line-kill under POSIX readline, a literal character on
`cmd.exe`/PowerShell). It answers the bare value, **not** a `{field}` wrapper,
because `get_session_shell_family` returns `Option<ShellFamily>` bare over IPC and
`src/utils/sendCommand.ts` reads both transports with the same code. An unknown
session is `null`, which is the same "fall back to the host default" answer.

Read-only PTY/terminal state mirroring the desktop Tauri commands (story 062). The
`{field}`-wrapped responses are unwrapped by the frontend transport to match the
command's bare return (e.g. `Option<String>` → `null`). The desktop-only commands
themselves are absent from the remote binary, so these handlers read `AppState`
directly.

`terminal/selection-text` reads grid-relative scrollback coordinates (row zero
is the oldest retained row), rejoins
soft-wrapped rows, trims terminal padding, and removes only coherent multi-line
Claude `NBSP NBSP ▎` visual gutter runs. Desktop IPC returns the same string.
The optional `historyBase` is the evicted-row count from the frame used to
select the text. When supplied, the backend rebases both row coordinates against
the current history while holding the grid lock; an evicted selection is
rejected with HTTP `409` and `{"error":"selection rows are no longer retained"}`
instead of reading replacement rows. Omitting it retains the original
current-grid coordinate semantics.

### Pause/Resume

```
POST /sessions/:id/pause
POST /sessions/:id/resume
```

### Agent Hook Frames

```
POST /sessions/:tuic_session/hook

<OSC 7770 frames>
```

The side channel of the generated agent hooks (#2749-bee7). Served **only on
the local IPC endpoint** (the `$TUIC_SOCKET` Unix socket, or the
`\\.\pipe\tuicommander-mcp` named pipe on Windows), never on a TCP listener.
`:tuic_session` is the hook's `$TUIC_SESSION`. The body must be only complete
`ESC ] 7770 ; <verb>=<printable ASCII> ST|BEL` frames with the verbs `state`,
`claude-hook`, `grok-hook`, `codex-session` or `codex-tool`. TUIC feeds them to
the session's PTY reader as if it had read them from the tty, but they never
reach the output ring, the WebSocket stream or the terminal grid. The answer
comes after the frames are processed.

| Status | Meaning |
|---|---|
| 204 | Processed |
| 400 | The body is not only hook frames, or only one ordering header is present or it does not parse |
| 404 | No live PTY reader for that `TUIC_SESSION` |
| 409 | Stale or repeated stamped post; nothing was processed |

`tuic agent-state` (the native Windows hooks, #2632-97ef) adds two ordering
headers: `x-tuic-hook-stamp`, the system-wide monotonic clock
(`CLOCK_MONOTONIC`, or `QueryPerformanceCounter` on Windows) read when the hook
process started, and `x-tuic-hook-pid`. TUIC refuses a stamped post with 409
when it started before the current PTY generation of that `TUIC_SESSION`, at or
before the last applied stamped `state=idle`, or when the same `(pid, stamp)`
was already applied. A late hook therefore cannot revive a settled turn or
reach a respawned agent. The wall clock and arrival order are never used.
Unstamped posts keep arrival order.

### Claude Status Line Relay

```
POST /sessions/:tuic_session/claude-status-line
x-claude-config-dir: <CLAUDE_CONFIG_DIR of the agent, may be empty>
x-home: <HOME of the agent, may be empty>

<Claude Code status line stdin JSON>
```

The relay script that TUIC's Claude launch settings put in place of the user's
`statusLine` posts here (story 2992-0150). Like the hook frames route, it is
served **only on the local IPC endpoint**, never on a TCP listener. The script
sends its `$TUIC_SESSION` as `:tuic_session`, but the handler does not read the
path parameter: it updates no session. It updates the provider quota entry of
the Claude credential instead.

The handler resolves the credential as the `claude-code` subscription key from
the two headers: `x-claude-config-dir` when it is an absolute path, otherwise
`<x-home>/.claude` when `x-home` is absolute. When neither resolves, it stores
nothing and answers with an empty body.

The body is the stdin JSON that Claude Code gives to a status line command. The
handler reads `rate_limits.five_hour` and `rate_limits.seven_day`
(`used_percentage`, and `resets_at` in Unix seconds) as passive quota windows,
timestamped on arrival. It stores them only when they differ from the last
relayed windows for that key and do not show a lower usage for the same window
and reset time. When it stores them, it brings that key up to date in the
[provider quota registry](#provider-quota-registry). A body that is not JSON
or has no `rate_limits` stores nothing.

For any UTF-8 body the response is `200` with a plain-text body (axum's
`String` extractor refuses a body that is not UTF-8 with `400`): the user's own status
line command, or an empty body when no source defines one. The handler takes
`statusLine.command` from the first non-empty source in this order:
`<project>/.claude/settings.local.json`, `<project>/.claude/settings.json`,
`<config dir>/settings.json`. `<project>` is the first absolute path among
`workspace.project_dir`, `workspace.current_dir` and `cwd` in the stdin JSON.
The relay script runs the returned command under `/bin/sh` with the same stdin,
so the user's status line does not change.

### Rename Session

```
PUT /sessions/:id/name
Content-Type: application/json

{ "name": "my-session", "isCustom": true }
```

Sets a display name and its origin. Optional `fromSpawn: true` marks the spawn name of a restored tab. A client that returns a name from `session-renamed` sends `isEcho: true`: the backend records it and does not announce it again. `isCustom: true` protects an explicit user
rename from subsequent OSC/intent titles; spawn-assigned and dynamic titles use
`false`. Omitting the field preserves the legacy custom-rename behavior.

### Close Session

```
DELETE /sessions/:id?cleanup_worktree=false
```

`:id` is a PTY id, a stable `tuic_session` or an alias of a live, suspended or exited session. The
answer is the result of the close: `200 {"ok":true}`, `404 {"error":"Session not found"}`, or
`400 {"error":"..."}` when the session was not closed, for example because a resume won.

## Browser tab: Chrome for Testing download

`POST /browser/tabs/{id}/design` (IPC `browser_design`, body `{command}`) is Design Mode on the
embedded tab: `{op:"state"}`, `{op:"arm", on}` (the next canvas click picks one element, then
disarms), `{op:"comment", id, comment}`, `{op:"remove", id}`, `{op:"agents"}` (live agents of the
tab's repository) and `{op:"send", sessionId}` (cards go through the `/design-mode/extension`
`send` path: same scope check and Markdown idle gate). It answers `{armed, cards:[{id, tag,
selector, url, comment}]}`; the same state is pushed as a `design` event on `browser-tab`.

`POST /browser/chrome-download` (IPC `browser_chrome_download`) starts the consented
download of Chrome for Testing and answers `null` at once; a second call while one runs
does nothing. A platform without a build (linux arm64) answers an error string instead.
The browser is used only when no installed Chrome, Edge or Chromium and no
`TUIC_DESIGN_CHROME` override exists. Progress is a `browser-tab` event on tab id `"0"`
(desktop `listen` and `/events` SSE): `{ type: "chrome_download", state, received, total, message? }`,
`state` being `downloading`, `extracting`, `completed` or `failed` (`message` on failure).
The list and the archive go through the provider gateway (`browser_cft.manifest`,
`browser_cft.download`, `Provider::Generic`). Builds live under
`<config>/browser/chrome-for-testing/<version>/`; older versions are pruned.

## Design Mode Endpoints

The inspector opens a dedicated Chrome window on the machine running
TUICommander. It binds to an agent terminal, even when the request comes from
a browser/PWA client. Optional `url` opens an absolute HTTP(S) address directly,
including localhost. Without it, start uses dev-server discovery and profile onboarding.
Optional `browser` selects `chrome` or `edge`. Invalid URLs fail before browser side effects.

### Start or rebind inspection

```
POST /design-mode/start
Content-Type: application/json

{ "sessionId": "<agent session ID>", "url": "http://localhost:5173/page", "browser": "chrome" }
```

Starting another terminal in the same repository reuses its Chrome window and
changes the bound session. A plain shell or unknown session is refused, and
so is a second start while the repository's Chrome window is still launching.

### Stop inspection

```
POST /design-mode/stop
Content-Type: application/json

{ "repoPath": "/path/to/repository" }
```

### Reload or navigate the reviewed tab

```
POST /design-mode/reload
{ "repoPath": "/path/to/repository" }

POST /design-mode/navigate
{ "repoPath": "/path/to/repository", "url": "http://localhost:5173/page" }
```

Both need an armed Design Mode and answer `400 {"error": ...}` otherwise. `url` must be
HTTP(S) on `localhost`, `127.0.0.1` or `[::1]` without credentials. The extension applies
each request once on its next heartbeat (about 5 s).

### Read status

```
GET /design-mode
```

The status endpoint returns an array of `{ "repoPath": string, "sessionId":
string, "status": "armed" | "stopped" }` objects. Start, stop and status use the same backend state as
their Tauri command counterparts. Status changes also arrive as the
`design-mode-changed` event on `GET /events` with the snake_case payload
`{ "repo_path": string, "session_id": string, "status": "armed" | "stopped" }`.
A grab is
prefilled into the bound agent draft, never submitted by these endpoints.

## Streaming Endpoints

### WebSocket PTY Stream

```
WS /sessions/:id/stream
```

Receives real-time PTY output as text frames. One WebSocket per session.

### WebSocket JSON Framing (Mobile/Browser)

WebSocket connections to `/sessions/:id/stream` receive JSON-framed messages:

```json
{"type": "output", "data": "raw terminal output text"}
{"type": "parsed", "event": {"type": "question", "text": "Allow?"}}
{"type": "watcher-lines", "session_id": "abc", "lines": [{"text": "clean line", "matched_ids": ["<client_id>/w0"]}]}
{"type": "exit"}
{"type": "closed"}
```

Frame types:
- `output` — Raw PTY output (ANSI-stripped when `?format=text`)
- `log` — VT100-extracted clean lines batch (when `?format=log`): `{"type":"log","lines":[...],"offset":N}`
- `parsed` — Structured events (questions, rate limits, errors) from the output parser
- `watcher-lines` — A batch of assembled PTY lines for the plugin OutputWatchers registered through `POST /api/plugins/output-watchers`. Sent on the raw stream and on `?format=grid`; `?format=log|text` does not carry it. Each entry is `{text, matched_ids}`: `text` is the cleaned line Rust matched on, so the client can run its own `RegExp` on it and obtain the capture groups; `matched_ids` are the qualified ids (`<client_id>/<watcher_id>`) of the watchers Rust matched. A client ignores the ids of other clients. While every registered pattern compiles, only the matched lines are sent; while one does not, every line is sent
- `exit` — Session process exited
- `closed` — Session was closed

#### WebSocket format=log

```
WS /sessions/:id/stream?format=log
```

When `?format=log` is specified, the connection streams VT100-extracted log lines instead of raw PTY chunks:
- On connect: sends all accumulated lines as a single catch-up frame
- While running: polls every 200ms and sends new lines batched by offset
- PTY input passthrough is still available (write text/binary frames to send to PTY)

#### Grid cell text and search offsets

Packed styled rows and grid frames may end in a sparse
`TCX1` cell-text trailer.
It carries retained zero-width scalars without changing the 11-byte cell core.
Absent trailers remain valid. Binary consumers must retain these extensions to
reconstruct complete cell text, and clear previous extensions in replaced spans.
Text row and selection endpoints return the same stored codepoint sequence.
Buffer-search string ranges use UTF-16 offsets for JavaScript slicing; terminal
search highlight coordinates remain grid-cell based. Matching is exact, without
NFC normalization. Ranges cover whole
matching cells: a regex matching only a combining mark still reports its base
cell's full text span, since native search points have no subcell index.

#### WebSocket format=grid

```
WS /sessions/:id/stream?format=grid
```

The transport behind `CanvasTerminal` in browser/PWA mode. Binary frames carry the
serialised terminal grid; JSON text frames carry the side-channel events the canvas
needs, each one the desktop Tauri payload plus a `type` key:

```json
{"type": "osc133", "marker": "D", "line": 42, "exit_code": 0}
{"type": "cwd", "cwd": "/Users/me/project"}
{"type": "watcher-lines", "session_id": "abc", "lines": [{"text": "clean line", "matched_ids": ["<client_id>/w0"]}]}
```

- `osc133` — Shell-integration marker (`A` prompt, `B` command start, `C` output start,
  `D` command end). Drives command blocks, gutter marks and Cmd+Up/Down navigation.
  `exit_code` is `null` for every marker except `D`, and `null` on a `D` without one.
  The field is `exit_code`, not `exitCode` — it is serialised from the same Rust struct
  as the desktop `pty-osc133-{id}` event, and the two must not drift
- `cwd` — OSC 7 working-directory change. Same `{ cwd }` object as the desktop event
- `watcher-lines` — See the frame list above; carried here as well as on the raw stream

Frames the server has no grid consumer for are dropped rather than forwarded, so this
socket does not carry `output`, `parsed` or the activity pulse.

**Initial replay.** Attachment sends a full binary viewport immediately. When a live grid watch has no available frame, the server sends `{"type":"grid-replay-empty"}` instead. This transport control message confirms a healthy empty replay; it is not a PTY event and has no Tauri listener. It uses the same negotiated text framing as the side-channel events. Clients can finish their initial replay deadline on a binary viewport or this marker, while unrelated text events do not establish grid health.

**Dropped-frame recovery.** Binary frames are deltas, and the `watch` channel behind
this socket keeps only the newest value — a client that cannot keep up skips frames
and would apply a delta onto a row map missing rows. Each published frame therefore
carries a Rust-internal sequence number; when the reader sees a gap it re-serialises
the full grid and sends that instead. The sequence never reaches the wire, so the
binary frame format is unchanged.

#### WebSocket compress=deflate

```
WS /sessions/:id/stream?format=grid&compress=deflate
```

What is compressed on a remote connection, and by what:

| Traffic | Compressed by | Where |
|---|---|---|
| HTTP request and response bodies over 860 bytes | `CompressionLayer` (gzip/br/deflate, from `Accept-Encoding`) | `mcp_http::build_router` |
| Stream WebSocket frames, direct remote peer | raw deflate per frame, level 6, this option | `mcp_http::ws_compression` |
| Stream WebSocket frames, SSH-tunnelled peer | `ssh -C` on the tunnel channel | `tunnels::command`, `ProfileOptions::compression` |
| Stream WebSocket frames, local peer | nothing — there is no link to save | — |

The WebSocket half needs its own mechanism because `CompressionLayer` is an HTTP
layer and never sees a WebSocket frame, and tungstenite 0.30 — behind both
`axum::extract::ws` and the tunnel's client — has no permessage-deflate.

**Negotiation.** `?compress=deflate` on the upgrade, plus `tuic.deflate` in
`Sec-WebSocket-Protocol`. It is the only value offered; anything else, including
absent, leaves the socket in the framing described above, byte for byte, so a
client that does not know about this option is unaffected. The server refuses to
deflate for a **loopback peer** even when it asks — a browser on this machine has
no link, and an SSH-tunnelled client arrives through the local ssh process, whose
channel `Compression=yes` already deflated. A loopback peer is decided on the
**canonical** address, so the `::ffff:127.0.0.1` an IPv4 client wears on the
dual-stack `[::]` listener counts as local. Such a socket still gets the tagged
framing it asked for, with every tag saying identity.

**The acceptance is on the handshake, not inferred.** A server that is going to
tag its frames selects the `tuic.deflate` subprotocol, which RFC 6455 lets it do
only for a subprotocol the client offered. A client reads `ws.protocol` in
`onopen` — before any frame can arrive — and uses the tagged framing only when it
reads that value back. Against a server that predates the option, the parameter
and the offer are both ignored, no subprotocol comes back, and the client reads
the original framing. Inferring acceptance from the request alone is what this
replaces: an untagged grid frame beginning `0x01` fails to inflate, one beginning
`0x00` reaches the renderer a byte short, and a JSON frame arrives as a string
the tag decoder throws on.

**Framing.** On a negotiated socket every frame is a **binary** WebSocket message
whose first byte names the rest. Text travels as binary because deflate output is
not UTF-8, and a frame whose WebSocket type changed with its size would leave the
reader guessing:

| Tag | Payload |
|---|---|
| `0x00` | binary (a grid frame), as it is |
| `0x01` | binary, raw deflate |
| `0x02` | UTF-8 (one of the JSON frames above), as it is |
| `0x03` | UTF-8, raw deflate |

Raw deflate, no zlib wrapper — `DecompressionStream("deflate-raw")` in a browser.
A frame under 860 bytes, or one deflate does not shrink, is sent as it is with an
identity tag, so compression can never make a frame larger than the one byte that
describes it. An unrecognised tag must close the socket rather than be rendered.

**Measured**, on 957 grid frames replayed from a committed capture of a real Codex
session (`mcp_http::ws_compression::measurement`): 2,199,978 raw bytes become
127,243 — 5.8%. One full-screen repaint is 111,158 bytes raw and 3,004 compressed,
for 0.234 ms of added latency, against a 16 ms grid tick. Permessage-deflate with
context takeover (what adopting `yawc` would buy) reaches 53,540 bytes, a further
3.3% of the raw stream; that was judged not to pay for replacing the WebSocket
implementation on both the server and the tunnel client, nor for a stream in which
one dropped frame corrupts every frame after it.

### Server-Sent Events (SSE)

```
GET /events?types=repo-changed,pty-parsed&stream_id=<uuid>
```

Browser clients share one reference-counted stream per backend URL per page across `listen()` and `subscribeEvents()`. Consumer-specific filtering and cleanup do not create extra connections. Reconnect and late filter installation finish before consumer snapshot resync. Two mobile tabs use two SSE connections, leaving ordinary HTTP/1.1 capacity; an unlimited number of tabs is not guaranteed.

Broadcasts server-side events to all browser/mobile clients. Supports optional `?types=` query parameter for comma-separated event name filtering. Omitting `types` asks for every event; sending it empty is an empty allowlist and delivers none. Uses monotonic event IDs and 15-second keep-alive pings. For each emitted event, the first SSE stream whose filter accepts it encodes the JSON. Other matching streams reuse that JSON. Events excluded by every stream are not encoded.

`stream_id` is a client-chosen id for the connection. With one, `types` is only the
*initial* filter and the client can widen it later on the same connection:

```
POST /events/types
Content-Type: application/json

{ "stream_id": "<uuid>", "types": ["repo-changed", "dir-changed"] }
```

`types` is the full set the client wants from now on, not a delta. `204` applies it to
the live stream; `404` means the server is not tracking that stream (it ended, or more
than 64 streams are already tracked), and the client must fall back to reconnecting with
a wider `?types=`.

A panel that mounts late needs an event type the stream was not opened with, and
reconnecting to get it loses every event published between the close and the new
subscription — the server subscribes to the event bus at connect time and replays
nothing. That is what this route exists to avoid. A client that lets `EventSource`
auto-reconnect must re-post its set on every `onopen`: the reconnect replays the URL, so
the server is back to the filter the connection was opened with.

A stream with a `stream_id` also gets a `heartbeat` event with the data `{}` when it opens
and then every 15 seconds, whatever its `types` filter says. A page cannot see the keep-alive ping, so
this event is how it finds a connection that is open but dead. A stream without a
`stream_id` gets only the ping.

| Event | Payload | Description |
|-------|---------|-------------|
| `session-created` | `{session_id, cwd, agent_type, display_name, parent_session}` | New session started; `display_name` is the optional stable assigned name; `parent_session` is the `$TUIC_SESSION` of the agent that spawned it (null otherwise) |
| `pty-description-changed` | `{session_id, description}` | Orchestrator updates the short task description shown above a PTY |
| `chat-view-changed` | `{session_id, seq}` | The chat view of a Claude, Grok, exactly bound Codex or exact PID-bound ego terminal has entries past `seq`; read them with `GET /sessions/:id/chat-view` |
| `session-renamed` | `{session_id, name, is_custom}` | An MCP `session action=rename` changed a tab's display name, or one client sent a new custom name |
| `session-suspended` | `{record}` | Rust persisted a suspended tab before ending its PTY; record fields use snake_case |
| `term-alias-assigned` | `{session_id, alias}` | A session received its terminal alias (e.g. `tu-3`); published once, after `session-created` |
| `session-closed` | `{session_id, reason}` | Session ended. With reason `suspended_closed` a suspended session was closed and `session_id` is its stable `tuic_session` |
| `design-mode-changed` | `{repo_path, session_id, status}` | Design Mode for the repository changed to `armed` or `stopped`; the bound agent tab follows this status |
| `repo-changed` | `{repo_path, kind}` | Repository changed. `kind` is `"git-state"` (`.git/` was written — a commit, ref or index change) or `"working-tree"` (files changed and `.git` did not). A git-state emit cancels the pending working-tree one, so `"git-state"` does **not** mean "only `.git` changed" — a client that needs working-tree news must react to both kinds. |
| `head-changed` | `{repo_path, branch}` | Git HEAD changed (branch switch) |
| `pty-parsed` | `{session_id, parsed}` | Structured output event from PTY parser |
| `pty-exit` | `{session_id}` | PTY process exited |
| `pty-activity` | `{session_id}` | Bytes are flowing from the PTY. Payload-free pulse, at most one per second — a dropped pulse loses nothing |
| `pty-osc133` | `{session_id, marker, line, exit_code}` | Shell-integration marker (OSC 133). `exit_code` is `null` except on a `D` marker that reported one |
| `pty-cwd` | `{session_id, cwd}` | Working directory changed (OSC 7) |
| `plugin-watcher-lines` | `{session_id, lines}` | A batch of assembled PTY lines for the plugin OutputWatchers; each line is `{text, matched_ids}`, where `text` is the cleaned text the match was made on |
| `plugin-changed` | `{plugin_ids}` | Plugin(s) installed/removed/updated |
| `upstream-status-changed` | `{name, status}` | MCP upstream server status change |
| `mcp-toast` | `{title, message, level, sound, urgency, origin_repo_path?, origin_session_id?, question_id?}` | Toast notification from MCP layer, including the caller repository/cwd and the caller's TUIC session when known. Clients use the session id to focus the terminal that raised the toast. `question_id` is set on a "Needs you" notice only: it is the item id in `GET /agents/attention`, and the notice ends when that item leaves the list. `urgency` is `normal` (bell only) or `urgent` (bell plus a transient card); clients treat an absent field as `normal` |
| `session-state-changed` | `{session_id, state}` — `state` is the same object `GET /sessions` returns per session (`activity`, `completion` — the last completion receipt `{sequence, duration_ms, muted}`, `shell_state`, `agent_state`, `awaiting_input`, `question_confident`, `startup_dialog` — `{kind}` while a startup dialog of the agent is open, `background_work`, `queued_commands`, …), snake_case, with the fields serde skips at their zero value omitted | A session's derived lifecycle state moved. Published by the session-state accumulator (`state.rs publish_session_state_change`) once per real transition, deduped by `SessionState`'s `PartialEq` — a repaint that changes only `last_activity_ms` publishes nothing. Dual-emitted on the Tauri window under the same name and with the same payload, so `useAgentPolling.ts` consumes both transports with one handler instead of polling `list_active_sessions`. Absence of a field means its zero value, not "unknown" |
| `dictation-download-progress` | `{downloaded, total, percent}` | A Whisper model is downloading. Dual-emitted on the Tauri window with the identical body |
| `speech-download-progress` | `{asset, downloaded, total, percent}`, then `{asset, done: true}` | A speech asset is downloading; the `done` event ends it, success or failure. `asset` is the only difference from the line above, and it is what a client joins the bar against |
| `speech-utterance` | `{utteranceId, state, error?, turn}` — the `SpokenReply` shape `POST /dictation/speech/speak` returns | A reply moved between `queued`, `rendering`, `speaking` and one of `finished` / `interrupted` / `failed`. Pushed by the render thread that performed the transition, so a client no longer polls `speech/status` |
| *(any of the above, mirrored)* | the daemon's own payload plus `__tuic_origin: {connection}` | An event this machine repeated from a connected remote daemon (`remote_mirror.rs`). It arrives under the daemon's own event name, so a client needs no new subscription; `__tuic_origin` says which connection it came from. A frame that already carries the key is dropped rather than repeated, so a mirrored event never crosses a second hop |
| `lagged` | `{missed}` | Client fell behind; N events were dropped. Dropped events are never resent, so a client that derives state from the stream must re-read it — `subscribeEvents`' `onResync("lagged")` callback exists for that. It fires with `"connect"` once the initial subscription is live, closing any gap after the initial snapshot read, and with `"reconnect"` on any EventSource re-open after the first, because a drop loses the same way silently. Both are SSE-only: Tauri `listen()` is in-process and cannot drop |

`state.activity` is the backend's activity classification for terminal sessions:
`error`, `question`, `stalled`, `busy`, `background`, `completed`, `idle`, or
`unknown`. It is also present in per-session WebSocket `state` frames. Render
this field rather than deriving a new classification from `shell_state` or
`agent_state`.

### MCP Streamable HTTP

```
POST /mcp
Content-Type: application/json

{ JSON-RPC message }
```

Single endpoint for all MCP JSON-RPC requests (legacy `initialize`, current
`server/discover`, `tools/list`, `tools/call`). Returns JSON-RPC responses
directly in the HTTP response body. Session ID returned via `Mcp-Session-Id`
header on legacy initialize. For 2026-07-28 requests, `server/discover` and
`tools/list` return `resultType: "complete"`, `ttlMs: 0`, and
`cacheScope: "private"`; completed `tools/call` results, including tool-level
errors, return `resultType: "complete"` without cache fields. Legacy result
shapes are unchanged. A `notifications/cancelled` notification receives
`202 Accepted` with an empty body. For a pending stdio `maccontrol__do` call in
the same initialized MCP session, this requests cooperative cancellation. The
original request reports the outcome of sending the cancellation, not a rollback
of completed actions. Other tools are unaffected and the batch is not retried.

The native `session` tool includes `action=submit` for a managed-agent command
and bounded terminal-movement receipt in that same JSON-RPC response. It is
limited to a loopback or credential-verified caller, never queues, and rejects a busy/dialog/partial composer before
writing. `action=input` and `POST /sessions/:id/write` remain raw write-only
surfaces; neither returns submission acknowledgement. See
[MCP & HTTP Server](../backend/mcp-http.md#mcp-tool-session-atomic-submission).

```
GET /mcp          → 405 Method Not Allowed
DELETE /mcp       → Ends MCP session (pass Mcp-Session-Id header)
```

## Git Endpoints

Full commit IDs have 40 hexadecimal digits in SHA-1 repositories and 64 in SHA-256 repositories. Preserve the full ID for diffs, CI checks and pull request reviews.

### Native project fact reads (MCP)

The HTTP MCP `repo` tool exposes `github_issues`, `pull_requests`, `pull_request`,
`pull_request_reviews` and `commit` for one registered `path`. These share the
existing backend Git/GitHub reads rather than adding a second provider client.
See [Native project facts](../backend/mcp-http.md#native-project-facts) for input
fields, return shapes and pagination. There is no new Tauri command or REST route.

### Repository Info

```
GET /repo/info?path=/path/to/repo
```

Returns `RepoInfo` (name, branch, status, initials).

### Git Diff

```
GET /repo/diff?path=/path/to/repo[&scope=staged|head|<commit>|base:<ref>|base-uncommitted:<ref>|range:<from>..<to>]
```

Returns `{ "diff": "..." }` with the unified diff. Optional `scope`: absent = unstaged changes, `staged` = index, `head` = index plus working tree against HEAD, a commit hash = that commit against its first parent, `base:<ref>` = `<ref>...HEAD` (the committed work of the branch), `base-uncommitted:<ref>` = the working tree against the merge base of `<ref>` and HEAD, `range:<from>..<to>` = the first parent of commit `from` against commit `to`. A base ref that starts with `-` or does not resolve to a commit is rejected. Same scope as the `get_git_diff` IPC command. The diff stats and changed files routes take the same `scope`.

### Diff Stats

```
GET /repo/diff-stats?path=/path/to/repo[&scope=...]
```

Returns `{ "additions": N, "deletions": N }`.

### Changed Files

```
GET /repo/files?path=/path/to/repo[&scope=...]
```

Returns array of `ChangedFile` (path, status, additions, deletions).

### Single File Diff

```
GET /repo/file-diff?path=/path/to/repo&file=src/main.rs
```

Returns diff for a single file.

### Read File

```
GET /repo/file?path=/path/to/repo&file=src/main.rs
```

Returns file contents as text.

### Branches

```
GET /repo/branches?path=/path/to/repo
```

Returns sorted branch list.

### Remotes

```
GET /repo/remotes?path=/path/to/repo
```

Returns `[{ "name": "origin", "url": "https://github.com/acme/app.git" }]`. Userinfo (an embedded token) is removed from every URL. IPC twin: `get_git_remotes`.

### Work-item links

```
GET    /workitem-links
PUT    /workitem-links   {"repoPath": "/repo", "branch": "feat/x", "link": WorkItemLink}
DELETE /workitem-links   {"repoPath": "/repo", "branch": "feat/x"}
```

`GET` returns `{ repoPath: { branch: WorkItemLink } }`. `WorkItemLink` is `{ reference: { providerId, accountId, id }, key, title, url, state: { id, name, tone } | null }`. `PUT` answers 400 for a relative `repoPath`, an empty key or a non-http(s) `url`. `DELETE` returns `true` when a link existed. Stored in `workitem_links.json` in the config dir; TUIC drops the link when it removes the worktree. IPC twins: `list_workitem_links`, `link_workitem`, `unlink_workitem`.

### Repo Summary

```
GET /repo/summary?path=/path/to/repo
```

Aggregate snapshot: worktree paths, merged branches, and per-path diff stats in one round-trip. Replaces 3+ separate IPC calls.

### Repo Structure (Progressive Phase 1)

```
GET /repo/structure?path=/path/to/repo
```

Returns `{ "worktree_paths": { "branch": "/path", ... }, "merged_branches": ["branch", ...] }`. Fast path — no diff stats computation. `merged_branches` lists the merged state of the checked-out workspace branches only; `GET /repo/branches/merged` classifies every local branch.

### Repo Diff Stats (Progressive Phase 2)

```
GET /repo/diff-stats/batch?path=/path/to/repo
```

Returns `{ "diff_stats": { "/path": { "additions": N, "deletions": N }, ... }, "last_commit_ts": { "branch": N, ... }, "workspace_statuses": { "workspace-id": { "dirty_files": 24, "commit_status": "unmerged", "removal_safety": "requires_force" } } }`. Slow path — computes per-worktree diff stats, timestamps, and lifecycle verdicts. Lifecycle entries are keyed by workspace id, never branch name.

### Background Git Actions

`POST /repo/run-git` accepts `{path, args}` from authenticated callers. `args[0]` must be an allowlisted subcommand; normal Git options after it are accepted (for example `log --oneline` or `push --force-with-lease`). An unsupported subcommand, a global option before the subcommand, or a generic `branch` deletion returns HTTP 400 before execution; use the dedicated branch deletion routes instead. The policy is shared with IPC; see [Git backend](../backend/git.md).

### Local Branches

```
GET /repo/local-branches?path=/path/to/repo
```

Returns local branch list.

### Checkout Remote Branch

```
POST /repo/checkout-remote
Content-Type: application/json

{ "repoPath": "/path/to/repo", "branchName": "feat-remote" }
```

Creates a local tracking branch from `origin/<branchName>`.

### Rename Branch

```
POST /repo/branch/rename
Content-Type: application/json

{ "path": "/path/to/repo", "old_name": "old", "new_name": "new" }
```

### Check Main Branch

```
GET /repo/is-main-branch?branch=main
```

Returns `true` if the branch is main/master/develop.

### Initials

```
GET /repo/initials?name=my-repo
```

Returns 2-char repo initials.

### Markdown Files

```
GET /repo/markdown-files?path=/path/to/repo
```

Returns list of `.md` files in a directory.

### Recent Commits

```
GET /repo/recent-commits?path=/path/to/repo
```

Returns recent git commits.

### GitHub Status

```
GET /repo/github?path=/path/to/repo
```

Returns `has_remote`, `current_branch`, `ahead` and `behind`. This route and
`/repo/prs`, `/repo/prs/batch` and `/repo/issues` are shared by desktop and
headless servers. PR and CI snapshots are not part of this status object.

### PR Statuses (Batch)

```
GET /repo/prs?path=/path/to/repo
```

Returns `BranchPrStatus[]` for all branches with open PRs.

### PR Statuses (Multi-Repo Batch)

```
POST /repo/prs/batch
Content-Type: application/json

{ "paths": ["/repo1", "/repo2"], "include_merged": false }
```

Returns aggregated PR statuses across multiple repositories.

### Issues

```
GET /repo/issues?path=/path/to/repo
```

Returns `GitHubIssue[]` for the repo, filtered by the user's configured issue filter.

### Close Issue

```
POST /repo/issues/close
Content-Type: application/json

{ "repo_path": "/path/to/repo", "issue_number": 42 }
```

Closes the specified issue via GitHub GraphQL API.

### Reopen Issue

```
POST /repo/issues/reopen
Content-Type: application/json

{ "repo_path": "/path/to/repo", "issue_number": 42 }
```

Reopens a closed issue via GitHub GraphQL API.

### GitHub Poller Controls (Desktop and Headless)

These existing handlers share one route registration on both servers. TCP uses
normal server authentication; the local Unix socket remains trusted local IPC.

| Method | Path | JSON body |
|---|---|---|
| POST | `/repo/github-poller/start` | `{ "paths": ["/repo"], "issueFilter": "all", "prHideDrafts": false }` |
| POST | `/repo/github-poller/stop` | none |
| POST | `/repo/github-poller/visibility` | `{ "visible": true }` |
| POST | `/repo/github-poller/poll-repo` | `{ "path": "/repo" }` |
| POST | `/repo/github-poller/update-paths` | `{ "paths": ["/repo"] }` |
| POST | `/repo/github-poller/set-issue-filter` | `{ "filter": "all" }` |
| GET / POST | `/repo/github-poller/api-debug` | POST: `{ "enabled": false }` |

Start cold-starts the poller without a WebView. Start also sends the last successful PR and issue lists of its `paths` at once (`github-pr-update`, `github-issues-update`), so a client that subscribes while poll rounds fail is not blank. An automation executor also starts polling its registered issue-intake allowlist without a client. Client path/filter changes do not replace this subscription; stop releases only client paths while intake is enabled. Intake paths use issue filter `all`, while other paths retain the client filter. Control delivery returns
`{"ok":true}` or an error when no poller accepts the command. API-debug reads
return `{"enabled":false}` (or true); writes also return `ok`. Repository status
is read through `/repo/github?path=...`; there is no separate poller-status route.
PR/issue updates also reach `/events` SSE. Empty paths or a repository with no
GitHub remote permit a credential-free lifecycle smoke; that does not verify
GitHub authentication, network calls or populated snapshots.

### GitHub Auth & Diagnostics

Browser/PWA parity for the GitHub settings panel. Registered on the loopback
router only (the headless `tuic-remote` daemon exposes monitoring, not account/auth routes).

```
GET  /github/viewer-login                       -> string (login)
GET  /repo/ci-failure-logs?repoPath=&branch=&checkUrl=&headSha= -> string (logs; checkUrl and headSha optional)
GET  /circleci/token                          -> CircleCiTokenStatus (no token value)
POST /circleci/token       { token }           -> null (store read-only token)
DELETE /circleci/token                         -> null
POST /github/pr-hide-drafts   { hide }          -> null
POST /github/auth/start                         -> DeviceCodeResponse
POST /github/auth/poll        { deviceCode }    -> PollResult (default login)
GET  /github/accounts                           -> GitHubAccount[]
POST /github/accounts/poll    { deviceCode }    -> PollResult (named account; preserves default login)
POST /github/auth/logout                        -> null
POST /github/auth/disconnect                    -> null
GET  /github/auth/status                        -> AuthStatus
GET  /github/diagnostics                        -> GitHubDiagnostics
```

Enterprise account creation uses the core account manager and `account_secret_form`. The legacy `POST /github/accounts` PAT endpoint is removed.

Auth commands share the desktop `*_impl` (device-code flow + OS-keyring token via
`crate::credentials`). `get_all_issues` is intentionally unmapped — it has no frontend
`invoke()` caller (the `/repo/issues` route already serves browser issue lists).

### Merged Branches

```
GET /repo/branches/merged?path=/path/to/repo
```

Returns list of branch names merged into the default branch.

### Orphan Worktrees

```
GET /repo/orphan-worktrees?repoPath=/path/to/repo
```

Returns list of worktree directory paths that are in detached HEAD state (their branch was deleted).

`GET /repo/orphan-cleanup-assessment?repoPath=/path/to/repo` returns each orphan's
`{ path, safe, reason?, live_sessions? }`. A checkout is safe for automatic removal only when it
has no tracked or untracked changes, its HEAD is reachable from a local or
remote branch, and no live session has its cwd inside it. `live_sessions`
(`[{ session_id, name }]`, omitted when empty) names those sessions and `reason`
repeats them. Ignored files do not make it dirty. Assessment failures are
unsafe.

While the Ask dialog is open, `POST /repo/orphan-cleanup/begin` with
`{ "repoPath": "...", "paths": ["..."] }` registers the pending request and
returns its opaque generation string. `GET /repo/orphan-cleanup/pending?repoPath=...&generation=...`
returns the reviewed generation's answer (`true` for remove, `false` for keep,
or `null` while unanswered). A missing or replaced generation returns an error.
`POST /repo/orphan-cleanup/answer` with `{ "repoPath": "...", "decision": "remove" }`
answers it; remove rechecks every path server-side and refuses unsafe (including live-session) or stale
worktrees. `POST /repo/orphan-cleanup/clear` with
`{ "repoPath": "...", "generation": "...", "kept": true }` settles that generation
with a durable Keep. Send `kept: false` to clear it for removal. A stale
generation cannot settle a new review. A failed Keep returns an error; refresh
the review to retry. MCP `repo action=orphan_cleanup_answer`
uses the same answer operation with `path` and `decision=remove|keep`.

### Remove Orphan Worktree

```
POST /repo/remove-orphan
Content-Type: application/json

{ "repoPath": "/path/to/repo", "worktreePath": "/path/to/worktree", "safeOnly": true }
```

Removes an orphan worktree by filesystem path. The worktree path is validated against the repo's actual worktree list. `safeOnly` is optional; when true, the server rechecks clean status, branch reachability and live sessions immediately before removal and refuses a checkout a session still works in. With `safeOnly` false the caller has confirmed the removal from the assessment: `confirmedSessions` (default `[]`) lists the `live_sessions` ids it showed, and the server refuses when a live session outside that list works in the checkout. HTTP cannot force removal of a dirty checkout. The desktop confirmation path compares the reviewed fingerprint before removal; it is not atomic with Git removal. The fingerprint includes collapsed ignored path names, but not file content or new entries inside an already-ignored directory.

### Resolve Worktree Diagnostic

```
POST /repo/worktree-diagnostic/resolve
Content-Type: application/json

{ "repoPath": "/path/to/repo", "worktreePath": "/path/to/worktree", "action": "repair" }
```

`action` is `repair` (run `git worktree repair <path>` from the main checkout; the checkout folder must exist) or `prune` (drop the registration of a deleted folder; no files are deleted). The path must be a current `missing` worktree diagnostic of the repo, otherwise 400. Same operation as the `resolve_worktree_diagnostic_cmd` command.

### Reattach or remove a detached checkout

```
POST /repo/detached-worktree/resolve
Content-Type: application/json

{ "repoPath": "/path/to/repo", "worktreePath": "/path/to/checkout", "action": "remove", "branch": "saved-work", "allowUnreferencedHead": false }
```

`action` is `reattach` (requires `branch`; runs `git checkout -b <branch>` in the checkout) or `remove` (`git worktree remove` without force). For `remove`, an optional `branch` first saves HEAD in that branch. Without it, when no branch, remote branch or tag contains HEAD, the response is `{"outcome":"head_not_on_any_ref","head":"<sha>"}` and nothing is removed, unless `allowUnreferencedHead` is true. Success returns `{"outcome":"reattached"}` or `{"outcome":"removed"}`. The path must be a current detached checkout of the repo, otherwise 400. Same operation as the `resolve_detached_worktree_cmd` command.

### Merge PR via GitHub

```
POST /repo/merge-pr
Content-Type: application/json

{ "repoPath": "/path/to/repo", "prNumber": 42, "mergeMethod": "squash", "expectedHeadSha": "<head sha the caller reviewed>" }
```

Merges a PR via the GitHub API. `mergeMethod` must be `"merge"`, `"squash"`, or `"rebase"`. `expectedHeadSha` is required and is sent to GitHub as `sha`: if the PR head moved since the caller saw it, GitHub answers 409 and the route returns an error starting with `PR head changed`; the caller must refresh and review, never retry with the new head. Returns `{"sha": "..."}` on success.

### Approve PR

```
POST /repo/approve-pr
Content-Type: application/json

{ "repoPath": "/path/to/repo", "prNumber": 42 }
```

Submits an approving review on a PR via the GitHub API.

### Update PR Branch

```
POST /repo/update-pr-branch
Content-Type: application/json

{ "repoPath": "/path/to/repo", "prNumber": 42, "expectedHeadSha": "<head sha the caller saw>" }
```

Merges the base branch into the PR branch (GitHub update-branch, 202 accepted; the merge commit lands asynchronously). `expectedHeadSha` is required: if the PR head moved, the route returns an error starting with `PR head changed`. Returns `{"ok": true}`.

### Close PR

```
POST /repo/close-pr
Content-Type: application/json

{ "repoPath": "/path/to/repo", "prNumber": 42 }
```

Closes the PR without merging. Returns `{"ok": true}`.

### CI Checks

```
GET /repo/ci?path=/path/to/repo
```

Returns detailed CI check list.

### Unresolved Review Threads

```
GET /repo/pr-review-threads?path=/path/to/repo&pr_number=42
```

Returns `{"bot": N, "human": M, "ego": E}`: unresolved review threads of one PR, split by the first comment. A first comment that holds `<!-- tuic:ego-review -->` (appended to every finding posted from the PR review) counts as ego, not human. One GraphQL point per page of 100 threads.

### PR Diff

```
GET /repo/pr-diff?path=/path/to/repo&pr=42
```

Returns `{"diff": "...", "headSha": "..."}`. `headSha` is the commit the diff was read at; the call fails with 502 if the PR head moves while the diff loads.

### Conflict Assist

```
GET  /repo/merged-prs?path=&sinceTag=                      -> MergedPr[]
POST /repo/conflict-assist   { repoPath, prNumber }        -> ConflictAssistResult
```

`/repo/conflict-assist` creates a worktree on the PR head and rebases it onto
the base. `status` is `clean` only when the base was refreshed from origin,
`clean_unverified` when a conflict-free result used an existing tracking ref or
local fallback, and `conflicts` when manual resolution is needed. The response
includes `base_source`, an optional `base_warning`, the conflicted-file list,
and an agent prompt; it never pushes or merges. None of it calls a model.

### Review, changelog and improvement scan (ego)

```
POST /repo/pr-review                 { repoPath, prNumber }   -> PrReviewResult
GET  /repo/changelog?path=&sinceTag=                          -> ChangelogResult
POST /repo/improvement-scan          { repoPath, focus }      -> ImprovementScanResult
POST /repo/create-issue-from-proposal { repoPath, proposal }  -> CreatedIssue
```

Each of the first three is **one unattended ego turn** (#795-320b) over the
`acp::oneshot` seam: the whole input goes inline, ego is offered no host tools,
and every permission request is refused. TUICommander stores no API key and makes
no provider HTTP call for any of them; which model runs is ego's configuration.

They are **not** desktop-gated — ego is reached over ACP, so `tuic-remote` serves
them too. `/repo/merged-prs` is unchanged and still a plain GraphQL query.

`PrReviewResult` carries `{ repo_path, pr_number, head_sha, summary, files[] }`,
each file `{ path, summary, findings[] }` and each finding
`{ path, line, hunk, severity, confidence, message }`. The confidence gate runs in
Rust before the response is built (default `0.7`, overridable with
`TUIC_REVIEW_CONFIDENCE_THRESHOLD`), so a finding that arrives has already passed
it. `head_sha` hashes the reviewed diff — it is not a git sha.

`ChangelogResult` is `{ markdown, json }`; `json` is `null` when ego answered in
prose only, which is a valid answer rather than an error.

An ego that cannot be reached is a `4xx`/`5xx` with ego's own sentence in the
error body — never a `200` with an empty result. `POST /repo/pr-review`,
`POST /repo/improvement-scan` and `POST /repo/conflict-assist` also emit
`review-progress`, `proposals-ready` and `conflict-assist-status` on `/events`
while they run — on **every** build. The routes are mounted in `build_router`,
which the desktop app serves, and a browser reading
`/events` is the only client a non-desktop build has: the desktop window emit is
gated on `feature = "desktop"`, the `event_bus` send never is (#808-84e1). They
are **not** in `shared_routes`, so the `tuic-remote` daemon does not serve them
at all (#810-4986).

`POST /ai/review/pr` and `POST /ai/improvements/scan` are gone with the engine
#784-0aec deleted; the `/ai/` prefix belonged to it, so the replacements sit
under `/repo/`.

`install_agent_mcp`/`remove_agent_mcp` (config-file writes, also no caller).

`GET`/`PUT /config/agents` read and write `agents.json`, including each agent's optional `prevent_alt_screen` override (`false` disables TUIC's screen control; absent means enabled). The route is in `shared_routes()`, so the `tuic-remote` daemon serves it too: a remote repository's agents run with that machine's `agents.json`, and the frontend loads it per connection. The `/config/agents/{agent}/…` sub-routes below stay desktop-only.

`GET /config/agents/{agent}/native-status-signals` returns `{ "enabled": boolean }`. `PUT` accepts the same boolean field for Claude or Codex and changes launch behavior for new sessions only. The existing `/hook-instrumentation` route remains the explicit global installer. Codex installation attempts exact native trust and preserves successful file installation if normal review remains necessary. Hook-state GET returns `{ "state": "reviewRequired" }` when canonical Codex files lack verified current native trust; `installed` requires CLI readback. Status reads never grant trust.

### List Agent Run Configurations

`GET /agent/run-configs` returns this host's saved profiles for known agent types,
sorted by profile name. Each array entry contains `agent`, `name`, `model`,
`is_default` and `when_to_use`. An unset model or note is `null`. Profiles
for agents hidden in the sidebar are included. The desktop server and
`tuic-remote` serve this route, and Tauri IPC `list_agent_run_configs` returns
the same array.

### No provider keyring routes

`/config/provider-key*`, `/config/slot-test` and `/config/ollama-models` were
removed with the provider registry (#784-0aec). TUICommander stores no model API
key and makes no provider HTTP call, so there is nothing for a browser or remote
client to proxy. Story 786-4a6d brings a provider list back (now on the Settings → AI Chat
page), configured against ego rather than against a registry of TUICommander's own.

The OAuth upstream flow (`start_mcp_upstream_oauth` / `cancel_mcp_upstream_oauth`) is
**not** mapped: `start` binds a loopback callback server and opens the OS browser, so
the redirect can't return to a remote/PWA client. Desktop drives it over IPC; browser
clients get a clean host-only error until the redirect UX is redesigned.

### Hash Password

```
POST /config/hash-password
Content-Type: application/json

{ "password": "..." }
```

Returns bcrypt hash string.

### Notification Config

Interactive config `PUT` routes below (except `/config/repositories`, which has
its own keyed mutation protocol) accept `{ "base": <last GET response>,
"config": <edited document> }`. The server computes the changes from `base` to
`config` and applies them to the latest file under its lock. Objects merge by
key, arrays replace whole, and JSON null deletes a key. A field unchanged by
this caller is never written. Clients should serialize their own overlapping
saves so each later request has the preceding desired document as its base.
`PUT /config` uses this same envelope. Its `GET` response omits secret values;
unchanged omitted secrets remain on disk. `PUT /config` refuses with `403 {"error":"confirmation_required"}` and writes nothing when the change adds authority that the Settings facade gates on owner confirmation (a new `ego_executable`, a widened `services.server|auth|tls|relay` setting, a new AI chat launcher executable, an added plugin HTTP destination, a new or changed custom launcher executable/args or a launcher turned on); make those edits through `POST /settings/action`. Clearing or narrowing such a setting stays writable. `POST /tunnels/profiles` refuses the same way when it changes a profile's `port`, turns `auto_connect` on or adds a forward (a new profile compares against an empty default one), and `PUT /mcp/upstreams` refuses an added, enabled or changed stdio upstream; HTTP upstreams, removals and ordinary tunnel fields stay writable.

```
GET /config/notifications
PUT /config/notifications
```

Load/save `NotificationConfig`.

### UI Preferences

```
GET /config/ui-prefs
PUT /config/ui-prefs
```

Load/save `UIPrefsConfig`.

### Config Defaults

```
GET /config/defaults
```

Both methods are available on the desktop server and the authenticated remote daemon.
`POST /config/defaults` returns the same shape with launch instruction previews
for a draft, including module switches and append-only additions in `agents`. The body is `{ "agents": <AgentsConfig>, "intent_tab_title": true,
"suggest_followups": true }`. Both marker flags are optional; omitted flags use
the server's current app config. No values are saved. The `launch_instructions`
section contains a resolved `default_text`, `required_markers`, and an
`effective_text` map for supported agents. Agent previews follow the same
override priority, marker flags, and `{VER}` replacement as launches.

Read-only. Returns `ConfigDefaults` — see `docs/backend/config.md` → "Config
Defaults" — for Settings "expert mode": `{ app, notifications, agent_settings,
repo_defaults, agents, github_accounts, dictation?, launch_instructions }`. `dictation` is present only on desktop
builds. `None` fields are omitted (`skip_serializing_if`); a missing key inside
a present object means `null`.

### Repository Settings

```
GET /config/repo-settings
PUT /config/repo-settings
```

Load/save per-repository settings.

### Repository Defaults

```
GET /config/repo-defaults
PUT /config/repo-defaults
```

Load/save default settings applied to new repositories.

### Check Custom Settings

```
GET /config/repo-settings/has-custom?path=/path/to/repo
```

Returns `true` if the repo has non-default settings.

### Repositories

```
GET /config/repositories
PUT /config/repositories
```

`GET` loads the repositories document. Every `PUT` must send the same versioned
`mutationVersion: 1` delta as desktop `save_repositories`: keyed
`repos`/`groups` entries carry `{id,before,after}`, while `repoOrder`,
`activeRepoPath`, and `groupOrder` optionally carry `{before,after}`. The
backend applies the delta to the latest document under the cross-process lock.
Different repository/group IDs and independent order membership changes
compose; incompatible changes to the same record return `409 Conflict` and a
malformed or unversioned delta returns `400 Bad Request`.

A successful `PUT` returns `{ "generation": <n> | null }`, the same reply as
desktop `save_repositories`. A `PUT` that actually moves the document broadcasts
`repositories-changed` `{ "generation": <n> }` and the `repositories_registration`
`settings-changed` notice with the same generation (subscribe with
`GET /events?types=repositories-changed`), so the other clients re-read the
document once instead of saving over it from a stale baseline, and the writer
skips the echo of its own save. A delta that was already applied changes nothing
on disk, is not announced, and returns `"generation": null`. See `docs/backend/config.md` for what a receiving client is allowed to
adopt.

### Stale-temp Repository Repair (#763-d219)

```
GET  /config/repositories/stale-temp
POST /config/repositories/stale-temp
```

`GET` returns `StaleTempCandidate[]` (`{path, displayName}`) — a read-only
preview, re-classified against the live document on every call, of rows that
match ALL of: local path absent, path under a recognized OS/project temp root,
`isGitRepo: false`, exactly one shell-only workspace with no terminals/saved
terminals/parent/commit state, and no user metadata (see `docs/backend/config.md`
for the exact classifier). Never mutates.

`POST` body `{"paths": ["/tmp/…", …]}` — the user-explicit repair. Re-validates
every named path against the classifier on the document as it stands on disk
*right now*; if even one no longer matches, the whole request is rejected with
`400 Bad Request` and nothing is written (no implicit or partial deletion). On
success it writes an exact pre-repair backup (`repositories.repair-backup-<UTC
timestamp>.json`) in the config directory, removes the validated rows from
`repos`/`repoOrder`/every group's `repoOrder` (and clears `activeRepoPath` if it
pointed at a removed row) in one write, returns `StaleTempRepairSummary`
(`{removed, backupPath}`), and broadcasts `repositories-changed` like `PUT
/config/repositories`. Requires local-or-authenticated like every other
mutating config route.

### Prompt Library

```
GET /config/prompt-library
PUT /config/prompt-library
```

Load/save prompt entries.

### Notes

```
GET /config/notes
PUT /config/notes
```

Load/save notes (opaque JSON, shape defined by frontend).

### Scratchpad

```
GET /config/scratchpad-path
```

Return the absolute path of the global scratchpad (`config_dir()/scratchpad.md`) as a JSON string. Creates the file empty when missing and never truncates it. The client reads and writes it through `/fs/read-editor-external` and `/fs/write-external`.

### Remote Connections

```
GET    /config/remote-connections
PUT    /config/remote-connections
DELETE /config/remote-connections/{id}
PUT    /config/remote-connections/{id}/password
PUT    /config/remote-connections/{id}/relay-pairing
GET    /config/remote-connections/{id}/password
POST   /config/remote-connections/{id}/token
POST   /config/remote-connections/{id}/install
DELETE /config/remote-connections/{id}/install
GET    /config/remote-connections/{id}/update
POST   /config/remote-connections/{id}/update
```

The configured remote machines and their vault password. The password is write
only: it goes to the OS credential vault keyed by the connection's UUID and is
never returned, never written to `connections.json` — `GET .../password` answers
whether one is stored, not what it is. `POST .../token` trades it for the remote
daemon's in-memory session token. Successful password set/clear requests publish
a value-free `settings-changed` event for `connections` after vault persistence;
a failed vault write publishes nothing. Deployment pairing-token creation and
persisted deployment-mode changes invalidate the same Settings section.
`PUT .../relay-pairing` takes `{ "bundle": "tuic-pair-v1:..." }`, the text printed
by `tuic-remote --relay-pair`. The bundle is parsed first; an unparsable one is
rejected, nothing is stored and nothing is published. It is kept in the vault
only (it holds the end-to-end secret) and an empty string forgets it. A
successful change publishes the same value-free `connections` event. The
connection status of a `relay` connection carries `relay_failure`
(`relay_unreachable`, `daemon_offline`, `pairing_rejected`, `link_lost`).
`PUT /config/remote-connections` takes `{ "base": null, "connection": {...} }`
for a new machine, or the loaded connection as `base` when editing. The server
merges only changed fields into that connection's latest locked record.

The install pair is SSH-only. `POST .../install` stages the matching release
binary, installs and starts a systemd user unit or launchd agent, and persists
`deploy = "installed"`. `DELETE .../install` stops and removes the service
files and persists `deploy = "on_connect"`. Pairing tokens stay in the credential
vault; neither response nor the connection document contains them.

`GET .../update` previews the selected daemon binary: `remote_build`,
`desktop_build` (version, target triple, SHA-256), `source` (`release` or
`local`), `session_count`, and `out_of_date`. The release asset is preferred;
when it is absent, a locally built sibling `tuic-remote` is accepted only for
the same target triple. `POST .../update` takes
`{ "confirmedSessions": N, "expectedSha256": "..." }`. A changed count or
binary after confirmation is rejected. Direct connections upload over the
authenticated daemon route; SSH connections use the existing SCP deployment.
The call returns after `/health` reports the new SHA-256, or an error if the
restart cannot be verified. Live remote PTY sessions are lost.

`DELETE /config/remote-connections/{id}` tears the live connection down before it
rewrites the store: status poll, mirror task, mirrored session rows, SSH tunnel
and session token all go, through the same `remote_runtime::teardown` the
disconnect route uses. Deleting a connected machine therefore needs no
disconnect first — and must not be given one, because the tunnel is keyed by the
profile the delete is about to remove.

### Remote Connection Runtime

```
GET    /config/remote-connections/status
POST   /config/remote-connections/{id}/connect
DELETE /config/remote-connections/{id}/connect
```

Live state, not configuration: `GET .../status` answers with one object per
connection — `{ id, status, base_url?, token?, protocol_version?, build?, out_of_date?, live_sessions?, update_notice?, update_in_progress?, error?, retry_after_secs?, step? }`,
where `status` is `disconnected | connecting | deploying | connected |
unauthenticated | error`. `error` is shown only for settled failures.
`retry_after_secs` is the rounded-up delay of a scheduled retry, present only
while waiting after a failure; it is omitted when a new attempt starts. `step` is present while deploying. `base_url`, `token`
and `protocol_version` are present **only** while
connected; `update_in_progress` is present as `true` while a manual or unattended update
owns the connection. The route and token fields answer "where do I send a call", and a
connection that is not connected has no such answer.

`POST .../connect` brings a connection up and `DELETE .../connect` takes it
down. Neither returns the new status: every transition is pushed as a
`remote-connection-status` event on `/events` SSE (and to the desktop window),
so one client connecting is visible to all of them.

Both directions are idempotent. A second `POST .../connect` while one is already
in flight is a no-op rather than a second handshake, and `DELETE .../connect` on
an unknown id creates nothing. A connect that fails stops the SSH tunnel it
started, so a bad password leaves no `ssh` process behind. A connection in
`error` keeps its poll: the daemon coming back is a `connected` push, not a
reconnect the user has to ask for.

These three routes are desktop-only — they are registered on `build_router`, not
in `shared_routes()`. A `tuic-remote` daemon is the far end of a remote
connection; it does not hold connections of its own.

### SSH Discovered Hosts

```
GET /tunnels/ssh-hosts/discovered
```

Returns `{ "hosts": [{ "host", "target", "user", "port", "source": "config | known_hosts" }], "hashed_count": n }`:
non-wildcard `~/.ssh/config` aliases plus plain `~/.ssh/known_hosts` names,
deduplicated by resolved `target` and port (`target` is the alias's `HostName`,
else the name itself). Names that start with `-`, contain control characters or
have a port outside 1-65535 are dropped; known_hosts is read up to 4 MiB and at
most 2000 of its names are listed. Hashed known_hosts entries cannot be
listed and are only counted. No host is contacted.

### SSH Host Status

```
GET /tunnels/ssh-hosts/status
```

Probes the `~/.ssh/config` aliases (at most 64) and returns
`[{ "host": "name", "target": "resolved", "port": 22, "auth": "shell | no_shell | auth_failed | unreachable" }]`.
known_hosts names are never probed in bulk.

```
POST /tunnels/ssh-hosts/probe   {"target": "10.0.0.5", "port": 2222}
```

Probes one entry of the discovered list, identified by `target` and `port`
(404 when it is not in the list). A known_hosts entry is probed with
`StrictHostKeyChecking=yes`.
The probe runs only on request, checks at most four hosts concurrently, uses
batch authentication with a five-second connect timeout, and caches results for
60 seconds.

### MCP Status

```
GET /mcp/status
```

Returns MCP server status (enabled, running, active sessions, connected MCP clients, maximum sessions). `tls_active` is true only while the current TCP listener serves with a loaded TLS configuration; Tailscale certificate capability does not set it. It becomes false when that serving task stops or is replaced. `native_tools` contains the unfiltered native MCP registry as `{name, summary, description}` entries, including disabled tools. `summary` is the first line of the full registry description. This Settings inventory is independent of upstream tools, collapse mode and progress tracking; MCP client discovery still applies all configured filters.

### Suspended Sessions

`POST /sessions/suspended` accepts the same request as IPC `suspended_session_action`, from loopback or an authenticated client.

- `{"action":"list"}` returns an object keyed by stable `tuic_session`. Each record contains `session_id`, `agent_type`, `cwd`, `worktree`, `agent_session_id`, `launch_command`, `alias`, `pane_slot`, `reason`, `name` and `shell`.
- `{"action":"suspend","sessionId":"...","metadata":{...}}` persists before ending an idle PTY and returns `{ok:true}`. Optional camelCase metadata contains `name`, `agentSessionId`, `agentLaunchCommand` and `paneSlot`; live backend state controls refusal and identity.
- `{"action":"resume","tuicSession":"..."}` verifies and spawns the replacement PTY, keeps its durable record until the session is ready and returns `{ok:true,session_id:"..."}`.
- `{"action":"forget","tuicSession":"..."}` removes a closed suspended tab. Without a live PTY it also ends an unfinished task of the session as failed and sends its parent one `exited` state change with `exit_reason:"close_requested"` and `exit_code:null`, and publishes `session-closed` with reason `suspended_closed`, so every connected client removes the suspended tab.
- `{"action":"sync","sessionId":"...","metadata":{...}}` retains live frontend metadata for later headless suspension.
- `{"action":"resolve_resume","agentType":"...","cwd":"...","tuicSession":"...","agentSessionId":"...","launchCommand":"..."}` returns `{cmd,verified}` for existing restart restoration consumers. Verification checks the saved launch profile's store; an unavailable session returns `cmd:null`.

Errors return HTTP 400 with `{error}`. MCP `session action=suspend` uses the same Rust operation without requiring a WebView or a frontend verdict. `session-suspended` precedes the close event so connected clients retain the tab.

### MCP Upstream Credentials

`PUT /mcp/upstreams` accepts optional write-only `credentials: [{server_id, token, header?}]` alongside `base` and `config`. Each credential must target a newly added HTTP server, with matching header metadata or Bearer auth. The backend validates the merged configuration under its cross-process lock before creating vault entries. Duplicate names and existing vault entries are rejected without replacement. Partial vault writes and config-save failures roll back new entries; a successful save then hot-reloads the upstream. Secrets never enter the config file.

`POST /mcp/upstreams/credential` accepts `{name, token, url, header?, replace?}`. It refuses to overwrite an existing vault entry by default. Use `replace: true` only for an explicit credential edit. Without `header`, it saves a Bearer credential. With `header: {name, credential_ref}`, it saves a secret header value in the upstream-scoped OS credential vault. `credential_ref` must be a UUID. `url` is required and must be HTTP or HTTPS. The vault entry binds the secret to that URL origin; requests to a different origin fail before sending. Old unbound credentials require re-saving or authorization. Names and values are validated without echoing values in errors.

`DELETE /mcp/upstreams/credential` accepts `{name, header?}` and removes that credential. Both return JSON `null` on success, matching IPC unit results. `POST /mcp/upstreams/reconnect` also returns JSON `null` on success. Config entries carry only `headers: [{name, credential_ref}]`; the API never returns header values.

### MCP Upstream Status

```
PUT /mcp/upstreams
Content-Type: application/json

{
  "base": { "servers": [...] },
  "config": { "servers": [...] }
}
```

`base` is the configuration previously loaded by the caller and `config` is its
desired result. The backend derives an ID-keyed three-way delta, then applies it
to the latest `mcp-upstreams.json` under the cross-process file lock. Removing a
server from `config` explicitly deletes that ID; removing an optional `auth`
field explicitly clears it. Fields and servers unchanged from `base` preserve
concurrent updates, including OAuth/DCR auth written by another process. After
the atomic write, the live registry hot-reloads the exact locked pre/post
configurations. Returns `200` with JSON `null`, `400` for invalid config or
duplicate IDs, and `500` for persistence or conflicting-add failures.

```
GET /mcp/upstream-status
```

Returns status and metrics for all upstream MCP servers (connecting, ready, circuit_open, disabled, failed).

### MCP Instructions

```
GET /mcp/instructions
```

Returns server guidance for the MCP bridge binary as `{"instructions": "..."}`. It uses the same producer as MCP initialize, without live terminal or peer inventory. Configuration and capability changes can change the guidance; use `session action=list` and `agent action=list_peers` for current inventory.

## Filesystem Endpoints

The sender-side `fs_transfer_remote_paths` coordinator is desktop IPC only (`INTENTIONALLY_UNMAPPED`), with no `/fs/transfer-remote` HTTP route. Data leaves the machine; Finder source paths cannot be gated to registered repository roots, so HTTP token holders must not trigger exfiltration. The desktop coordinator uses the existing authenticated daemon connection; only the receiving upload endpoint is exposed over HTTP.

`POST /fs/upload-copy?destDir=<absolute-directory>&name=<leaf-name>&directory=true|false` accepts a streamed, uncompressed tar body under the existing daemon authentication. All archive paths must start with `name`; only files and directories are accepted. Limits: 256 MiB of archive and extracted file data, 10,000 entries, two concurrent uploads. Destination resolution uses registered repository directory capabilities, rejects traversal and escapes through symlinks, and never follows a target symlink. Staging is removed on failure/disconnect; the completed top-level file or directory is published with a no-replace atomic rename. A concurrently created target is skipped; existing targets drain the bounded body before returning `skipped`. The upload is exempt from the global response timeout and aborts after 30 s without a body chunk. Its total receive budget is 17 minutes. A connection below roughly 2 Mbit/s cannot finish a 256 MiB drop within that budget. The concurrency permit lasts through extraction even if the handler is cancelled. Filenames use the receiver platform rules (POSIX permits colon and backslash); Windows rejects colon and backslash. Unix tar permissions are masked to `0755` for executable files/directories and `0644` for ordinary files, with the receiving umask applied and no privilege bits. Normal request-drop cleanup consumes the staging directory handle before removing its tree, including on Windows. Abrupt process termination (for example, kill -9) can leave a `.tuic-upload-<uuid>` directory in the destination; there is no startup sweep, and the leftover can be removed manually once no upload is running. Final directory permissions are applied after publication; a permission failure is logged and the already published copy remains successful. The sender uses the existing `tui-session` cookie header; tokens are absent from upload URLs and reqwest error text. No new listener or credential is created.

`POST /attachments/upload?kind=pty|acp&id=<pty-or-connection-id>&session=<acp-session-id>&name=<filename>`
streams a binary request body into `attachments/<session>/<timestamp>-<safe-name>`
under TUIC's data directory. `session` is required for ACP and omitted for PTY.
It returns `{ "path": "/absolute/path", "size": N, "notice"?: "..." }`.
The default per-file cap is 25 MiB (`attachment_max_bytes`), including uploads
without `Content-Length`; partial and empty files are removed on failure.
Uploads never touch the cwd or Git excludes. PTY close, kill and exit, ACP
conversation detach and connection settlement remove their uploads; startup
removes only directories whose recorded owner process is provably dead. Live or
unknown ownership is preserved, including concurrent instances sharing the data
directory. Symlinked attachment roots/sessions are rejected.
Legacy agents without a launch grant receive HTTP 409 with a new-session notice.
Ego PTY and ACP receipts carry a notice because ego currently cannot accept extra
read roots through invocation flags or ACP. Authentication matches the other shared HTTP routes.
For a mirrored remote PTY, a same-origin upload is forwarded to its connected
owner using that machine's existing credential and the configured attachment cap,
not the smaller JSON request cap. A disconnected owner returns HTTP 503; files
are never stored against a local substitute session.

```
GET  /fs/list?repoPath=/path/to/repo&subdir=src
GET  /fs/search?repoPath=/path/to/repo&query=main&limit=50
GET  /fs/search-content?repoPath=/path/to/repo&query=foo&caseSensitive=false&useRegex=false&wholeWord=false&limit=200
GET  /fs/search-content-all?query=foo&caseSensitive=false&limit=200   -> cross-repo BM25 over every ready index
GET  /fs/read?repoPath=/path/to/repo&file=src/main.rs
GET  /fs/markdown-image?repoPath=/path/to/repo&file=docs/images/chart.png -> image bytes
GET  /fs/read-external?path=/absolute/path/to/file
POST /fs/write         { "repoPath": "...", "file": "...", "content": "..." }
POST /fs/markdown-review-lines { "path": "/abs/review.md", "baseline": "...", "expected": "..." } -> "3, 7-9" | null
POST /fs/write-if-unchanged { "repoPath": "...", "file": "...", "expected": "...", "content": "..." } -> true | false (false: disk text differs from `expected`, nothing written)
POST /fs/create-file   { "repoPath": "...", "file": "..." }   (create_file; 500 when the path exists)
POST /fs/mkdir         { "repoPath": "...", "dir": "..." }
POST /fs/delete        { "repoPath": "...", "path": "..." } # removes final symlink itself, even when dangling
POST /fs/rename        { "repoPath": "...", "from": "...", "to": "..." }
POST /fs/copy          { "repoPath": "...", "from": "...", "to": "..." }   # /fs/rename, /fs/copy, /fs/copy-abs, /fs/move-abs answer 500 "Destination already exists: <path>" and change nothing when the destination exists
POST /fs/gitignore     { "repoPath": "...", "pattern": "..." }
GET  /fs/resolve-terminal-path?cwd=/repo&candidate=src/x.ts   -> ResolvedFilePath | null
POST /fs/resolve-terminal-paths { "cwd": "/repo", "candidates": [...] } -> (ResolvedFilePath | null)[]
POST /fs/resolve-markdown-link { "root": "/repo", "currentFile": "docs/readme.md", "href": "../guide.md#intro" } -> MarkdownLinkTarget
GET  /fs/stat?path=/absolute/path                              -> PathStat (exists/is_dir/size/modified_at)
POST /fs/warm-index    { "repoPath": "..." }                   -> { "ok": true } (fire-and-forget BM25 build; strategy-gated, see below)
POST /fs/write-external { "path": "/abs", "content": "..." }   -> { "ok": true }
POST /fs/copy-abs      { "from": "/abs", "to": "/abs" }        -> { "ok": true }
POST /fs/move-abs      { "from": "/abs", "to": "/abs" }        -> { "ok": true }
POST /fs/transfer      { "destDir": "/abs", "paths": [...], "mode": "move"|"copy", "allowRecursive": bool } -> TransferResult
```

### Bounded file reads

`GET /fs/read` accepts optional `offset` and `length` query parameters, both
unsigned 64-bit byte counts. Either parameter selects range mode. The default
`offset` is 0. The default and maximum `length` is 1,048,576 bytes (1 MiB).
Larger lengths are clamped; `clamped` is true only when the requested length
exceeds that limit. This endpoint uses query parameters, not the HTTP `Range` header.

Example: `/fs/read?repoPath=/repo&file=notes.txt&offset=1&length=2`, for a file
containing `inside`, returns HTTP 200:

```json
{"data":"bnM=","offset":1,"bytesRead":2,"totalSize":6,"hasMore":true,"clamped":false}
```

| Field | Meaning |
|---|---|
| `data` | Exact slice bytes as standard padded base64; no text conversion |
| `offset` | Requested byte offset, including offsets beyond EOF |
| `bytesRead` | Decoded byte count returned in this page |
| `totalSize` | File size in bytes from metadata on the opened file |
| `hasMore` | The end of this page is before `totalSize` |
| `clamped` | Requested `length` exceeded 1 MiB |

Next offset is `offset + bytesRead`. Zero length returns an empty page;
`hasMore` can still be true, so clients must request a positive length to advance.
At or beyond EOF the page is empty with `hasMore=false`. Split UTF-8 sequences
and binary bytes are preserved exactly. Reassemble bytes before text decoding,
or use a streaming decoder. A page reads at most its bounded length, even for
files above the editor size cap. Pages are independent reads, not a file snapshot;
concurrent changes can alter size or contents between pages.

Without either parameter the existing JSON text string and 10 MiB editor cap
remain unchanged. IPC text reads retain their existing contracts. Range mode uses the same repository path check as full reads: the
requested path must be relative, and absolute, drive, network and above-root
`..` paths are refused; owner symlinks are followed wherever they point. Existing authentication applies. Malformed, negative or overflowing
numbers return 400. Read/containment errors retain the existing 500 JSON error
shape; range mode also refuses non-regular files.

**Editor pages.** `GET /fs/read-editor?repoPath&file` and
`GET /fs/read-editor-external?path` accept the same optional `offset` and
`length` parameters and then return the same page object. IPC equivalents:
`read_editor_file_page { repoPath, file, offset, length? }` and
`read_editor_file_external_page { path, offset, length? }`. Without the
parameters, the whole-file text reply is unchanged: 250 MiB on the desktop
router, 10 MiB on the `tuic-remote` router. A page request refuses a file larger
than the 250 MiB editor limit with the same "too large" error, on both routers.
The external page route checks path syntax like the whole external read: a
relative or traversal path is refused with 400. The browser editor offers **Load in
pages** when the whole read is refused; it decodes pages with a streaming UTF-8
decoder and rejects the load when `totalSize` or the file's stat changes.

`/fs/warm-index` returns `{ "ok": true }` whether or not it scheduled anything.

`/fs/markdown-image` serves image MIME types up to 10 MiB for mobile Markdown previews. The requested file must be relative to the repository: absolute, drive, network and above-root `..` paths return 403. Symlinks are followed wherever they point, like other repository reads; image type, the 10 MiB size limit and authentication still apply. It uses the same HTTP authentication as the other filesystem routes.
Under the `disabled` or `active_only` index strategies it deliberately builds
nothing, so a repo switch cannot index behind a setting that asked it not to.
The `warm_content_index` IPC command applies the identical gate — the two
transports share one implementation so they cannot drift.

`/fs/search-content-all` reports why a repo produced nothing, so the UI can tell
"no match" apart from "not searched yet". Its result and every
`content-search-batch` carry `repos_searched`, `repos_pending`, and
`repos_indexing` — the last being the subset of `repos_pending` with a build
actually in flight. Only that subset justifies telling the user to retry; the
rest are waiting on a scheduling event that may never come.

Content-search results expose `match_start` and `match_end` as zero-based,
end-exclusive UTF-16 code-unit offsets within `line_text`. They can be passed
directly to JavaScript `String.slice`, including when text before the match
contains multibyte characters or non-BMP emoji.

Sandboxed filesystem operations for the file manager panel. `/fs/read-external` reads an arbitrary absolute path (not sandboxed to a repo).

Markdown review coordinates use the text before the first unsent local save, not Git history. `baseline` may be null; the range response is null when it is absent, no lines differ, or disk no longer equals `expected`. Deletion-only hunks name a surviving adjacent line (line 1 for an empty file). IPC and HTTP share the blocking-pool implementation; read/diff errors let the UI retain the whole-file prompt. Coordinates describe the captured saved document at send time; subsequent edits can move them while an agent request waits in the idle queue.

## Agent Usage Endpoints

```
GET /claude/usage?sessionId=<id>               -> UsageApiResponse (session profile rate limits, 5-min cache per profile; omitted id selects default; API-key sessions return the same `Claude API-key authentication` error as IPC without credential lookup or usage requests)
GET /claude/projects                           -> ProjectEntry[]
GET /claude/timeline?scope=all&days=7          -> TimelinePoint[] (hourly token aggregation)
GET /claude/session-stats?scope=current        -> SessionStats
GET /codex/usage                               -> CodexUsageApiResponse (rate-limit usage, 5-min cached)
GET /codex/stats                               -> CodexStatsResponse (token history + lifetime stats)
GET /grok/usage                                -> GrokUsageApiResponse (billing usage, 5-min cached)
```

### Terminal theme

```
POST /terminal/theme-colors   {foreground:[r,g,b], background:[r,g,b], cursor:[r,g,b]}
```

Publishes the resolved terminal theme so the emulator can answer OSC 10 / 11 /
12 colour queries. Not session-scoped: one window, one palette.

This is not cosmetic. An app asks for the background with `OSC 11 ; ? ST`
followed by `ESC[c` as a fence — DA is universally supported, so a DA reply
arriving with no colour reply before it is meant to mean "this terminal cannot
answer". A terminal that stays silent therefore never reads as "no", and the
probe simply retries: Claude Code re-sent the pair every ~1.2 s for the whole
life of a session, and every DA reply it triggered was written into the PTY as
if typed. Until the frontend posts here, the emulator answers from a dark
default — a plausible wrong colour ends the probe, silence does not.

Powers the Claude Usage dashboard in browser/PWA/remote. `scope` is `"all"`,
`"current"`, or a project slug. `timeline`/`session-stats` are desktop-only Tauri
commands; the handlers call non-gated `*_impl` siblings so they also serve the
remote daemon.

Both Codex routes launch the documented Codex App Server over JSONL and request
`account/rateLimits/read` plus `account/usage/read` in one cached snapshot. The
Codex CLI owns OAuth, refresh, and its upstream protocol; TUIC never reads
`~/.codex/auth.json` or calls private ChatGPT backend routes. The response keeps
the existing snake-case TUIC transport shape, but fields that the official
surface does not expose remain `null` rather than being inferred.

`/grok/usage` launches `grok agent stdio` briefly and calls Grok Build's
`_x.ai/billing` ACP extension. It returns billing-period utilization,
subscription tier, on-demand amounts, and prepaid balance. This process is
telemetry-only and does not change the PTY routing of interactive Grok tabs.

Antigravity CLI has no corresponding endpoint: its `/stats` and `/usage` commands are
session-local UI data, not a stable account quota contract. TUIC therefore does
not expose an Antigravity account-usage route.

`/fs/read-external` and `/fs/read-editor-external` read any absolute local text file the owner can read, for every authenticated caller (loopback and network), matching the desktop IPC reads. HTTP authentication and the Host/Origin boundary still apply. A traversal (`..`), NUL or relative path gets a 400 before any read. Markdown link clicks use `/fs/resolve-markdown-link` to decode `tuic://open/` before the normal local filesystem checks. Image previews use the existing authenticated, directory-scoped `/fs/markdown-image` route.

**Absolute-path write boundary.** `/fs/write-external`, `/fs/copy-abs`, and `/fs/move-abs` are gated to **registered repository roots** for the HTTP boundary (a 403 otherwise), although the absolute-path reads are not confined. The gate rejects traversal syntax (`..`), NUL bytes, and relative paths *before* the containment check: containment is `Path::starts_with`, which is purely lexical, so `/repo/../../etc/passwd` is "inside" `/repo` by components while the OS resolves it far outside. Paths are deliberately **not** canonicalized — a symlink inside a registered repo that points outside it is an accepted design decision in this project. `/fs/transfer` gates only its `destDir` — sources are commonly external (a file dragged in from the desktop). `/fs/stat` and `/fs/resolve-terminal-path` return only metadata (no content) so they are not repo-gated; both also refuse macOS TCC-protected directories. `/fs/resolve-terminal-path` returns JSON `null` on a miss (`Option<ResolvedFilePath>`). `/fs/resolve-terminal-paths` is its batched sibling and is a POST for one reason: a whole terminal screen's candidates do not fit a query string, and being able to send many of them is the point. It answers **positionally** — the array it returns has one entry per input candidate, in order, `null` where that candidate resolved to nothing — so a caller may index the response by the index of the request.

`/fs/resolve-markdown-link` returns a tagged `kind` (`heading`, `file`, `missing`, `external`, or `blocked`). It decodes path and fragment separately, resolves relative to the source file, permits local symlinks outside the root, and returns UNC/network paths as `{ kind: "external", target }` before filesystem access; the client opens them only after owner confirmation. Device and verbatim namespaces (`\\.\`, `\\?\`) stay `blocked`.

## Monitoring Endpoints

### Health Check

```
GET /health
```

Returns `{ "ok": true, "uptime_secs": N, "session_count": N, "protocol_version": 1, "build": { "version": "...", "target": "...", "sha256": "..." }, "socket_path"?: "...", "instance_id": "<uuid>", "survive_secs"?: N }`.

The one route served without a credential. `instance_id` identifies the running
**process** (minted at startup, not derived from the instance id or the config
directory): a remote connection compares it against its own before mirroring and
refuses a base URL that resolves back to itself. A daemon that omits the field is
older than the check and still connects.

The daemon hashes its running executable once at startup, so `build.sha256`
identifies the process that answered even after an update stages a new file.
`POST /remote/update` exists only on the daemon router. It needs the same
session token as PTY access, supplied only as a `tui-session` cookie (a
`?token=` query is rejected with 401 on this route and on `/fs/upload-copy`), and the `x-tuic-target`, `x-tuic-sha256`, and
`x-tuic-confirmed-sessions` headers. It streams at most 512 MiB into the
daemon executable's own directory, verifies the hash and current session
count, and atomically promotes the file before restarting. Windows currently
returns 501 because a running executable cannot be replaced there.

`survive_secs` is present when `tuic-remote` was launched with an idle lifetime.
Desktop-managed SSH deployment sets the vault pairing token as this daemon's
session token, so the same `?token=` contract protects every authenticated HTTP,
SSE and WebSocket route without a separate pairing bypass.

### Orchestrator Stats

```
GET /stats
```

Returns `{ "active_sessions": N, "max_sessions": 50, "available_slots": N }`.

### Session Metrics

```
GET /metrics
```

Returns `{ "total_spawned": N, "failed_spawns": N, "bytes_emitted": N, "pauses_triggered": N }`.

### Raw PTY Capture

`POST /diagnostics/capture` accepts `{ "enabled": true, "session_id"?: "<id>" }`
to start recording one or all sessions; `{ "enabled": false }` stops it.
`GET /diagnostics/capture` reports the active directory, session filter and
bytes recorded. Captures default to `<config dir>/captures/<id>.tcap`.
Set the process environment variable `TUIC_CAPTURE_DIR` to an absolute path
before launch to select another directory. A relative value returns
`{ "enabled": false, "error": "TUIC_CAPTURE_DIR must be absolute" }` on enable.

### Local IPs

```
GET /system/local-ips
```

Returns local network interfaces and addresses, ranked for pairing and phone secret
entry: active Tailscale HTTPS, Wi-Fi/LAN, HTTP-only Tailscale, then other
networks. Equal-ranked entries retain interface order. All candidates remain
available for manual selection; an empty list means no detected address.

### Local IP (Primary)

```
GET /system/local-ip
```

Returns the preferred local IP address (single value).

### Home Directory

```
GET /system/home-directory
```

Returns the serving machine's home directory as a JSON string. The remote repository picker uses this route through the selected connection.

## Watcher Endpoints

### Head Watcher

```
POST   /watchers/head?path=/path/to/repo
DELETE /watchers/head?path=/path/to/repo
```

Start/stop watching `.git/HEAD` for branch changes. Browser-only mode.

### Repo Watcher

```
POST   /watchers/repo?path=/path/to/repo
DELETE /watchers/repo?path=/path/to/repo
```

Start/stop watching `.git/` for repository state changes. Browser-only mode.

### Directory Watcher

```
POST   /watchers/dir?path=/path/to/directory
DELETE /watchers/dir?path=/path/to/directory
```

Acquire/release a shared nonrecursive directory watch for file changes (create/delete/rename). Pair each successful POST with one DELETE. A path shares one native watcher across IPC and HTTP consumers; only the last release stops it. Emits `dir-changed` SSE events. Used by the File Browser panel for auto-refresh.

### Hot Repos

```
PUT /watchers/hot-repos
```

Body: `{"paths": ["/path/to/repo", ...]}`

Updates the set of "hot" repository paths (repos with active terminals). Cold repos (not in this set) get throttled watcher debounce (15s vs 1.5s) and reduced GitHub polling frequency (~10min vs ~1min). HTTP equivalent of the `set_hot_repos` Tauri command, served by both the desktop server and `tuic-remote` — a browser client of the desktop app needs it just as much as a remote one.

### Every `/ai/*` route is unmounted (#784-0aec)

`GET/PUT /ai/chat/config`, the `/ai/chat/conversation*` CRUD, the per-chat and
per-session token WebSockets, `/ai/watchers*`, `/ai/conversation/*`,
`/ai/session-knowledge`, `/ai/knowledge/*`, `/ai/scheduler/config`,
`/ai/suggestions/toggle`, `/ai/triage/run`, `/ai/improvements/scan` and
`/repo/create-issue-from-proposal` are all gone, together with the Rust modules
behind them. Nothing under `/ai/` is served.

`build_router` is the authority, and the route parity gate holds the two halves
together: `command_table_paths_all_hit_a_registered_route` `PATCH`-probes every
path `src/transport/commandTable.ts` can produce, so a `COMMAND_TABLE` entry pointing at a
removed route fails the Rust suite rather than 404-ing at runtime.

The ACP routes are the replacement surface — see **ACP endpoints** — and they
carry no provider configuration: TUICommander launches one ego executable named
by `ego_executable` in `app_config.json` and holds no API key.

## Agent Endpoints

### Verify Agent Session

```
POST /agents/verify-session
Content-Type: application/json

{ "agentType": "claude", "sessionId": "af467730-5e79-49d9-8a17-ebd94c99f262", "cwd": "/work/project", "agentPid": null, "envOverrides": { "CLAUDE_CONFIG_DIR": "/profiles/work" } }
```

Returns a JSON boolean. `agentPid` is a live process ID when available and `null` after restart; `envOverrides` carries the saved launch profile so verification reads the same session store the agent used. The same fields apply to Codex (`CODEX_HOME`) and agy (`HOME`).

### Detect All Agents

```
GET /agents
```

Returns detected agent binaries and installed IDEs.

### Detect Specific Agent

```
GET /agents/detect?binary=claude
```

Returns `{ "path": string|null, "version": string|null, "supports_no_alt_screen": boolean }` for a specific agent binary name or absolute executable path. Detected paths name regular files, never directories. Codex and Grok probe `--no-alt-screen`; OpenCode probes the `--mini` flag, then the `mini` subcommand. Successful help results are cached per executable version. A failed probe warns once and is retried after a short cooldown; each attempt has a two-second deadline. An absolute path checks that exact installed version.

### Prepare Agent Launch Arguments

```
POST /agents/launch-args
Content-Type: application/json

{ "agentType": "codex", "binaryPath": "codex", "args": ["resume"] }
```

Returns the argument array with the agent's supported native-scrollback option inserted before an interactive subcommand. An explicit option, a disabled per-agent `prevent_alt_screen` setting, or a non-interactive subcommand leaves the array unchanged. The removed `allowAltScreen` request field is rejected, as is `allow_alt_screen` on HTTP agent spawn. The desktop `prepare_agent_launch_args` command uses the same Rust builder. Remote HTTP callers must authenticate.

### Detect Installed IDEs

```
GET /agents/ides
```

Returns list of installed IDEs.

### Batch Detect Agent Binaries

```
POST /agents/detect-all
Content-Type: application/json

{ "binaries": ["claude", "codex"] }
```

Returns `{ "<binary>": { "path": string|null, "version": string|null, "supports_no_alt_screen": false }, ... }`.
Detection runs in parallel and skips version lookup for speed; use
`GET /agents/detect` when the version matters. Blank names are dropped, so a name
that was sent may be absent from the map.

### Open Path in Application

```
POST /agents/open-in-app
Content-Type: application/json

{ "path": "/repo/src/main.rs", "app": "vscode", "line": 42, "col": 7 }
```

Opens the path in an IDE, terminal or file manager. `line` and `col` are optional
and only used by editors that support them. An unknown `app` is rejected before
anything is spawned. Returns `null` on success, matching the `open_in_app` command.

## Dictation Endpoints

The HTTP routes and Tauri commands share the root dictation adapter. The `tuic-dictation` crate supplies the audio and speech domain without changing these route shapes.

Desktop-only: audio capture and the whisper model live behind the `desktop`
feature, so the remote daemon serves none of these. Every response is exactly what
the matching `dictation::commands` Tauri command resolves to — a bare string for
`inject`, `null` for the commands that return nothing — because
`src/stores/dictation.ts` reads both transports with the same code. Before the app
handle is up, every state-touching route answers `503`.

The dictation config field hands_free_listening (default true) selects hands-free capture versus a replies-only conversation, and hands_free_spoken_replies (default true) is shared
by IPC and HTTP. Off cancels speech and refuses new replies without disarming
capture. Speech status reports available=false and unavailableReason. The
MCP voice tool includes these fields on refused speak requests. Edge HTTP
401/403 starts a five-minute cool-down across queue rebuilds; status names
the rejection and the five-minute policy.

```
GET  /dictation/status                              -> DictationStatus
GET  /dictation/models                              -> ModelInfo[]
POST /dictation/models/download  { "model": "..." } -> "Downloaded to <path>"
POST /dictation/models/delete    { "model": "..." } -> "<deletion message>"
GET  /dictation/speech/assets                       -> SpeechAssetInfo[]
POST /dictation/speech/assets/download  { "asset": "..." }
                                                    -> "Installed to <path>"
POST /dictation/speech/assets/cancel    { "asset": "..." }
                                                    -> "<cancellation message>"
POST /dictation/speech/assets/delete    { "asset": "..." }
                                                    -> "<deletion message>"
GET  /dictation/speech/voices?language=it           -> VoiceChoice[]
POST /dictation/speech/voices/import    { "language": "it", "name": "...", "dataBase64": "..." }
                                                    -> "<import message>"
POST /dictation/speech/voices/delete    { "language": "it", "name": "..." }
                                                    -> "<deletion message>"
POST /dictation/speech/voices/preview   { "language": "it", "voice": "...", "text": "..." }
                                                    -> null
POST /dictation/speech/speak     { "text": "...", "turn": 3 }
                                                    -> SpokenReply
POST /dictation/speech/stop                         -> SpeechStatus
POST /dictation/speech/pause                        -> SpeechStatus
POST /dictation/speech/resume                       -> SpeechStatus
GET  /dictation/speech/status?utterance=7           -> SpeechStatus
POST /dictation/start          { "source": "fn" | "hotkey" | "ui" } -> null
POST /dictation/stop                                -> TranscribeResponse
GET  /dictation/corrections                         -> { "<from>": "<to>", ... }
PUT  /dictation/corrections      { "map": { ... } } -> null
GET  /dictation/devices                             -> AudioDevice[]
POST /dictation/inject           { "text": "..." }  -> "<corrected text>"
GET  /dictation/config                              -> DictationConfig
PUT  /dictation/config           {base, config}     -> null
GET  /dictation/hands-free                          -> HandsFreeStatus
GET  /dictation/hands-free/default-notice           -> string
POST /dictation/hands-free/arm   { "sessionId": "...", "owner": "..." }
                                                    -> HandsFreeStatus
POST /dictation/hands-free/disarm                   -> HandsFreeDisarmed
GET  /dictation/hands-free/audio?owner=<id>         -> WebSocket upgrade
```

`POST /dictation/stop` stops the recording and transcribes it, returning
`{ text, skip_reason, duration_s, truncated_s }`. A final transcription gate's
`skip_reason` is returned unchanged. A capture without 200 ms of activity at
the configured transcription RMS floor returns `no sustained speech` before
Whisper; an empty successful transcription uses
`no speech detected`. `PUT /dictation/config` takes the loaded `base` and
edited `config`; unchanged keys survive a concurrent save.

The speech-asset routes take `asset`, an id from the catalogue in
`dictation::speech::assets`. That is an allowlist, not a hint: an unknown id is
a `400`-shaped error string rather than a path or a URL built from what the
caller sent. `download` is minutes long and streams nothing back — progress
arrives as `speech-download-progress`, on the desktop window **and** on
`/events`, carrying `{ asset, downloaded, total, percent }`, then one final `{ asset, done: true }`
whether the download succeeded or failed. That last event is how a client that
did not start the download ends its bar; it carries no outcome, so re-read
`GET /dictation/speech/assets` for the new state. The Whisper-model
download beside it pushes `dictation-download-progress` with the same body minus
`asset`.

`SpeechAssetInfo` is **snake_case on the wire** — it carries no serde rename,
unlike `SpeechStatus` and `HandsFreeStatus` beside it. Its `language` is the
**Whisper language code** (`"it"`), null for the runtime library: the same
alphabet as `DictationConfig.language` and `SpeechStatus.language`, so a client
can join an asset to the configured language directly. For a language, `voices`
lists the voice it ships. `get_speech_assets` also lists every catalogue voice
(`kind: "voice"`, `language` = its language's code, `voice` = the voice name),
which the download routes above accept like any other asset.

### Voices

`language` is the Whisper code on all four routes.

- `GET /dictation/speech/voices?language=` answers the voices the language can
  speak with now — the values `speech_voice` may be set to — as
  `[{ id, source }]`, `source` being `"default"`, `"downloaded"` or `"user"`.
  It is `[]` while the language itself is not fully downloaded.
- `POST /dictation/speech/voices/import` stores a voice file the user chose. The
  body carries the whole file as base64 under `dataBase64`, the same camelCase
  key as the IPC argument. **This route alone accepts a body of about 85 MiB**
  (`SPEECH_VOICE_IMPORT_BODY_BYTES`: a 64 MB file in base64 plus 64 KiB); every
  other route keeps the 2 MB limit. The server checks the name, the size and
  whether the file fits the language's model before it stores anything, and
  refuses with the reason otherwise.
- `POST /dictation/speech/voices/delete` removes a user voice file. Absent is
  success.
- `POST /dictation/speech/voices/preview` speaks `text` (at most 200 characters)
  in `voice` on the speaker of the machine that runs TUICommander, with the saved
  loudness settings. It needs no hands-free conversation and does not change the
  saved voice. It is refused, not queued, while a hands-free reply is queued,
  rendering or playing.

### Spoken replies

The three speech routes are the browser/remote half of `speak_reply`,
`stop_speech` and `get_speech_status`, and carry the identical payloads — the
same store code reads both transports.

`POST /dictation/speech/speak` takes `{ text, turn? }` and answers
`SpokenReply { utteranceId, state, error?, turn }`. `state` is what the queue
knows at that instant, which is `"queued"` and never `"finished"`: accepting a
reply is not the user hearing it. Poll `GET /dictation/speech/status?utterance=`
with the id to learn the outcome — `finished`, `interrupted` (normal, the user
talked over it) or `failed`. An id the conversation no longer remembers comes
back as `"unknown"`, which is a different answer from "you asked about nothing".

`turn` is optional and refuses a reply written for a turn the user has already
talked over; omitting it means "now". `POST /dictation/speech/stop` stops
immediately, drops the queue and opens a new turn, returning the `SpeechStatus`
so the caller learns that turn.

All three are answerable at any time: with nothing armed, or with no working
voice, `status` reports `available: false` and names the reason rather than
failing.

Polling is no longer the only way to learn the outcome: every transition is
pushed as `speech-utterance`, carrying the same `SpokenReply` body this route
returns, on the desktop window and on `/events`. It is emitted by the render
thread that performs the transition rather than by `speak` — `finished` and
`interrupted` happen long after `speak` returned — so a client that subscribes
sees `queued → rendering → speaking → finished` without asking.

`SpeechStatus.language` is the two-letter code this conversation is being held
in: the dictation setting when it names one, and what Whisper detected when the
setting is `auto`. Empty means nobody has spoken yet under `auto` — the one
state in which no reply can be spoken, reported as `available: false` with a
reason naming Auto rather than filled in with a default. Neither the speak
payload nor the `voice` MCP tool takes a language or a voice: the language comes
from this field and the voice from the `speech_voice` setting, and a second
source would disagree with them the first time the user switched languages.

`speech_voice` names one of the voices the configured language ships, reported
in `voices` by `GET /dictation/speech-assets`. Empty — what every configuration
written before the setting existed says — means the first voice that language
ships. A name the language does not ship is refused with a message that lists
what it does ship, rather than being replaced by a voice nobody chose.

`PUT /dictation/config` with a different `language`, `speechCommand` or
`speech_voice` drops the voice built for the previous one, cancelling whatever
it was speaking. Every other field leaves it alone.

### Hands-free

`POST /dictation/hands-free/arm` binds the delivery target and the audio owner,
and opens a generation. It does **not** open a microphone. A target that cannot
take a Compose entry — an unknown session, or a session that is not running an
agent — is refused with the error the Tauri command returns, so the two
transports reject the same cases.

`owner` is the caller's own endpoint identity: a remote client that arms here
binds *itself*, so a later disconnect can disarm the mode it owns. Both fields
are bounded at 256 bytes and may not be blank. **Open the audio socket below
first** — arming an owner with no socket is refused with `No client is connected
for audio owner '<owner>'`, because the backend will not substitute the server's
own microphone for a client's (see `docs/backend/dictation.md`).

`POST /dictation/hands-free/disarm` disarms the whole mode and drops the
transcript that never reached the model (`discardedPending`). It is idempotent:
the second call reports `wasArmed: false`. Spoken turns are typed straight into
the bound agent's composer — busy or not — and never parked in the Compose
queue, so there is nothing to cancel and nothing typed can be taken back.

Both bodies are the structs `dictation::commands` serializes, camelCase on the
wire and identical on both transports:

- `HandsFreeStatus { armed, listening, phase, sessionId, owner, generation, pendingText, holdBackMs, error, deliveredTurns, droppedTurns }`
- `HandsFreeDisarmed { wasArmed, generation, discardedPending, discardedCapture, status }`

`pendingText` is the turn waiting out its hold-back, or held by a permission
dialog or a draft in the composer (phase `holding_back`) until it can be typed.
With an activation phrase, `holdBackMs` reports the effective minimum of 5000
ms, even when the saved hold-back setting is shorter. A continuation that
starts before that deadline joins the same pending turn.

`wake_confirmed` acknowledges a recognized leading activation phrase during open
capture; it does not admit or submit the final transcript. VAD alone remains
`capturing`. Both capture sources use the same bounded prefix recognition.

`phase` is one of `disarmed`, `waiting`, `capturing`, `wake_confirmed`, `transcribing`,
`holding_back`, `delivered`, `error`.

`deliveredTurns` counts spoken turns typed into the composer and
`droppedTurns` counts turns the activation phrase dropped. Both are monotonic
for the life of the backend process and are never reset on arm, so a client
detects a turn by comparing two polls — the earcons key on them, because a
`delivered` phase can be overwritten before the next poll and a drop has no
phase at all. `hands_free_earcons` in the dictation config (default `true`)
turns them off; only the frontend reads it.

Arming and disarming also tell the bound model so, unless
`hands_free_notify_model` is `false` in the dictation config (it defaults to
`true`; `DictationConfig` is snake_case on the wire, unlike the two structs
above). The start notice is typed like a spoken turn; a dialog or a draft holds
it in the mode, ahead of any turn, and a disarm that arrives first drops it — in
which case no end notice is sent, because the model never read the start one.
`hands_free_start_notice` replaces the start notice's text (empty means the
built-in one, which `GET /dictation/hands-free/default-notice` returns as a JSON
string); Rust folds it to one line before it is typed.
`error` carries the reason when the queue refuses a notice; arming still
succeeds. Turning the setting off never leaves speech running: a disarm revokes
it either way.

### The client's microphone and speaker (832-e730)

`GET /dictation/hands-free/audio?owner=<id>` upgrades to the WebSocket that
*is* a browser client's audio hardware, seen from the conversation's side. It
carries capture up and replies down on one socket, in both directions at once.

| Direction | Frame | Meaning |
|---|---|---|
| up | binary | `f32` little-endian samples, mono, **16 kHz** |
| up | `{"type":"playback-ended","sequence":"1"}` | the reply finished playing |
| down | binary | `u32` little-endian sample rate, `u64` little-endian reply sequence, then `f32` little-endian samples |
| down | `{"type":"stop"}` | stop playing and drop anything queued |
| down | `{"type":"pause"}` | hold the reply where it is, and any that arrives |
| down | `{"type":"resume"}` | continue from where it was held |

Replies append on the browser audio clock; they do not replace active audio or
wait for a JavaScript `ended` callback to start the next buffer. Each completed
reply acknowledges its sequence as a decimal string (preserving all 64 bits).
Sequences increase for the socket lifetime, including across stop controls. Old,
duplicate and unknown acknowledgements cannot finish newer queued audio. The
server fallback deadline adds queued durations and preserves the remainder
across pause/resume. Reload browser clients when updating the backend: the
sequence-bearing binary format replaces the previous four-byte-only header.

The downlink carries its own rate because it is not the uplink's: the engine
renders at 24 kHz and the client resamples. A reply decoded at the capture rate
plays 50% slow — audible to a person, invisible to an assertion about lengths.
A trailing partial sample on the uplink is ignored rather than rejected.

`owner` must be present, non-empty and **not** the literal `desktop`; both
violations are a `400`. Registering as `desktop` would let a remote client
impersonate the machine's own endpoint, which is the one owner that means local
hardware.

Opening a second socket under an owner that already has one replaces it and
disconnects the first, so the conversation the first socket held disarms with
`OwnerDisconnected` rather than silently following the new client. Closing the
socket does the same. There is no reconnect window: a conversation belongs to a
socket, not to a name.

Playback here is best-effort by construction — the server can stop *sending*,
but only the client can stop *playing*. The `playback-ended` ack is what lets
the backend see the end of a reply; without it the utterance stays `speaking`
until its rendered duration elapses.

## Desktop Integration Endpoints

Desktop-only, like the three commands they mirror: the relay client, the audio
output and the updater are all gated on the `desktop` feature.

### Relay Status

```
GET /system/relay-status
```

Returns `{ "enabled": bool, "connected": bool, "url": string, "session_id": string }`.
Shares one body with the `get_relay_status` command, so the two transports cannot
drift.

### Play Notification Sound

```
POST /system/notification-sound
Content-Type: application/json

{ "sound": "question", "volume": 0.5, "device": "Studio Display Speakers" }
```

`sound` is one of `question`, `completion`, `error`, `warning`, `info`,
`attention`. `device` is the chosen audio output; `null` or omitted uses the
system default. Returns `null`, matching the command. HTTP always plays the built-in tone. Only desktop IPC can select a local file.

### Check Update Channel

```
GET /system/check-update?channel=nightly
```

Returns `{ "available": bool, "version": string|null, "notes": string|null, "release_page": string|null, "not_found": bool }`.
Channels are `beta` and `nightly`. Beta returns the immutable versioned release page for downloads. Channel URLs are hardcoded — no user-supplied URL is accepted. An unpublished
channel is `not_found: true`, not an error; an unknown channel name is a 500.

## Prompt Endpoints

### Process Prompt

```
POST /prompt/process
Content-Type: application/json

{ "content": "...", "variables": { ... } }
```

Substitutes `{{var}}` placeholders in prompt text.

### Extract Variables

```
POST /prompt/extract-variables
Content-Type: application/json

{ "content": "..." }
```

Returns list of `{{var}}` placeholder names found in content.

## Plugin Endpoints

### List Plugins

```
GET /plugins/list[?plugin_ids=<URL-encoded JSON string array>]
```

Returns an array of valid plugin manifests. Omit `plugin_ids` for full discovery;
pass a JSON string array to read only those plugin IDs. An empty array returns no
plugins. Invalid JSON returns 400. IPC uses the same optional `pluginIds` array.
Payload digests reuse unchanged file hashes by modification time and size.

### Plugin Development Guide

```
GET /plugins/docs
```

Returns the complete plugin development reference as `{"content": "..."}`. AI-optimized documentation covering manifest format, PluginHost API, structured event types, and example plugins.

### Plugin Data

```
GET /api/plugins/:plugin_id/data/*path
```

Reads a plugin's stored data file. Returns `application/json` if content starts with `{` or `[`, otherwise `text/plain`. Returns 404 if the file doesn't exist. Goes through the same auth middleware as all other routes.

**Note:** `write_plugin_data` maps to `POST /api/plugins/:plugin_id/data/*path`; `delete_plugin_data` has no HTTP route (no frontend caller). Data is sandboxed to `~/.config/tuicommander/plugins/{plugin_id}/data/`.

### Plugin RPC (host capabilities, story 071)

Browser/PWA parity for the plugin host RPC surface. Every route is `:plugin_id`-scoped
and reuses the same per-plugin sandboxing as the Tauri commands (`plugin_fs.rs` absolute-path
resolution with a `$HOME` jail for writes and renames, `plugin_http.rs` allowed-URL check, `plugin_exec.rs` binary whitelist).

```
GET  /api/plugins/:plugin_id/fs/read?path=<p>                     -> string        (plugin_read_file)
GET  /api/plugins/:plugin_id/fs/read-base64?path=<p>&maxBytes=<n> -> string        (plugin_read_file_base64; maxBytes optional, 10 MiB default, 512 MiB host ceiling)
GET  /api/plugins/:plugin_id/fs/tail?path=<p>&maxBytes=<n>        -> string        (plugin_read_file_tail)
GET  /api/plugins/:plugin_id/fs/list?path=<p>&pattern=&sortBy=    -> string[]      (plugin_list_directory)
POST /api/plugins/:plugin_id/fs/write    { path, content }        -> { ok }        (plugin_write_file)
POST /api/plugins/:plugin_id/fs/write-base64 { path, content, maxBytes? } -> { ok } (plugin_write_file_base64; 10 MiB default, 512 MiB host ceiling, atomic replace)
POST /api/plugins/:plugin_id/fs/rename   { from, to }             -> { ok }        (plugin_rename_path)
POST /api/plugins/:plugin_id/build-artifacts/scan   { repoPaths, forceRefresh? } -> BuildArtifact[]
POST /api/plugins/:plugin_id/build-artifacts/delete { path, repoPaths } -> { ok }
POST /api/plugins/:plugin_id/build-artifacts/trim   { path, repoPaths } -> { ok }   (intermediates only; keeps executables)
POST /api/plugins/:plugin_id/exec        { binary, args, cwd?, timeoutMs? }   -> string        (plugin_exec_cli; timeoutMs 1..3600000, default 30000; 4 concurrent per plugin)
POST /api/plugins/:plugin_id/http        { url, method?, headers?, body?, account? } -> HttpResponse
GET  /api/plugins/:plugin_id/pty/output?sessionId=<id>&maxLines=  -> string        (plugin_read_session_output)
POST /api/plugins/:plugin_id/register    { capabilities }         -> { ok }
POST /api/plugins/:plugin_id/unregister                           -> { ok }
GET  /api/plugins/:plugin_id/readme                               -> string | null
```

Build-artifact scans normalize the root set, share an in-flight scan across callers,
and reuse completed results for 30 seconds. Set `forceRefresh: true` to bypass a
completed cached result; a scan already running for the same roots remains shared.

Intentionally **not** mapped (native/host-only, stay Tauri-only): `plugin_watch_path` /
`plugin_unwatch` (change events need AppHandle/WS delivery), `plugin_read_credential`
(OS keychain), and user-plugin install/uninstall (`install_plugin_from_*`,
`uninstall_plugin` — local-FS install + AppHandle emit). `delete_plugin_data` is unmapped
for lack of a frontend caller (YAGNI).

### Plugin Output Watchers

```
POST /api/plugins/output-watchers
Content-Type: application/json

{
  "client_id": "b7d1…",
  "seq": 3,
  "watchers": [{ "id": "w0", "pattern": "model is at capacity", "flags": "i" }]
}
```

Replaces the compiled OutputWatcher set the PTY reader thread matches lines against
(`set_plugin_output_watchers`). `pattern` and `flags` are the source and flags of a JS
`RegExp`; `i`, `m` and `s` are applied. The route is not `:plugin_id`-scoped: one
frontend owns one set, holding the watchers of all its plugins, and pushes all of it on
every add or remove.

`client_id` identifies the frontend. Sets are per client (at most 8; the least recently
synced is evicted, and an empty `watchers` array leaves a parked record so a delayed
older sync cannot resurrect the disposed set), so a desktop window and a browser tab
cannot overwrite each other. A client is expected to re-post its set every 30 s while it
holds any watcher: nothing signals a disconnect, so that heartbeat is both what keeps it
from being evicted as dead and how it recovers if it was. It must not contain `/`, which qualifies the
watcher ids reported back. `seq` is a monotonic per-client counter that orders the
mutations: a sync whose `seq` is not above the stored one is stale and changes nothing.

Returns `{ "applied": bool, "rejected": [id] }`. `rejected` lists the ids the Rust
`regex` crate cannot compile (lookaround, backreferences, a negated class escape inside
a character class). A rejected id is not an error — the frontend keeps matching that
watcher itself, and Rust ships every assembled line for as long as one is registered.
When `applied` is `false` the sync was stale: the client must ignore `rejected`, because
it describes a set the backend does not hold.

Assembled lines are pushed back as the `watcher-lines` WebSocket frame (on
`/sessions/:id/stream` in both `?format=grid` and raw mode; `?format=log|text` does not
carry it) and the `plugin-watcher-lines` SSE event.

## Worktree Endpoints

### Preview safe worktrees

`POST /worktrees/batch/safe` with `{ "repoPath": "/repo" }` previews candidates and kept merged checkouts. It rejects selection fields and cannot request removal. The response has `candidates`, `kept`, `removed`, and `failed` arrays; the latter two are empty for previews. Each row includes `workspace_id`, `branch`, `path`, and `reason`; only candidates include a `fingerprint`. A fingerprint binds the repository, checkout path, registration and Git state; it is not consent. The MCP `repo` action `safe_worktrees` takes `path` and is also preview-only.

### List Worktrees

```
GET /worktrees
```

Returns list of managed worktrees.

### Create Worktree

```
POST /worktrees
Content-Type: application/json

{ "base_repo": "/path", "branch_name": "feature-x", "base_ref": "main", "create_branch": true }
```

`create_branch` is optional and defaults to `true`. `false` checks out an existing
local branch instead of creating one; `base_ref` is then ignored.

`base_repo` must be an absolute, normalized path. The route rejects invalid paths
before invoking git, matching MCP `repo action=worktree_create` validation.

Creation always produces a linked worktree and refuses a branch that already
has a checkout. Parent tracked and untracked changes are not carried over.

An explicit `base_ref` is resolved to a commit before creation. A missing or
non-commit ref fails without creating a checkout or branch. If the requested
branch already exists at a different commit, creation fails instead of ignoring
the base or resetting the branch. A matching existing branch remains reusable.
Without `base_ref`, the existing branch or repository HEAD remains the default.
Both HTTP and MCP return `base_commit`: the full checkout commit captured before
the setup script runs. This also applies to recycled checkouts.

Creation receipts and `GET /worktrees/paths` include `creator_session`: the
stable TUIC peer identity of the bound MCP caller, not its PTY ID. HTTP and
IPC creation without a peer binding, legacy checkouts and external checkouts
report explicit `null`. The identity is stored in the checkout's Git
administration directory before creation events or API inventory publication.
It survives daemon reloads and is replaced when a checkout is recycled or
restored for a new allocation. MCP `repo worktree_create` and `worktree_list`
return the same field. Existing-branch allocation records the same identity.
The creation event's `creator_session` remains a live PTY routing field; it is
not the durable provenance field on receipts and inventory.

`201` returns:

```json
{
  "name": "feature-x",
  "path": "/path__wt/feature-x",
  "workspace_id": "feature-x",
  "branch": "feature-x",
  "base_repo": "/path",
  "base_commit": "<full resolved commit ID>"
}
```

`instructions` is the model-facing payload: it states that tracked changes were
not carried over, lists warm artifact directories with their sizes and
`warmed_directories`, and explains that refs and objects are shared with the
parent. It is byte-identical to
what MCP `repo action=worktree_create` returns — one value, two carriers — and
it is the ONLY instruction channel: there is no enforcement layer behind it.
Its `warm_artifacts.status` starts as `pending`; wait for `done` or `failed`
in `GET /worktrees/paths?path=<base_repo>` before installing or building.
The setup script completes before warming begins. Desktop IPC creation also
returns `pending` and warms in the background.

`workspace_id` is how every later call addresses this workspace — `DELETE
/worktrees/:workspaceId`, `POST /worktrees/finalize`,
`GET /repo/worktree-dirty`, MCP `action=worktree_remove`. Read it from the
response rather than deriving it from display data. MCP
`repo action=worktree_create` returns the same two fields.

`GET /worktrees/lifecycle` provides the removal preview: branch history, dirty and untracked counts, live session names, and warnings. `DELETE /worktrees/:workspaceId` includes the same warnings on success.

Creation announces itself on both transports as `worktree-created`
(`{ repo_path, workspace_id, branch, worktree_path, kind, creator_session, spawn_session }`, with `kind` equal
to `"worktree"`) and removal as
`worktree-removed` (`{ repo_path, workspace_id, branch }`) — the desktop Tauri
event and the `/events` SSE frame serialize the same struct, so the field names
are identical by construction.

`creator_session` is the live PTY id resolved from the MCP connection, or null
for creation without a bound caller. When `spawn_session` is false, the UI moves
only that session within its existing repository. Explicit session creation
leaves the caller in place. Placement does not change the shell cwd or send
input to an agent. The existing per-workspace terminal snapshots preserve the
placement on restart; an inactive caller does not change the current selection.

### Worktrees Base Directory

```
GET /worktrees/dir?repoPath=/path/to/repo
```

Returns `{ "dir": "<path>" }`, the base directory where worktrees are created.
`repoPath` is optional; with it, the repository's own worktree storage setting applies.

### Get Worktree Paths

```
GET /worktrees/paths?path=/path/to/repo
```

Returns `{ "<workspace-id>": { "branch": "feature-x", "path": "/worktree/path", "kind": "worktree", "warm_artifacts": { "status": "pending" } }, ... }`.

The map is keyed by workspace id and carries the branch explicitly as display
data. Linked-worktree ids currently equal their branches, but clients should
use the returned id for later calls.

### Workspace Lifecycle Preflight

```
GET /worktrees/lifecycle?repoPath=/path&workspaceId=feature-x~a1b2c3d4
```

Returns a fresh `{ dirty_files, missing_checkout, dirty_fingerprint?, submodule_unpushed_commits, commit_status, removal_safety, error? }` verdict
for one exact workspace. `dirty_files` counts the staged, unstaged and untracked
files a removal would discard; `null` means the inspection failed and is not the
same answer as `0`. `dirty_fingerprint` identifies checkout status, HEAD, and submodule refs for
revalidation. `submodule_unpushed_commits` lists counts per initialized module
for commits absent from its remote-tracking branches. `commit_status` is
`unmerged`, `in_sync`, `merged`, or `unknown` — `in_sync` is HEAD sitting on the default branch's tip, which
satisfies the same ancestry check as `merged` while having merged nothing.
`removal_safety` is `safe`, `requires_force`, or `unknown`. An inspection
failure is returned as an `unknown` verdict and must never be treated as zero or
safe. A missing registered checkout returns `missing_checkout: true`, `dirty_files: null`, no fingerprint, and `requires_force`; unknown ids remain `unknown`. The response also includes `archive_checklist` (`checks: [{ kind, passed, label }]`, `can_delete`, `archive_explanation`, `delete_explanation`), `untracked_files`, `copied_files` (path and classification; legacy untracked paths use `uncertain-no-copy-proof`), `live_sessions` with names, and `warnings` for removal review. The preview can offer Delete for active PTYs that must be closed before the removal request; the removal endpoint still rejects any remaining live session. `cleanup_decision` can report `reason: "archive-refused"` with the temporary backend refusal in `detail`; it is not a saved Keep. This is the HTTP twin of `get_workspace_lifecycle`.

Archive review fields in `archive_checklist` (shared by `get_workspace_lifecycle` and `GET /worktrees/lifecycle`): `checkout_path`, `repo_path`, `repo_name`, `workspace_id`; optional `dirty_entries: [{path,status,additions,deletions}]`, `outside_commits: [{hash,subject,author_date,pushed}]`, and `sessions: [{session_id,name}]`; and `files_more`/`commits_more` remainder text. Omitted arrays indicate unavailable review data. `pushed: null` means remote reachability could not be inspected. Checks use `files`, `commits`, `sessions`, or `submodule` kinds. Inline file and commit review reuses the existing file-diff and changed-files routes, including remote connection routing.

### Generate Worktree Name

```
POST /worktrees/generate-name
Content-Type: application/json

{ "existing_names": ["name1", "name2"] }
```

Returns a unique worktree name.

### Finalize Merged Worktree

```
POST /worktrees/finalize
Content-Type: application/json

{ "repoPath": "/path/to/repo", "workspaceId": "feature-x", "action": "archive", "force": false }
```

Finalizes a merged worktree, addressed by workspace id. The merge already
happened, so no branch is needed here — only which checkout to dispose of. `action` must be `"archive"` (moves to archive directory) or `"delete"` (removes worktree and branch).
For `action: "delete"`, the response includes `branch_delete_warning` when the worktree was removed but safe branch deletion failed, for example because the branch has unmerged commits.

`force` (optional, default `false`) records explicit confirmation. A dirty, unverified, or live worktree returns `{ "action": "needs_confirmation", "merged": true }` without cleanup; an archive also waits if commit integration is unverified. Ask the user, then re-send with `"force": true` and `"expectedFingerprint"` from the confirmed lifecycle verdict. A changed fingerprint aborts cleanup. This route shares `finalize_merged_worktree_impl_with_confirmation` with the Tauri command, so both transports pass the identical gate.

### Run Setup Script

```
POST /worktrees/run-script
Content-Type: application/json

{ "script": "pnpm install", "cwd": "/path/to/worktree" }
```

Runs the script through `sh -c` (Unix) or `cmd /C` (Windows) in `cwd` and returns
exit code plus captured output. `cwd` accepts `~`. A `cwd` that does not exist is a
500 with `{ "error": ... }`. Same body as the `run_setup_script` command.

### Remove Worktree

```
DELETE /worktrees/:workspaceId?repoPath=/path&deleteBranch=true
```

Query parameters:
- `repoPath` (required) -- base repository path
- `deleteBranch` (optional, default `true`, or `false` when `force=true`) -- when `true`, also requests deletion of the local git branch
- `force` (optional, default `false`) -- when `true`, permits discarding dirty linked-worktree files but does not bypass branch proof or a lock
- `overrideLock` (optional, default `false`) -- explicit authorization to override a locked worktree during removal
- `expectedFingerprint` (required with `force=true` for an existing checkout) -- lifecycle fingerprint shown at force confirmation; removal refuses if checkout status, HEAD, or submodule refs changed
- `permanentDelete` (optional, default `false`) -- explicitly deletes rather than recycling a clean finished checkout; requires `deleteBranch=true`, clean and integrated state and no live sessions, and rejects force or lock overrides. Safety is checked again at removal.
- `confirmMissingCheckout` (required with `force=true` for a missing registered checkout) -- confirms the lifecycle result without inventing a fingerprint; removal refuses if the checkout reappears

The path segment is the opaque workspace id from `GET /worktrees/paths`, not a branch name.

Returns `{ "ok": true, "branch_delete_warning": null, "removal_rule": "ancestry" }`
on full success. `removal_rule` names the rule that allowed removal:
`in_sync`, `ancestry`, `patch_equivalence`, `kept_branch`, or `force`.
A non-force request requires a clean worktree and submodules with no Git
operation in progress, even when `deleteBranch=false`. A populated submodule
requires one `git worktree remove --force` after a fresh clean-state check.
Initialized submodule refs are preserved in the main module repository; an
uninitialized submodule without Git state does not block removal. A clean
branch whose commits were squash- or rebase-merged can use
`patch_equivalence` when `git cherry` finds no unique patches. Merge commits
are refused because `git cherry` does not compare their resolution changes. When
`deleteBranch=true` and the branch fails proof or moves after the preflight,
the compare-and-delete operation keeps the branch and the request
still succeeds with `branch_delete_warning` set so clients can report the
partial outcome.

## Push Notification Endpoints

### Get VAPID Public Key

```
GET /api/push/vapid-key
```

Returns the VAPID public key for `PushManager.subscribe()`. No authentication required.

**Response:** `{ "publicKey": "<base64url>" }`

Returns 404 if push is not enabled.

### Subscribe

```
POST /api/push/subscribe
Content-Type: application/json

{ "endpoint": "https://...", "keys": { "p256dh": "...", "auth": "..." } }
```

Register a push subscription. Idempotent (same endpoint updates keys).

The endpoint must use HTTPS, and its host must match a built-in push service
or an owner-added provider in `services.push.added_providers`, exactly or as a
subdomain. Otherwise the route returns 400 and stores nothing. The request body
cannot add a provider: unknown fields are ignored. The browser's
`PushManager.subscribe()` chooses the endpoint, but the backend receives only
JSON from a local or authenticated caller and cannot prove that a browser made
it. The provider list, not the request, decides the outbound destination.

Question and completion pushes are sent when the desktop window is unfocused or,
on macOS, HID input has been idle for at least 120 seconds. The idle threshold
also covers a focused window left in front when Boss walks away. Other platforms
use focus when HID idle time is unavailable. A committed `progress type=blocked`
report supplies the question text to the same session event and 30-second push
limit as a parsed question. Empty blocked text is rejected by Progress validation.

### Unsubscribe

```
DELETE /api/push/subscribe
Content-Type: application/json

{ "endpoint": "https://..." }
```

Remove a push subscription by endpoint.

### Test Push Delivery

```
POST /api/push/test
Content-Type: application/json

{}
```

Returns `{ "sent": 1, "failed": 0, "stale_removed": 0 }`, where `sent` counts
push-service acceptance, not display on the phone. HTTP 404 means no saved
subscription. HTTP 503 with `sent: 0` means push is disabled or the private
VAPID key is unavailable. A 410 Gone response removes the stale subscription
and increments `stale_removed`; Boss must re-subscribe from the phone PWA.

## ACP (ego)

Every `acp_*` Tauri command has a route here, with the same request field
names, the same response body, and the same error body — an `AcpClientError`
serialized whole (`code`, `message`, `connectionId`, `sessionId`, `operation`,
`retryable`). The HTTP status is a translation of `code`, never a second
opinion about it:

| `code` | Status |
|--------|--------|
| `invalid_input` | 400 |
| `not_found` | 404 |
| `capability_unavailable` | 501 — the agent never advertised it; the caller did nothing wrong |
| `transport_closed`, `stream_gap` | 410 — what the URL names is genuinely gone |
| `unsupported_protocol`, `initialization_failed`, `agent_error` | 502 |
| `protocol_violation` | 502 — the agent denied a method it advertised; the connection is now failed |

```
POST   /acp/connections                                          {root, env?}                    -> AcpConnectionSnapshot
GET    /acp/connections/{connection_id}                                                    -> AcpConnectionSnapshot
DELETE /acp/connections/{connection_id}                                                    -> AcpConnectionSettlement
POST   /acp/connections/{connection_id}/kill                                               -> AcpConnectionSettlement
POST   /acp/connections/{connection_id}/reconnect                {root}                    -> AcpConnectionSnapshot
GET    /acp/connections/{connection_id}/sessions?cwd=&cursor=                              -> ListSessionsResponse
POST   /acp/connections/{connection_id}/sessions                 {authority}               -> AcpAttachmentSnapshot
POST   /acp/connections/{cid}/sessions/{session_id}/load         {authority}               -> AcpAttachmentSnapshot (v2: session/resume with replayFrom start; a failed replay sets replayTruncated)
POST   /acp/connections/{cid}/sessions/{session_id}/resume       {authority}               -> AcpAttachmentSnapshot
POST   /acp/connections/{cid}/sessions/{session_id}/fork         {authority}               -> AcpAttachmentSnapshot
DELETE /acp/connections/{cid}/sessions/{session_id}                                        -> null
POST   /acp/connections/{cid}/sessions/{session_id}/close                                  -> null
POST   /acp/connections/{cid}/sessions/{session_id}/viewed-repo  {viewedRepo: string|null} -> null (live speech context; no prompt)
POST   /acp/connections/{cid}/sessions/{session_id}/prompt       {prompt:[ContentBlock], viewedRepo?, idempotencyKey?}   -> AcpTurnId (a ordinary busy prompts use agent-owned admission; optional steerTurnId requires a loopback owner and cancels that exact turn then sends one replacement; resend idempotencyKey to retry an ordinary submission)
POST   /acp/connections/{cid}/sessions/{session_id}/cancel                                 -> null
POST   /acp/connections/{cid}/sessions/{session_id}/tool-calls/{tool_call_id}/cancel      -> null (ACP v2 tool_call/cancel; the turn goes on)
POST   /acp/connections/{cid}/sessions/{session_id}/config       {configId, value}         -> [SessionConfigOption]
POST   /acp/connections/{cid}/sessions/{session_id}/pause        {requestId}               -> EgoHoldResponse
POST   /acp/connections/{cid}/sessions/{session_id}/retry-provider (no body)               -> EgoRetryResponse
POST   /acp/connections/{cid}/sessions/{session_id}/resume-turn  {requestId}               -> EgoHoldResponse
POST   /acp/connections/{cid}/sessions/{session_id}/compact      {requestId}               -> AcpCompactReceipt ({route:"extension", …} | {route:"command", sessionId, turnId})
GET    /acp/connections/{connection_id}/interactions                                       -> [AcpPendingInteraction]
GET    /acp/connections/{connection_id}/events?after=&limit=&maxBytes=                     -> AcpEventPage
POST   /acp/connections/{cid}/permissions/{request_id}/response  {outcome}                 -> AcpInteractionSettlement
POST   /acp/connections/{cid}/elicitations/{request_id}/response {action}                  -> AcpInteractionSettlement
POST   /acp/one-shot                                            {root, prompt}            -> EgoTurn
POST   /acp/one-shot/prepare                                                               -> String
POST   /acp/one-shot/{request_id}/cancel                                                    -> bool
POST   /acp/story-draft                                         {project, request, requestId} -> StoryDraft
```

Permission and elicitation response bodies can include `source` (`desktop`, `browser`, or `phone`). Their winning settlement event includes a `receipt` with the source, server time and public choice label when available. It does not duplicate form content. The existing session prompt route also accepts a `suggestion` with `offerId` (native assistant message ID) and `source`; the connection forwards one ordinary text prompt for that offer and emits the winning `suggestedReply` with `promptAccepted`.

The ACP session prompt route accepts a buffered JSON body large enough for the
shared 10 MiB image draft cap after base64 encoding, plus 64 KiB for JSON and
text. Other JSON routes retain the 2 MiB default body limit.

`POST /acp/connections`, `.../reconnect` and `POST /acp/one-shot` are the three
that launch a process, and they are the three that take the
loopback-or-authenticated guard. The executable is never in the body: it comes
from the `ego_executable` setting.

Connect accepts an optional `env` object of string names and values. Overrides
apply only to the new child, never the host or another launch. Host-issued
`TUIC_SESSION` takes precedence. A supplied map, including an empty map, is
rejected with disconnect-first guidance if the root already has a live peer;
omitting `env` adopts that peer as before. Reconnect starts without the previous
overrides. Values are not stored in connection state, returned by read endpoints,
or included in request diagnostics. The host does not censor agent-generated
content if an agent itself prints a value.

`prompt` sends each submission to the agent immediately, including while a turn
is running. The agent owns insertion at its next safe boundary; TUIC keeps no
client prompt queue. Attachment snapshots have no queue field or queue-change
event. A `promptSent` event records the user-visible text sent to ego, and
`promptAccepted` identifies the agent receipt. Its optional `duringTurn: true` identifies an acknowledgement while the turn that the correction joined was still active. A refused busy submission emits
`promptRefused` without ending the active turn. `cancel` stops the active turn
for every view; tool-call cancellation stops only the selected tool call.
`resume-turn` answers `state: "pending"` while a pause has not landed yet: the
host keeps that resume, sends it once at the pause boundary, and reports a
failure as a `turnResumeFailed {error}` event. A later `pause` or `cancel`, the
end of the session, or a restart of the app drops it. The
composer's parked drafts stay local and are not submitted until the user sends.

### One-shot (`POST /acp/one-shot`)

One unattended ego turn for a Smart Prompt in `api` mode. It takes no connection
id because it owns the whole lifetime — launch, one turn, shutdown — so it can
neither be handed a connection the AI Chat panel is using nor leave one behind.

The session is opened with **no MCP server**, so ego cannot reach TUICommander's
terminals or repositories from it, and every permission request and elicitation
is refused the moment it arrives: there is no seat for anyone to answer from,
and a question nobody answers is a turn that never ends.

```json
{ "text": "the answer, trimmed", "stopReason": "end_turn", "declined": 0 }
```

`declined` counts the questions refused. It is the only way to tell "ego had
nothing to say" from "ego wanted a tool this mode cannot grant".

Two budgets, both server-side and neither a parameter — a timeout a request body
could choose is a way to pin an ego process for as long as the sender likes. The
launch (`initialize`) gets 60s and the turn itself gets 240s, so the whole call
is bounded by 300s and fits inside the router's 301s `REQUEST_TIMEOUT` with the
same one-second margin the confirm handler keeps. It has to: the outer layer
answers a bare 408, while these two answer a sentence naming what ran out.

The work is not the caller's to cancel. The handler runs the turn on its own
task and awaits the result, so a request that is dropped — by that outer
timeout, or by a browser that navigates away — abandons the answer and not the
turn: ego is still shut down and the connection still unregistered. Before
#804-2ec8 the drop skipped the shutdown, and nothing else would ever have done
it.

### Stream (WebSocket)

```
GET /acp/connections/{connection_id}/stream?after={sequence}     (WebSocket)
```

The browser half of `acp_subscribe`. Frames are `{"kind":"event",...}`,
`{"kind":"gap",...}` or `{"kind":"end"}` — byte-identical to what the desktop
Channel carries. `after` is the first sequence wanted; `0` means everything the
journal still holds. A cursor the journal has dropped is refused **before** the
upgrade, with a 410 `stream_gap` error body, rather than by opening a socket
and closing it.

A gap is terminal: the missing frames exist nowhere in this client, and a
stream that silently resumed past them would render a turn with a hole in it.
Recovery is a fresh connection and `session/load`.

The server reads the next frame only after the socket accepted the previous
one. A client that stops reading costs TUIC no more than the connection's
1024-event journal: a reader that falls behind the 256-event live buffer but
stays inside the journal resumes from it, in order and without a gap. Only a
reader that falls behind the journal gets the terminal `gap` (`stream_gap`),
never an unbounded queue.

### Event page (bounded read)

```
GET /acp/connections/{connection_id}/events?after={sequence}&limit={n}&maxBytes={n}
    -> {events: [AcpEventEnvelope], next, latest}
```

The same journal as the stream, for a reader that does not want a socket.
`after` has the stream's meaning (first sequence wanted, `0` for everything
held), and a dropped cursor is the same 410 `stream_gap`. `limit` defaults to
256 and is capped at 1024 events; `maxBytes` (serialized event JSON) defaults to
1 MiB and is capped at 4 MiB. The first event is always returned, however large,
so the cursor always moves. Pass `next` back as `after` to read on; `next >
latest` means the page reached the newest event held when it was taken.

This is deliberately not on `/events`: one turn emits more frames per second
than the 256-entry SSE broadcast can carry without lagging every other
subscriber. `/events` carries only the low-frequency `acp-notice` wake signal
(`ready`, `settled`, `interaction_pending`, `interaction_settled`, `card`), whose
payload names the connection, generation, sequence and — when it has one — the
session and request it is about.

## ego Command Line (`mcp_http/ego_routes.rs`)

`EgoProviders` from `/ego/providers` and `/ego/providers/model` can include an optional `diagnostic` string. Health failures do not turn successful config/model reads into HTTP errors; valid doctor exit-1 JSON is still consumed. Without usable credential evidence, provider credentials are `unknown`. If ego rejects the full catalogue because multiple accounts match, the host retries with the configured default model’s provider and reports the limited catalogue in `diagnostic`.

The browser half of the dedicated ego configuration commands — what the Settings →
AI Chat page reads and writes. Same field names, same response body, same error
body: an `EgoCliError` serialized whole (`code`, `message`, `command`, `stdout`,
`stderr`, `exitCode`).

```
GET  /ego/providers[?refresh=true]     -> EgoProviders
POST /ego/providers/model              {model} -> EgoProviders
GET  /ego/perimeter                      -> PerimeterView
POST /ego/perimeter/roots                {roots:{rootDir,rootAccess,readAllowlist,writableDirs}} -> PerimeterView
POST /ego/perimeter/network              {enabled} -> PerimeterView
```

**All** routes take the loopback-or-authenticated guard, which is stricter than
`/acp/*`, where only `connect` and `reconnect` do. The difference is deliberate:
every route here runs a process, and the write one changes a configuration file
that decides which model a later run uses. Neither is a read of state TUIC
already holds.

The executable is never in the request. It comes from the `ego_executable`
setting, captured with the configured `ego_profile` and `ai_chat_workspace` per operation. Model and perimeter config commands select that profile explicitly, run in that workspace, and clear ambient `EGO_PROFILE`. The profile flag is omitted for user-base edits. Existing ACP sessions are not modified. Only `model`, `roots` and `network` are writable keys, each through its own
route rather than a `key`/`value` pair, so no body can reach `sandbox` or
`permissions.judge`.

The status is a translation of `code`, never a second opinion about it:

| `code` | Status |
|--------|--------|
| `notConfigured` | 409 — no ego executable is set; nothing was run |
| `invalidInput` | 400 — the model id, root paths or workspace were refused before ego was started |
| `launchFailed` | 424 — a binary is named and could not be started |
| `commandFailed`, `unreadableOutput` | 502 — ego ran and failed, or printed something unreadable |

## Tauri-Only Commands (No HTTP Route)

The following commands are accessible only via the Tauri `invoke()` bridge in the desktop app. They have no HTTP endpoint.

| Command | Module | Description |
|---------|--------|-------------|
| `get_claude_usage_api` | `claude_usage.rs` | Fetch rate-limit usage from Anthropic OAuth API |
| `get_claude_usage_timeline` | `claude_usage.rs` | Get hourly token usage timeline from session transcripts |
| `get_claude_session_stats` | `claude_usage.rs` | Scan session transcripts for aggregated token/session stats |
| `get_claude_project_list` | `claude_usage.rs` | List Claude project slugs with session counts |
| `plugin_watch_path` | `plugin_fs.rs` | Start watching path for changes (change events need AppHandle/WS) |
| `plugin_unwatch` | `plugin_fs.rs` | Stop watching a path |
| `plugin_read_credential` | `plugin_credentials.rs` | Read credential from system store |
| `fetch_plugin_registry` | `registry.rs` | Fetch remote plugin registry index |
| `install_plugin_from_zip` | `plugins.rs` | Install plugin from local ZIP file |
| `install_plugin_from_url` | `plugins.rs` | Install plugin from HTTPS URL |
| `uninstall_plugin` | `plugins.rs` | Remove a plugin and all its files |
| `get_agent_mcp_status` | `agent_mcp.rs` | Check MCP config status for an agent |
| `install_agent_mcp` | `agent_mcp.rs` | Install TUICommander MCP entry in agent config |
| `remove_agent_mcp` | `agent_mcp.rs` | Remove TUICommander MCP entry from agent config |

## Private secret entry

Generic form metadata includes an absolute `mobile_url` when Remote Access has
an address. Otherwise `mobile_url` is null and optional `mobile_unavailable`
explains disabled remote access or missing address discovery. Native-only
account forms expose neither a phone URL nor phone setup guidance. The URL
contains the existing one-use nonce, never a pairing session token.

- `GET /secrets/forms/{nonce}` returns only the pending schema, argv and entry
  capability; no stored values. A guessed or expired nonce returns 404.
- `POST /secrets/forms/submit` accepts `{nonce,status,values,template}`. Status
  is `stored`, `approved` or `declined`; values must exactly match requested
  non-SSO fields. Approval accepts no values; decline accepts neither values
  nor a template. A valid submit consumes the nonce and returns names/status.
  Invalid or replayed submissions return 400 without echoing values.

- `GET /vault/keys` returns the same list as `vault_overview`: names and the
  last use. A key that cannot be read has `damaged: true` and no times (`created_ms` and
  `last_use_ms` are null). `POST /vault/open` with `{add}` shows the private vault window on the
  desktop host and returns when it closes. Both need a local or authenticated caller. No
  route changes a saved key.

### Authenticated HTTP call with `secret action=run`

`run` takes `names`, `argv`, `cwd` and an optional `reason`; any other field is
refused with `Invalid secret command (field ...)`. The value reaches the child
only through its environment, so the program must read it from there. curl 8.3+
does this with `--variable %NAME` and `--expand-header`:

```json
{"action":"run","names":["GITEA_TOKEN"],"cwd":"/path/to/repo","reason":"Read the Gitea account",
 "argv":["curl","--silent","--show-error","--fail","--max-time","20",
         "--variable","%GITEA_TOKEN","--expand-header","Authorization: token {{GITEA_TOKEN}}",
         "https://forge.example.com/api/v1/user"]}
```

Output masking is unchanged. A shell, `env`, or an interpreter evaluation flag
is still refused.

The native private-window identity is the only bootstrap authority. There is no
public endpoint listing forms or issuing their nonces. Open the entry path
shown in that window on your trusted server address; it uses the existing
application origin, authentication and transport. This feature does not enforce
TLS or origin isolation. Responses carry
`Cache-Control: no-store`, `Referrer-Policy: no-referrer` and frame denial.

### Remote peer mail

`GET /mcp/peer?connection_id=<configured-id>&token=<daemon-token>` upgrades to
the desktop-initiated duplex peer-mail WebSocket. A real daemon token is required even
on loopback. One hub is admitted per daemon. JSON frames use `kind:call` with
`id`, `sender`, `arguments` and optional `message_id`, or `kind:reply` with
`id` and `result`. Calls allow register/list_peers/send/inbox/wait; daemon-to-hub
calls allow send/list_peers. Sender host is bound to the authenticated connection.
Frames and outstanding requests are bounded; heartbeat loss closes the link.

`GET /sessions/{id}/output?format=mcp|mcp_raw` returns the native MCP output object,
including `exited`, cursor and truncation fields. It accepts `limit`, `from_line`
and `since_cursor`, plus `from_byte` for raw source-byte pages. Follow
`next_cursor` while `has_more` is true; `continuation` names the next native
request. Tail reads name how to fetch older output. `oldest_offset` and
`missed_count` identify eviction gaps; evicted data cannot be recovered. Explicit
raw pages mask secrets before slicing and keep original-byte cursor positions.
`POST /sessions/{id}/submit` also accepts `timeout_ms`. Phone requests may also carry
`idempotency_key` (1–128 characters). Reply acceptance shares the
existing per-live-PTY 128-entry queue retry cache: repeating a key returns its receipt
without another PTY write, including a retry through `/queue`. An in-flight duplicate
returns `submitted: false`, `reason: "request_in_flight"`; retry after the first receipt
settles. A disconnected HTTP receiver does not cancel the accepted worker. Rejections
before writing release the key; uncertain writes retain their refusal to prevent replay.
The same endpoint accepts `composer_action: "snapshot" | "replace" | "queue" | "reply"`.
A snapshot uses `input: ""` and returns
`{ "accepted": true, "composer": { "text": "...", "revision": 12, "known": true } }`.
Other actions require `expected_revision` from a host snapshot and the full new `input`.
The host compares the per-session monotonic write revision inside the input transaction,
then replaces the text or transfers it into the existing queue/reply path. A stale revision
writes zero bytes and returns HTTP 409 with `reason: "composer_changed"` and the current
`composer`. An unknown native editor similarly returns `composer_unknown` without writing.
Every user-input writer, including automated command and startup-key writers, advances
the revision; an empty → submit → empty cycle never reuses a revision. The counter and
known flag are session-local and removed on teardown, not persisted ownership records.

Tab, history keys (Up/Down, Ctrl+P/N/R), bracketed pastes and untracked encoded Ctrl+Enter make native input
unknown until a submit or clear. Mid-cursor and multiline native text cannot be safely
replaced with the line-clear operation and also refuse. Screen text never restores
certainty. Phone slash selection/filtering uses full replacements instead of navigation.
The phone retains a conflicting nonempty local draft; an empty local composer can show
known host text. A timeout/refusal or reload reads the host rather than trusting a stored
native baseline. Plain shells do not use these agent-composer operations.

Reply and queue retries share the bounded live-PTY acceptance cache described above,
which does not survive restart. Existing `/queue` callers may still supply `expectedDraft`
with `idempotencyKey`; the phone uses the revision-checked `/submit` operation instead.

These are the configured remote desktop MCP adapters, sharing native backend behavior.

Peer handshakes serialize per configured connection, so a mute daemon cannot hold
mail calls to another host behind its network deadline. Session targets reject empty
ids/prefixes before owner selection. Forwarded notice deduplication survives inbox
reads: it retains fingerprints of the last 100 forwarded ids per sender and registered
recipient, without retaining message bodies. The cache holds at most 65,536
ids globally and 1,024 per remote host. A host quota rejection names the host;
one host cannot consume every other host's replay budget. Full 100-id windows
can still rotate in place, and retained replays still deduplicate at either cap.

There is no time expiry: the sender's outbox lives until acknowledgement.
Only under global or host quota pressure, the cache reclaims all windows of
the least-recently-active sender with no live peer shadow (within the pressured
host when its quota is full). Live sender windows are never reclaimed.
Sender retirement alone preserves dedupe; recipient unregister frees only
that recipient's records and quota. Accepted risk: a departed sender that
reconnects after pressure evicted its history can deliver one duplicate.
Disconnect retires that host's existing shadows synchronously, independently
of a pending handshake or a later reconnect generation. This is a bounded replay horizon,
not unbounded or restart-persistent exactly-once delivery.

`POST /stories/action` answers a mistake the user can fix with HTTP 422 and `{ "error": "..." }`: `add_plan_source` for a missing plan file (`plan document not found: <path>`) and `submit_review` with unchecked criteria (`criteria are incomplete: unchecked indexes N`). Other failures stay HTTP 500.

Workflow definition and run APIs are actorless and share the same services across transports. Story transition actors track provenance and never restrict actions. Desktop IPC and valid HTTP credentials record Human; sessionless local requests record LocalApi; managed story requests record their session. Missing ConnectInfo on Unix sockets and in-process services means local/unknown caller metadata, not HTTP 500. Local token exchange is accepted; state, revision, project and integration checks remain enforced.

### Stored terminal marker coordinates

OSC 133 event `line` and hook-generated `UserInput.line` are eviction-stable all-time rows, identical to IPC. Scroll-to, line reads and search results keep retained-grid coordinates. Convert stored marker rows using the current grid frame `historyBase`.

### Telegram Settings

`GET /config/telegram` mirrors `telegram_settings`. Its `pairing_pending` flag indicates whether the one-use pairing file still exists; the frontend clears its local pairing hint when this is false. `recent_events` is a memory-only newest-first list of at most 20 events in this process: `{id,time,direction,kind,outcome,preview}`. Time is epoch milliseconds; previews are redacted before truncation to 60 Unicode characters. This list is not persisted or shared with another process. `PUT /config/telegram` accepts `{ "change": { "action": "..." } }` and mirrors `telegram_setup`, including token replacement/check, one-use pairing, typed chat IDs and enable/target updates. Both routes require local access or the existing authenticated remote session. The read response contains only `token_set`, never the token. Chat IDs are decimal strings. `polling_owner` is `this_app`, `tuic_remote`, `desktop`, `another_process` (an older owner), or null when disconnected; the name is relative to the process serving the snapshot.

The prompt response identifies the host turn at dispatch, not successful admission of the submission. If a caller supplied an `idempotencyKey`, the ACP stream includes it on that request’s `promptAccepted`, `promptRefused`, or pre-admission `turnFailed` event. Match it with the event’s connection and session; multiple submissions can share one turn ID.

The ACP session fork route accepts optional `atMessageId` beside `authority`. It is forwarded as `_meta["it.straus.ego/atMessageId"]` only when ego advertises `sessionCapabilities.fork._meta["it.straus.ego/atMessage"]`; unsupported agents are refused. For a busy source without an explicit cutoff, the actor selects the last successful completed turn observed on that connection. No verified cutoff returns an error without sending a tip fork. Failed and cancelled turns do not replace the saved boundary. Ego validates every explicit cutoff against durable successful-turn history.

The host ACP session list gathers all ego pages before ordering ancestry. Each row retains `_meta["it.straus.ego/lineage"]` and adds `_meta.tuicommander.lineageDepth`; placeholder rows for deleted parents add `_meta.tuicommander.deleted=true`. The response has no continuation cursor after collecting the pages.

### Provider gateway diagnostics

`GET /diagnostics/provider-gateway[?reset=true]` returns `{ counters[], recent[], buckets[], reset }`: per-caller provider traffic and per-bucket quota state. `reset=true` returns the closing window and starts a new one (counters and `recent` zero, `buckets` stay). Same shape as the Tauri command `provider_gateway_stats` and MCP `debug action=gateway`. See [diagnostics](../backend/diagnostics.md#provider-gateway-traffic).

### Memory diagnostics

`GET /diagnostics/memory` performs payload accounting and the native large-malloc-block census on demand. The watchdog logs only cheap allocator counters and structure counts at footprint thresholds; it does not walk payloads or malloc zones.

`accounted_bytes` sums the measured `maps` rows. `malloc_large_blocks` counts all large allocator blocks, including map-owned blocks. Its `may_overlap_accounted_bytes: true` field warns that its bytes must never be added to `accounted_bytes` as attributed memory. Model `holders` remain separate from heap accounting.

## Launch instruction receipts

`GET /sessions/{id}/prompt-receipt` mirrors `get_prompt_receipt`. Missing sessions return 404. The response is `{sections, captureLimited}`. Each section has `label`, `source`, `bytes` (original UTF-8 payload size, or null when unknown), `text` (redacted bounded preview), `status` (`sent`, `queued`, `served`, `file_snapshot`, or `not_observable`), `truncated`, `count` (observations folded into the row; one `served` row per label keeps the newest body), `firstSeenMs` and `lastSeenMs` (unix milliseconds). The endpoint reads live PTY/MCP metadata and never rebuilds text from settings. Capture/retention limits and unobservable cases are documented in [AI Agents](../user-guide/ai-agents.md#inspect-launch-instructions).

### Conversation-specific AI Chat launch

`POST /acp/chat/open` accepts `{ "profile": "coordinator", "workspace": "/absolute/workspace", "executable": "/absolute/ego" }`. All fields are optional for a new conversation; omitted values use global defaults. It returns `{ connection, sessionId, launch, replayed }`, where `launch` contains the resolved executable, profile, workspace and durable `peerId`. Use the existing ACP session prompt and stream routes with the returned ids.

For adapters, use `{ "agent": "codex" }` or `{ "agent": "claude" }`; omitted
`executable` resolves `codex-acp` or `claude-agent-acp` through binary detection.
`args` (literal string array) and `env` (string map) are optional adapter launch
fields. They are saved in `launch` with `agent` and cannot be changed on reopen.
Do not include secrets in persisted `env`. Adapter profiles are refused; ego
continues using its existing argument template. Connection capabilities include
`authentication`: `authenticated`, `needs_login`, or `unknown`, obtained only
from the advertised read-only `auth/status` method. IPC `acp_chat_open` uses the
identical request and response types; existing owner authorization is unchanged.

Reopen with `{ "sessionId": "<returned-session-id>" }`; saved launch options cannot be replaced on reopen. This route requires localhost or authenticated access, like ACP connect. Each custom conversation owns a dedicated peer/process. Its options are persisted under `ai_chat_launches` without modifying the global settings.

### Caller-bound worktree declaration

An agent that uses `git -C` or tools without changing shell cwd can declare an
existing linked worktree with:

```text
session action=declare_worktree worktree_path=/absolute/path/to/worktree
```

The authenticated MCP binding identifies the caller's live PTY. Omit
`session_id`; a foreign session target is rejected. The backend resolves the
repository from the immutable launch directory and discovers current worktrees
from Git. The main checkout, unknown paths and worktrees owned by another
repository are rejected before any configuration or placement changes. External
worktrees are discovered without recreating or deleting them.

The response and `session-worktree-declared` event use the worktree lifecycle
payload, with `creator_session` naming the caller and `spawn_session=false`.
Only that tab moves. Its real cwd, sibling tabs and an inactive selection stay
unchanged; an active caller’s selected workspace follows the same tab. Retrying
the same declaration is idempotent.

The stable `TUIC_SESSION` association is stored in the owning repository's
`declaredWorktrees` map using the existing locked repository delta. Any saved
caller snapshot moves to the target workspace; sibling snapshots are preserved.
After a restart or WebView reconnect, HTTP `GET /sessions` and IPC
`list_active_sessions` return the declared `worktree_path` and `worktree_branch`
while `cwd` remains the actual shell directory. The frontend restores placement
from the persisted stable caller declaration across registered repositories,
independent of a changed cwd-derived repository, when the workspace id and checkout
path still match. Declaration does not acquire worktree cleanup ownership.
A concurrent repository edit can return a configuration conflict; retry the
declaration after refreshing rather than overwriting that edit.

The explicit placement remains authoritative over later shell cwd notifications
until another declaration changes it. The frontend retains the backend placement
in `declaredWorktrees` separately from the observed cwd during reconciliation.
Removing or replacing the matching checkout invalidates that placement.

**Intentional request transport exception:** `declare_worktree` is an MCP-only
action, callable over the existing HTTP `POST /mcp` route with a bound caller.
There is no Tauri command or `COMMAND_TABLE` entry: window IPC has no managed
agent caller binding. Its push event is dual-emitted over Tauri and `/events` SSE,
and session-list response fields are identical over IPC and HTTP. Schema and
serialization regressions cover these shared contracts.

### Terminal title notifications

Raw, text and log `/sessions/{id}/stream` WebSockets carry OSC titles as
`{"type":"title","title":"Claude Code"}` and title resets with `"title":""`.
`GET /events` also carries `event: pty-title` with `{session_id,title}`. These are
presentation events, independent of `activity` pulses and semantic lifecycle.
Grid clients continue to receive binary rendering frames; terminal metadata
consumers use the separate session event subscription.

### Automations

The shared `list` response is health-sorted (attention, overdue, healthy, paused).
Each row adds `health` and `recent_statuses` (at most seven, newest first).
`last_run`, `run` and `list_runs` add `presentation` with a plain `cause`, nullable
`fix` (`run_config`, `repository`, `duration`, `precheck`, `schedule`, `output`, `session`), and
`definition_available`. Deleted definitions return no Fix action. `cause_code`
on the saved run is nullable for older records; new failures persist `run_config`,
`repository`, `schedule`, `precheck`, `duration` or `execution` at the failing boundary.
The presentation follows that code, never the free-text reason. The same saved
record and response projection serve IPC and HTTP.


`POST /automations/action` accepts `{ "input": { "action": "list" } }`.

`action:"webhook"` with `id` inspects remote webhook enablement and the persisted
high-water sequence. `enabled:true` enables/rotates its generated secret (returned
only by that call); `enabled:false` removes the credential. This shared action is
available through IPC/MCP/CLI as well. Ingress is off by default per definition.

`POST /automations/webhooks/{id}` is the external delivery endpoint, on the
existing direct HTTPS listener only. It uses `X-TUIC-Sequence` and
`X-TUIC-Signature` instead of the app password. The signature is standard Base64
HMAC-SHA256 over `id + "\n" + sequence + "\n" + UTF-8 body`, keyed by the secret's
UTF-8 bytes. Positive signed-64-bit sequences must strictly increase; the shared
`tuic.sqlite3` high-water mark prevents replay across restarts. Valid signatures
consume the sequence before ordinary Automation dispatch, even if dispatch fails.
Success returns the run snapshot; refusals: 426 plaintext, 404 unknown/disabled,
403 paused Automation, 401 invalid authentication/sequence, 409 replay, 503 dispatch
unavailable. The ordinary body and response deadlines still apply. The body is
escaped as untrusted data for Agent/Bot prompts (controls other than LF/TAB
become U+FFFD) and retained in run history;
Workflow saved inputs are not replaced. Configuration still uses normal app
access, and local `/agent/webhook/automation:<id>` behavior is unchanged.
See [sender protocol and retry semantics](../user-guide/automations.md#remote-https-webhooks-216).

List rows include `upcoming_run_ms` (up to two UTC epoch-millisecond instants) and `last_run` (or `null`). `last_run` carries the saved run ID, status, creation timestamp `at_ms`, reason, and confirmed channels for the run’s current transition, not a promise of future delivery.

Saved run configurations are validated against the same named-profile lookup used
by the runner. Names are case-insensitive; a bare agent type such as `claude`
is not a saved profile unless a profile has that name. Create, definition
updates and re-enabling reject an unresolved name with a repair hint listing
valid saved profiles. Existing list rows retain invalid definitions, but expose
`run_config_error` and return `next_run_ms: null` until repaired. A profile can
be removed after saving; launch checks it again and records a failed run.

Unknown agent-created runs offer an `automation_run_unknown` creator message
with `run_id`, `session_id` and `last_error` through the same `owner` channel.
Failed agent-created runs also offer an `automation_run_failed` creator inbox
message with `run_id`, `definition_id`, `name` and `reason`, even before spawn.
The durable `owner` notification channel deduplicates publication; acceptance
means inbox queued, not read. No creator means the existing bell/alert path.
Unknown `/automations/*` endpoints return HTTP 404 with a JSON `error`, rather
than the SPA frontend shell.
It is available on desktop, browser/PWA and headless hosts. The addressed backend
owns the definitions, history and execution; this route never forwards Run Now
to a different machine. It shares its input parser and Rust implementation with
`automation_action` IPC. Success is the JSON value below (no reply wrapper).
Static action-schema violations use HTTP 400 with the same `invalid_arguments`
repair payload as MCP, including bounded, value-masked `violations` and
`effect=not_started`. Both entry points use the advertised MCP input contract
before dispatch. Semantic application errors use HTTP 500 with
`{ "error": "message" }`; IPC rejects with the identical semantic message and
retains its string-error signature. Malformed HTTP JSON/envelopes use Axum
extraction errors.

| Action | Input fields besides `action` | Success |
|---|---|---|
| templates | None | Built-in recipe array with id, name, cron and prompt |
| template | template_id, repository, run_config, optional/null timezone | Fresh unsaved AutomationDefinition with enabled:false; omitted zone uses host local IANA zone |
| `list` | None | Array of `{definition,next_run_ms,last_status}` |
| `get` | `id` | Stored definition |
| `create` | `definition`, optionally with `in_secs` instead of an absolute schedule | Stored definition, resolved timezone/local fire time and computed `next_run_ms` |
| `update` | `definition`, optional `id`; or `id,enabled` | Stored definition |
| `pause`, `resume` | `id` | `{ok:true}`; atomic enabled-only edit |
| `delete` | `id` | `{ok:true}`; history retained |
| `run_now` | `id` | Full persisted run, including status and reason |
| `profiles` | None | Saved run profile names for the addressed backend, sorted by name |
| `list_runs` | Optional `id`, `limit` (default 50, 1–100), `offset` (default 0), `group_failures` (default false) | Newest-first run snapshots, including deleted definitions. Grouping collapses failures with the same definition, repository, profile and reason before pagination; returns the newest representative plus `failure_count`. Other states remain separate. Individual ledger records and summaries do not change. `stdout`/`stderr` text is cut to its last 2048 bytes (`truncated: true`); `run` returns it whole. |
| `worktree_preview` | Saved run `id` | `{automation_id,run_id,repository,workspace,workspace_id,can_remove,reason,safety}` |
| `cleanup_worktree` | Saved run `id` | `{removed:true,run_id,branch_delete_warning}`; unsafe workspaces return an error |
| `dismiss_failure` | Saved run `run_id` | `{ok:true}`; hides that failed/timed-out occurrence from Needs You. The run, history and automation stay, and a later run supersedes it. Success publishes `boss-attention-changed` to refresh other open clients. Other statuses return an error |
| `summary` | `window`: `24h` or `7d` | `{total,by_status}` over elapsed UTC windows |
| `preview` | `cron`, optional/null `timezone`, `count` (default 4, 1–20) | `{cron,timezone,occurrences}` with UTC ISO timestamps |
| `preview_definition` | `definition`, `count` (default 4, 1–20) | Preview plus `once_local,completed`; respects the durable cursor |
| `preset` | `preset`: hourly/daily/weekdays/weekly cadence | `{cron}` |

Definitions use the snake_case storage model, including optional `once_local`.
Create accepts `in_secs` (positive integer elapsed seconds from the host UTC clock)
as an alternative to cron and `once_local`; combinations are rejected. Relative
creation stores the local time in the selected IANA zone and an exact UTC `once_at`
so a DST fold cannot move the occurrence. Preserve `once_at` for unchanged schedule
edits; clear it when changing the schedule. `next_run_ms` in create replies is
computed, not stored; update/preview ignore this read-only field.
HTTP/IPC callers without bound agent identity supply all normal definition fields.
Bound MCP callers can omit id, repository, workspace, enabled, grace_secs,
overlap and max_duration_secs. They must supply the actual saved `run_config`:
agent-type defaults are not proof of the caller's account/model profile.
Generated bound creates are idempotent by caller plus original request; identical
retries return the first saved occurrence without resetting its delay. Supply a
new explicit id for a separate identical reminder. See the MCP guide for defaults.
Update replaces only the named definition and rejects a changed id; enabled-only
update preserves concurrent edits. Supplying both `definition` and `enabled` is
an error. Create ignores client creator provenance; update preserves it.
Presets use `{kind,minute}`, adding `hour` for daily/weekdays and `hour,weekday`
for weekly (Sunday 0 or 7). Blank create/definition-preview zones and omitted
cron-preview zones resolve to the backend's local IANA zone.

Paused or consumed Once definitions have a null `next_run_ms`. List computes
future cron occurrences and the scheduler dispatches each due one. Run Now requires
the runtime owner, allows paused Once and cron definitions, bypasses prechecks and records
overlap/capacity refusals without queueing. No execution retry is introduced.

Automation runtime transitions are streamed on `/events` as
`automation-run-changed`, with payload `{ "run": <AutomationRun> }`, identical
to the desktop event. This includes failure and needs-you changes. Final runs
retain bounded output; missed live events are reconciled from host state rather
than replaying or restarting execution.

`skipped_filtered` and `skipped_duplicate` are statuses of history rows written
by older builds, which ran issue intake as automations; no current run gets them.

Automation action `run` accepts `{id: "<run id>"}` and returns the canonical saved AutomationRun independent of definition lifetime. The live `automation-run-changed` payload adds `notice: boolean`; only true invites a bell item. False and history reads never notify.
### Design Mode extension pilot

`POST /design-mode/extension` is available on the existing local IPC HTTP server
(and the existing authenticated remote transport). The native host uses this
route; it introduces no TCP listener. Requests carry `id`, `action`, `version`
(`2.x`) and `repoPath`. Replies are `{id, ok, result}` or `{id, ok:false, error}`.
`heartbeat` records extension liveness and returns `{armed, reloadSeq, navigate: {seq, url?}, backendId?}`. The navigation sequence is included without a pending URL. `backendId` identifies the manager lifetime so the extension resets its navigation acknowledgement after a backend restart, even when a command arrives before an idle beat. It runs every five seconds; armed modes expire after 60 seconds without a beat, or 600 seconds from Start when no beat arrived. MCP `ui action=design_reload repo_path=<repoPath>` increments the sequence; unchanged replies do not repeat a successful reload.

`hello` checks the major version. `pick` accepts `raw` DOM extraction and returns
bounded, redacted, fenced evidence. Non-HTTP(S) page URLs are rejected. Page data
cannot invoke privileged operations: the worker accepts those only from its panel.

The framed native host maps `list_agents` to the existing `GET /sessions` route,
then applies the shared Rust repository recipient rule. `hello` checks `/health`
against the process identity recorded at install. Other v2 operations use the
extension route. An older running backend returns a visible HTTP 404 plus the
exact endpoint and a restart instruction; the host does not guess another socket.

Automation precheck context (#1631-45bf): definitions can opt in with
`precheck.inject_output: true` (default false). Proceeding checks prefix the
literal prompt with delimited, escaped untrusted stdout capped at 16 KiB;
truncation is marked and stderr is excluded. Empty output and manual bypasses
inject nothing. The run ledger records `precheck_context: {injected, bytes}` for
the prepared launch prompt, counting escaped stdout bytes before framing/marker.

The MCP `automations` tool and `tuic automations '<action JSON>'` use the same
action table, parser and result values as this endpoint. MCP receives the action
object directly; HTTP wraps it in `input`. MCP creation additionally requires a
bound caller identity and records it in `created_by_session`. CLI sends the
unchanged action through HTTP-over-IPC MCP, prints JSON on success and reports
the same backend error text on stderr with exit 1.

### PR line reviews

Desktop command arguments and HTTP bodies use the same camelCase fields.

| Method | Route | Arguments |
|---|---|---|
| GET | `/repo/pr-line-threads` | `repoPath`, `prNumber`, optional `after` |
| GET | `/repo/pr-open-threads` | `repoPath`, `prNumber` — returns the `get_pr_open_threads` string |
| GET | `/repo/pr-thread-comments` | `repoPath`, `threadId`, optional `after` |
| POST | `/repo/pr-thread-resolved` | `{repoPath, threadId, resolved}` |
| POST | `/repo/pr-thread-reply` | `{repoPath, threadId, body}` |
| POST | `/repo/review-suggestion` | `{edit}` (see `apply_review_suggestion`) |
| POST | `/repo/pr-thread-agent-prompt` | `{thread}` |
| POST | `/repo/pr-conversation-view` | `{comments}` (see `pr_conversation_view`) |
| POST | `/repo/pr-comment-checkbox` | `{toggle}` (see `toggle_pr_comment_checkbox`) |
| POST | `/repo/pr-draft-review` | `{repoPath, prNumber, draft:{headSha, body, event, comments}}` |
| POST | `/github/work-item-visit` | `{itemUrl, commentCount}` — returns `{count, sinceMs}` (`visit_work_item`) |
| POST | `/timeline/list` | `{repoPath?, category?, query?, limit?, badgeOnly?}` — returns `{events, pendingErrors}`, newest first; `badgeOnly` skips fetching rows (`timeline_list`) |
| POST | `/timeline/acknowledge` | `{id}` — acknowledges a system error without removing it (`timeline_acknowledge`) |
| POST | `/timeline/record` | `{category, kind, title, text, detail?, repoPath?, link?, dedupKey?}` — returns the row id; a repeated `dedupKey` returns the existing row's id (`timeline_record`) |

Draft submission rejects a moved reviewed head and pins REST `commit_id`. Thread and comment connections expose pagination; outdated threads retain null current lines. Thread shapes match `get_pr_line_threads`: comment authors carry `bot`, and each thread carries a nullable parsed `finding` (untrusted bot text).

### PR actions

| Method | Route | Arguments |
|---|---|---|
| GET | `/repo/pr-action-state` | `repoPath`, `prNumber` |
| POST | `/repo/pr-auto-merge` | `{repoPath, prNumber, enabled, mergeMethod?, expectedHeadSha?}` |
| POST | `/repo/pr-merge-queue` | `{repoPath, prNumber, enqueued, expectedHeadSha?}` |
| POST | `/repo/pr-merge-or-enqueue` | `{repoPath, prNumber, mergeMethod, expectedHeadSha}` |
| POST | `/repo/pr-rerun-failed` | `{repoPath, runId}` |

The routes share desktop command results. Enabling auto-merge and queue entry require the reviewed head. Merge policy read failures stop writes. The legacy `/repo/post-pr-review` and pinned `/repo/pr-draft-review` reject empty REQUEST_CHANGES bodies.

## Account actions

`POST /accounts/action` accepts the tagged core account action directly, without an IPC `request` envelope. It is registered identically on desktop and headless routers with the loopback-or-authenticated route guard. TCP listeners additionally require transport authentication, including loopback requests. Reads return metadata and credential presence only; no action returns a token. List/add/test/remove, site operations and write-only token replacement/clear share the Rust account owner service. See [the account action table](../backend/github.md#shared-account-registry). Frontend mapping lives in `src/transport/commandTable.ts`.

### Account credential entry

`POST /accounts/secret-form` accepts the same metadata-only request as
`account_secret_form` (see the Tauri command reference). It requires local or
authenticated access and a desktop host; a headless host returns an error. The
request waits for native entry and returns status only, with `Cache-Control:
no-store`. It never returns a nonce or credential. Account forms cannot be read
through `GET /secrets/forms/{nonce}` or submitted through
`POST /secrets/forms/submit`, even with the correct nonce. Ordinary secret forms
retain their existing mobile capability support.

### History-anchored viewport scrolling

`POST /sessions/:id/terminal/scroll-to-anchor` accepts `{ "anchor": number | null }` and returns `{ "ok": true }`. The anchor is an all-time row index including evicted rows, matching grid-frame `historyBase + historySize - displayOffset`. Null follows the tail; a trimmed anchor clamps to the oldest retained row. The request is coalesced with offset requests and applied under the ticker VT lock, so intervening output cannot move the target.

Codex session lifecycle snapshots (`GET /sessions`, `session-state-changed` SSE,
and the equivalent desktop IPC) include optional
`codex_binding: { "session_id": "<native thread UUID>" }` only while the native
hook evidence passes live PID, rollout id and cwd validation. Omission retracts
exactness; clients must not substitute a heuristic discovery ID. The existing
`GET /sessions/:id/chat-view` route repeats validation on every Codex read and
returns `not_bound` when evidence is missing or stale. Native hook binding also
applies to PTYs created through the HTTP agent route, MCP agent spawn and generic
`POST /sessions`: their readers use the live identity inherited by the child, not
an absent transport caller identity.

### Desktop close notification

`close-dialog` SSE carries `{kind: "ask" | "confirm_quit", sessions: number, background_available: boolean}`, identical to the desktop event. Browser clients do not render host close prompts. Native lifecycle commands `request_quit` and `resolve_close` are deliberately desktop-only and have no HTTP route.

### Tasks start-work brief

`POST /tasks/start-work-prompt` accepts `{ "repoPath": "/repo", "input": {
"key": "TASK-1", "url": null, "title": "Title", "body": "Description" } }`
and returns a JSON string. It reads `.tuic-start-work.md` with repository
containment and UTF-8/size guards, substitutes sanitized item fields once, or
uses key/title/body when absent. Template read failures return an error. Its IPC
twin is `build_start_work_prompt`; the host wraps and caps the returned brief
at delivery.

### Tasks provider bridge

`POST /work-items/provider-bridge` is the HTTP twin of `work_item_provider_bridge({input})`. Body: `{action:"claim", requestId}` returns the typed provider request or null when already claimed/expired; `{action:"complete", requestId, value}` completes a claimed request and returns null. The route requires local or authenticated access. Clients subscribe to `work-item-provider-request` on `/events`, whose payload contains `request_id` and `request`; only a client with the target provider loaded should claim it, within 5 seconds; then an unclaimed request expires. A `resolve_url` request that a client completes with null is sent again with the same `request_id` for the other connected clients, so a client must not claim an id again that it completed with null. Rust alone creates pending requests after MCP validation and write opt-in. Replies are validated as Tasks DTOs before entering model output.

`project_work_items` / `POST /tasks/project`: accepts `{items, fields, query}` using the work-item DTOs. Returns `WorkItemGroupedPage` with the filtered unique count, no cursor and one unnamed group when no grouping is selected. Pure Rust projection, maximum 1,000 collected items, no provider access or persisted state.

Settings policy foundation (#1786-9cbd): the existing
`POST /mcp/confirm-response` also answers backend-built settings proposals shown
by `mcp-confirm`. Only the first answer settles a question. A settings grant is
bound to its origin connection and original target/revision/content, lasts at
most 300 seconds from proposal creation, and cannot be replayed. There is no new
settings HTTP endpoint in this step; replacement settings transport publication
remains separate.

## Open desktop Markdown files

| Method | Path | Request | Response |
| --- | --- | --- | --- |
| GET | `/repo/open-markdown-tabs` | `cwd` query: session directory | Array of `{id,title,relative_path,folder,absolute_path,fs_root,opener_tuic_session?}` |
| PUT | `/config/open-markdown-tabs` | `{tabs:[{id,repoPath,filePath,fsRoot?,openerTuicSession?}]}` | `null` |
| DELETE | `/repo/open-markdown-tabs` | `{cwd,id}` | `null` after desktop close, or an error reason |
| POST | `/config/open-markdown-tabs/close-result` | `{requestId,reason}` | `null` (loopback only; null reason means closed) |

GET uses the existing remote authentication and returns 403 for unregistered
directories. Repository/workspace ownership is computed by Rust. Only `.md` file tabs owned by the repository are listed, including external
files that the desktop opened. No contents are included. `folder` is null for a
repository-root file and otherwise names its parent folder.
PUT is the desktop publication twin and refuses non-loopback clients, including
authenticated remote clients. The in-memory list resets with the backend.
`open-markdown-tabs-changed` has an empty payload and is emitted on IPC and SSE;
consumers reread after this event or SSE resynchronization. DELETE uses the same
scoped list to locate the tab. `open-markdown-tab-close-requested` carries
`{request_id,tab_ids,expires_at_ms}` on IPC and SSE. `tab_ids` includes every desktop
tab for the same repository and normalized absolute file path. Only the owning
desktop decides whether live edits, comment drafts or unsent changes allow closing;
it checks all matching tabs before closing any. Closing a background tab preserves
the active desktop view. An unloaded desktop WebView returns a reason immediately,
asking the user to show the desktop window. Other unanswered requests expire after
10 seconds without forced closure. Files stay on disk.

### Immediate Design Mode browser commands

Design Mode captures accept per-call `format` (`webp` by default or `png`),
`quality` (WebP 1–100, default 25) and optional `max_long_edge` (positive pixels,
downsize only). Use WebP for text/layout, quality 50+ for small glyphs/icons, or
PNG for pixel-exact detail. Responses report path, format, quality (`null` for PNG),
bytes and media type; MCP sends a correctly typed image block. Token cost follows
pixel dimensions, not file format or bytes (Claude: about 1,296 tokens per
megapixel, capped at 1,568 standard / 4,784 high-res). HTTP/IPC use the same
screenshot fields in `args`; no user setting is added.

`POST /design-mode/start` returns `armed` only after the extension acknowledges the requested page through a correlated internal `ready` command. Failed acknowledgment returns `browser_not_ready` and closes the owned launch. Stop closes and reaps that dedicated launch. The extension starts receiving at worker boot; a sidebar gesture is not required to choose the initial reviewed tab. Native disconnect closes the command queue, so later requests return `browser_disconnected` immediately instead of timing out. Eval needs the owner's sidebar consent for the armed session and the page host; without it, eval returns `eval_not_granted: grant needed: click Allow agents on this host`. Every command on a remote host needs the same consent and otherwise returns `host_denied`. Local reload, errors, navigation and screenshots need no consent. Chrome's capture permission remains a Chrome prerequisite.

`POST /design-mode/command` accepts `{repoPath, action, args}`. Actions are
`navigate` (`args.url`), `reload`, `screenshot`, `errors`, and `eval` (`args.script`,
optional `args.result_offset`). Command arguments are bounded at 256 KiB. Eval returns
`{evidence, total_bytes, next_offset}`: the redacted JSON value is paged in 16 KiB
UTF-8 pages, and `next_offset` is `null` on the last page. Pass `next_offset` as
`result_offset` to read the next page; each page evaluates the script again, so page
only deterministic expressions. Screenshots that exceed 512 KiB are downscaled in the
browser until they fit, and the response reports `downscaled`.
It shares the `design_mode_browser_command` IPC implementation. The extension's
existing native port receives commands over a pending native-host IPC receive;
replies match UUIDs and expire after ten seconds. Errors include `not_armed`,
`command_timeout`, `host_denied`, `eval_not_granted` and `tab_not_visible`.
Legacy `/design-mode/navigate` and `/design-mode/reload` keep the restart-safe
heartbeat sequence contract. Immediate commands do not change those sequences.

### Tasks comment comparison

`compare_work_item_comments` / `POST /tasks/compare-comments` accepts `{detail, previous, enabled, followed}` and returns `{snapshot, notify}`. `detail` is the unchanged WorkItemDetail; `previous` is null or `{latest, ids, count}` (latest is a UTC timestamp in milliseconds). The pure Rust comparison has no provider IO or persistence. First observations, disabled/unfollowed inputs, older comments and edits are silent. GitHub full comment counts cover normal comments outside the first page. Desktop and HTTP use the same implementation.

### Shared session wake

`POST /sessions/wake` accepts `{tuicSession}` and returns `{ok:true,session_id}`. It has the same local-or-authenticated guard as suspended-session actions and maps to IPC `resume_session`. An already-live target returns its current PTY. A failure returns HTTP 400 with `{error}` and retains the record. A process that ends before it is ready also retains it and publishes `session-suspended` again. MCP session list/status expose retained sessions with `state:"hibernated"`; submit resumes and returns `status:"resuming"` after accepting input into the existing ready-window queue. Mail wake failure reports `resume_error` without deleting inbox mail. A wake without a person (mail, submit, a queued command) resumes an agent only when its saved conversation is verified. Otherwise the tab stays suspended, the error says that the user must open the tab, and mail stays in the inbox. When the resumed agent is ready, its terminal gets the notice for that mail. For the same reason MCP `session action=suspend` refuses an agent without a verified conversation (`Cannot suspend: no resumable agent session`); a suspend by the user does not. A resume by the user (`resume_session`, `POST /sessions/wake`) has no such limit.

`session-created` carries optional `tuic_session` on IPC and SSE so a backend wake reattaches the existing suspended tab. A client binds the session to its tab with the same `tuic_session` when that tab has no PTY, so a tab that another client resumed first keeps its name and does not appear twice. Hibernated terminal aliases remain valid peer-mail addresses.

### Account-scoped GitHub review and action ports

`host.githubReviewThreads(account, reference, after)` returns the core B6 review
thread page, including head SHA, bot authors and parsed findings.
`host.githubPrAction(account, reference, request)` calls core B7 policy.
Both require `net:http` and an on-disk manifest declaring `providers: ["github"]`.
The reference must identify a GitHub pull request in the selected account. Core
loads that exact account credential, never a local repository default. Cross-account
references fail before credential lookup. No token is returned to the plugin.

Requests use `action`: `state`, `auto_merge` (`enabled`, optional `mergeMethod`,
`expectedHeadSha`), `queue` (`enqueued`, optional `expectedHeadSha`), `merge`
(`mergeMethod`, `expectedHeadSha`), `rerun` (`runId`), or `review` (`draft` with
`headSha`, `body`, `event`, `comments`). Existing core reviewed-head validation,
merge queue policy and shared request budgets apply unchanged. The desktop command
`plugin_github_action` and `POST /api/plugins/{plugin_id}/github` accept identical
`{account, reference, request}` payloads (IPC also supplies `pluginId`).
The GitHub Work runtime binds both ports when it registers each configured account.
No live write or desktop-load verification is implied by recorded-fixture tests.

### Guarded automated agent input

`POST /sessions/{id}/input-if-empty` accepts `{ "text": "[noop]" }` and returns a boolean. `false` means no input was sent because the agent is not ready, awaits input, has a tracked draft, or has queued commands. The backend serializes checks, split writes, and bookkeeping against raw user input. IPC equivalent: `send_agent_input_if_empty`.

## Shared settings action (#1787-4778)

Both the desktop HTTP server and headless `tuic-remote` register this route through the same shared router. They also share `GET /config` and `PUT /config`, used by browser Settings hydration and refresh; reads retain the existing credential redaction. Headless upstream `begin_login` returns `unavailable` before resolving or contacting an upstream; bridge installation and opening agent config files remain desktop-only.

POST `/settings/action` accepts the Rust-generated settings envelope directly, identical to IPC `settings_action` request and MCP settings arguments. It requires local or authenticated access. Describe is bounded to 128 fields per page. Owner edits require explicit target and expectedRevision; structured errors contain no input values. The owner inventory is complete; the same gate rejects future unresolved gaps. Typed workflows use `{action:"perform",target:{kind:"machine"},store,operation}`. The store selects the Rust operation DTO: github_accounts, ego (also expectedRevision), upstreams, connections, circleci, telegram, and voice in dictation builds. Dynamic-choice describe/refresh uses target, store and paths; catalogue describe uses bounded filters instead.

A revision-checked `patch` to the machine `agents` store can `create` the first record at `/agents/<known-agent>/run_configs`. The host initializes missing agent settings in the same transaction; unknown agent types are not initialized.

Gated HTTP and IPC edits return `confirmation_required` with `proposalId` and do not write.
Confirmation applies only when a change adds authority: enabling or widening a listener, loosening authentication, replacing TLS material or weakening TLS, enabling the relay or changing its destination, adding or replacing an executable, launcher argument or stdio upstream command, and adding a tunnel forward or auto-connect. Narrowing, disabling, lowering a timeout and no-op edits apply directly. The owner's own Settings window (the native `settings_action` command) applies every edit directly; HTTP, MCP and other native callers get the proposal flow. No request field can claim owner-window intent.
Replay the exact original edit with `approval: "<proposalId>"` and `confirm: true`.
The same request opens the existing all-client human confirmation dialog, waits for the
answer, and, only after approval, commits the exact edit under its original caller.
A decline, expiry, changed edit, caller mismatch or reused approval cannot commit.
HTTP proposal identity uses the source IP, not the ephemeral TCP port; every request
still requires local or authenticated access. MCP callers can continue to use
`ui action=confirm proposalId=...` followed by an exact replay with `approval`.
Tunnel forward lists, including empty replacements, require confirmation like tunnel ports.

POST `/api/plugins/{plugin_id}/http` accepts optional `requestId` (UUID). POST `/api/plugins/{plugin_id}/http/cancel` accepts `{ "requestId": "<UUID>" }`; both use the shared IPC backend. Cancellation covers headers and body. Early cancellation markers expire after 60 seconds and the shared registry is capped at 4096 entries.

### Audio choice availability (#1908-c327, #1909-0d24)

Existing input/output device enumeration returns the same device objects on success, including a successful empty array. Backend enumeration failure now returns an error rather than an empty array. Internal settings choice refresh reuses those owners; cache-only describe and typed voice asset actions are not new public routes in this change. The settings transport cutover remains separate.

`GET /events` carries `pty-bell` with `{session_id}`. Both session WebSocket formats carry `{type:"bell"}`. Bells originate in the PTY reader, independently of grid frame serialization or desktop visibility.

Terminal ego recovery snapshots appear as `state.provider_recovery` in session
snapshots and `session-state-changed` events: `{phase, next_attempt_ms, attempt}`.
`POST /sessions/{id}/force-retry` (IPC `force_retry_provider_recovery_command`)
returns `null` on success or HTTP 409 `{error}` on refusal. It shares MCP
force-retry validation and the input lock: non-empty composers are never overwritten.
The field is omitted when no recovery is active. MCP `session action=force_retry`
submits `/retry` once to a recovering ego PTY and returns `{submitted:true,
session_id}` or an error; it requires a loopback or credential-verified caller.

### Application log acknowledgements

`POST /logs` accepts `{ level, source, message, data_json?, audience? }` and
returns HTTP **204 No Content** after adding the entry to the backend log ring.
`DELETE /logs` also returns 204 after clearing the ring. The matching browser
RPCs (`push_log`, `clear_logs`) resolve without a JSON value. Data-returning RPCs
still reject empty bodies. `GET /logs` returns the log entries as JSON.

Mobile lifecycle diagnostics use the existing `POST /logs` route. A prior
abnormal document's bounded trail uses source `app`, level `warn`, audience
`diagnostic`, and message `Mobile previous document lifecycle trail`. The client
keeps that report in per-tab session storage until an acknowledged upload. A
lost acknowledgement can cause a retry; this route does not provide durable
exactly-once delivery or persist the backend ring across an app restart.

Browser dictation also mirrors at most six content-free lifecycle debug records per take through `POST /logs`. Read them with `GET /logs?source=dictation&level=debug&audience=diagnostic`. Messages start with `Browser dictation lifecycle:`; `data_json` contains `event`, a per-take `sequence`, `sessionId`, `takeId`, recording/discarding flags and the first error code when applicable. Session ID is null for an unbound AI Chat draft. This uses the same bounded, best-effort backend ring, not a persistent event journal.

### Telegram request streaming (1959-162a)

Telegram replies now use TUIC-driven receipt (👀), working (👨‍💻), waiting (🤔), answered (👍) and failed (👎) reactions. An ephemeral native draft shows Italian status lines or unapproved agent previews; it refreshes while work continues and the final reply replaces it. Acknowledgement of work requires inbox Read and a new recipient turn. PTY intent/activity and AI Chat assistant chunks share request correlation; finish remains authoritative after draft retirement. Telegram-mail-woken AI Chat turns automatically send their settled assistant text if finish has not answered. Queue and no-reply notices occur at ten minutes and sixty seconds after Read respectively. Restart keeps no request history. Phone rendering requires a live check after the backend restart.

### Styled terminal log wrap boundaries

Rows returned by session `format=log` output and the `format=log|text` WebSocket include `wrapped: boolean` alongside `spans` and `cols`. True means the next row continues this logical line: concatenate span text verbatim, with no added space or newline. False means a hard line boundary. A finalized log row can wrap into the first current-screen row. Wrapped rows preserve real trailing spaces. MCP session text output applies these boundaries before redaction.

### Settings change stream

`GET /events` publishes `settings-changed` with `{section: string, generation: number, persisted: boolean, applied: boolean}` after a durable settings-facade write. A persisted apply failure also emits a hint, with `applied: false`; its structured error carries the same generation. A refusal or failed persistence emits no hint. Successful reads expose the current generation, while owner `revision` remains the compare-and-swap token. The counter is process-local and resets after restart: clients must refetch their active settings snapshots after SSE connect, reconnect or `lagged`, not compare generations across process lifetimes. Values and credentials are never included in the event.

### Frontend shortcut metadata publication

`POST /settings/action` and IPC `settings_action` accept `{action:"publish_plugin_keybinding_actions",actions:["plugin:pluginId:commandId"]}`. IDs are validated and bounded; the newest frontend publication replaces the process-local set. This is runtime metadata, not configuration persistence. It returns persisted=false/applied=true and does not emit settings-changed. Existing host-issued caller guards apply. Explicit keybinding choice refresh reads this set with built-in actions.

## Settings startup and recovery

The published Settings startup sequence and GitHub/Ego owner contracts are documented in [Settings startup workflows](../backend/settings-startup.md). Device-login status is not authentication success; owner revisions, confirmation proposals and persisted-but-unapplied outcomes require their distinct recovery paths. Do not substitute a legacy HTTP command for an action absent from the Settings schema.

### CircleCI credential settings (#1991-bd88)

The machine-scoped `circleci.token` descriptor is write-only. Read
`{action:"get",target:{kind:"machine"},store:"circleci",paths:["/token"]}`
through MCP `settings`, IPC `settings_action`, or HTTP `POST /settings/action`.
Readback returns only `stored.status` and `effective.status`: `set`, `unset`, or
`unavailable`. It describes the stored TUIC token, not environment or CLI fallbacks.
Use `{action:"perform",target:{kind:"machine"},store:"circleci",operation:{action:"set_token",token:"..."}}`
or `operation:{action:"clear_token"}`. Both actions use the existing CircleCI
owner; replies contain only token presence. Clearing the stored token does not
remove `CIRCLE_TOKEN` or the CircleCI CLI configuration. The Git & GitHub page
continues to show the effective token source. No transport returns the token.

### Durable managed-agent launch

`POST /agents/launch` (loopback or credential-verified caller) and IPC `managed_agent_launch { request }` use the same Rust transaction as MCP `agent action=launch`. Send:

```json
{
  "idempotency_key": "story-worker-1",
  "parent_session_id": "<registered-peer-uuid>",
  "name": "worker-1",
  "keep_open": true,
  "workspace": {"existing_path": "/absolute/checkout"},
  "spawn": {"agent_type": "claude", "prompt": "Perform the task"}
}
```

For a new workspace use `workspace: {repo_path, branch, base_ref?}`. No fallback checkout is used after a refusal. `spawn` accepts the existing MCP spawn options; do not put `cwd`, `name`, `keep_open`, `action`, `parent_session_id` or `idempotency_key` inside it. These values belong to the transaction. Model, account and local brief policy remain caller-owned.

The receipt includes `launch_id`, reserved `session_id`, `stage`, `status`, `live`, `prompt_delivery`, `ready`, `reason`, `workspace_path`, `warm_artifacts`, and the original `child` spawn response when available. Read it with `{launch_id}` on the same endpoint, or repeat the identical creation request. Keys are scoped to the explicit parent identity. A changed request under the same key returns `idempotency_conflict`. Retain the key across connection loss; do not generate a new key to retry. A launch does not depend on the connection that requested it: when the client stops waiting, TUIC finishes the launch, and the identical retry waits for it and returns its child. If the parent closes before the child starts, the launch reports `blocked` and keeps its workspace.

`status` is `created`, `prompt_delivered`, `ready` or `blocked`. `prompt_delivery=delivered` proves argv handoff or successful queued PTY submission, not model acceptance. `ready` additionally requires the native Ready-screen adapter and the shared idle/completed session projection. Terminal movement or silence alone is insufficient. Deferred prompt timeouts (including parentless automation/workflow children after the 30-second budget), questions and a refused turn (`agent_state=error`, with its message in `last_error` and `reason`) report blocked; the initial prompt stays queued and a retry never re-enqueues it. Warm-artifact readiness is a separate observation, not a promise that copying or setup has finished before the child starts.

The journal in the app data directory (`launches` in `tuic.sqlite3`) persists request digests and resource identities, not prompt/environment bodies. Its checkpoints precede workspace and PTY creation. A creation window stays uncertain after the end of the TUIC process, a failed checkpoint write, or a restart of the TCP server that received the request (remote access settings). The local socket does not restart (`worktree_creation_uncertain`, `child_creation_uncertain`). It returns blocked rather than attempting that side effect again: after a restart the journal cannot show that the workspace belongs to this launch or that its setup finished. A retained live child is recovered by its reserved identity; missing delivery metadata stays unknown. An exited child or server restart never causes the same key to create a replacement. Journal records are retry tombstones, deleted `retention.launch_days` after they reach `created` or `blocked`, unlike the process-lifetime `task_id` in a child response. On uncertain workspace creation inspect the requested repository/branch before a separate, explicitly chosen launch.

Native automation and workflow run bindings also use this transaction through `managed_launch`: automation run IDs and workflow attempt IDs provide stable keys, with an in-process run-owner scope when no peer parent exists. No synthetic peer is registered. Run-owned children use the same pinned-name and explicit keep-open path as MCP children; the existing run controller still owns cancellation and completion. The unkeyed public `spawn` compatibility action continues to use the same low-level PTY spawn implementation.

#### Byte-bounded MCP-compatible terminal output

`GET /sessions/{id}/output?format=mcp&byte_budget=4096` (or `format=mcp_raw`)
uses the same validator and immutable snapshot pager as MCP `session output`.
`byte_budget` must be an integer from 1024 to 65536. The compact JSON response,
including the page envelope, fits that UTF-8 byte budget; HTTP/MCP framing does
not count. It returns `encoding:"json-text"`, `chunk`, `offset`, `total_bytes`,
`continuation`, `omitted_fields`, and `expires_after_seconds`. Concatenate chunk
values, then parse JSON. Continue on the same session and format with the opaque
`continuation` query parameter until it is null. A token defaults to 4096 bytes
when the budget is omitted. Snapshots expire after 300 seconds, restart or cache
eviction; invalid or expired tokens fail explicitly. Concurrent output cannot
change a captured snapshot. Other output formats keep their existing contract.
See [the full paging and inventory contract](../backend/mcp-http.md#compact-inventories-and-byte-bounded-response-snapshots).

HTTP MCP-compatible output tokens share the local `ipc` continuation scope with
IPC MCP passthrough for the same target. A local caller holding a token may
resume it through either transport. This is not a new authentication boundary;
normal endpoint admission still applies. Remote byte-budget requests reject
legacy daemons that do not return the bounded envelope.

### Frame workload evidence

`POST /debug/frame-workload` accepts `{ "recording": "<schema v1 JSON>" }` and returns the saved path as a JSON string. Same writer and payload as `save_frame_workload` IPC; 8 MiB request cap, 6 MiB recording cap, existing authentication. Writes rotate two instance-local content files and run on the blocking pool. See [stall evidence](../backend/stall-journal.md).

### Startup owner discovery and interactive login

`POST /settings/action` shares these typed perform requests with IPC/MCP:

- Machine `github_accounts`, `operation:{action:"list_accounts"}` returns owner
  metadata, credential presence and revision; no secret values or auth document.
- Machine `ego`, `expectedRevision` from its machine read and
  `operation:{action:"begin_login",provider:"openai-codex"}` returns a bounded
  `flowId` and `sessionId` for human authentication. Terminal output/input use the
  existing session HTTP/WS APIs; Settings does not transport codes or tokens.
- The same Ego envelope with `operation:{action:"login_status",flow_id:FLOW}`
  returns `interactive`, `closed` with owner credential presence, or `expired`.
  Status does not compare `expectedRevision`; begin does. Closed is not success.
  Refresh providers explicitly after the person completes login. Configured
  executable/workspace changes invalidate status with `conflict`.

See [startup workflows](../backend/settings-startup.md#interactive-login) for
expiry, retained-terminal cleanup, readback and error semantics.

#### Dictation correction Settings records

`POST /settings/action` describes the machine-owned `corrections` store. Get
`/replacements`, create/remove records keyed by `from`, and set
`/replacements/<JSON-Pointer-escaped heard text>/to` with `expectedRevision`.
The same owner backs `PUT /dictation/corrections` and its existing `{map}` body.
Persistence precedes runtime adoption and value-free `corrections` change hints.
No microphone is opened. Non-dictation builds describe unavailable fields.

Legacy upstream credential POST/DELETE now shares the IPC state-bearing owner
adapter and emits value-free `upstreams` Settings generations after persistence.
Failed validation or vault writes emit no hint; compound durable-vault failures
emit an unapplied hint so readers reload instead of assuming nothing changed.

### MCP static repair errors (#2007-59f6)

`POST /mcp` rejects native static input-schema violations before effects with
`invalid_arguments`, bounded value-masked `violations`, `effect=not_started`, and
`retryable=false`. Correct the identified JSON-pointer fields before retrying.
See the native argument repair contract in the MCP backend guide. Progress HTTP
and IPC use the same raw 500-Unicode-scalar text limit as MCP.

### GET /mcp/usage

Last 7 days of MCP usage per role, from the persistent daily rollup (#2808-5998). Gated by `mcp_usage_rollup_enabled` (default on): when off the body is `{"enabled":false,"days":7,"roles":[]}`. Body-free; shape and limits in the MCP backend guide, "Persistent usage rollup". IPC: `get_mcp_usage`.

### GET /mcp/audit

Gated by `mcp_call_audit_enabled` (default off in release, on in debug): when off the body is `{"enabled":false,"records":[]}`. Rows add `outcome`: `replied`, `error` or `cancelled`. IPC: `get_mcp_audit`.

Returns a bounded, body-free runtime MCP call outcome projection (100 newest rows,
1024 retained per instance). Includes call/parent correlation UUIDs, recognized
operation, target digest, UTF-8 response text bytes, application error and separate
transport/effect uncertainty. HTTP and ACP tools/call share the instrumentation.
See [MCP runtime audit](../backend/mcp-http.md#runtime-call-outcome-audit-2010-30a7)
for measurement, retention, privacy and retry-grouping limits. Reply construction
does not prove delivery; cancelled/lost replies must not imply no effect.

Modern `/mcp` managed calls may omit `mcp-session-id` while carrying the exact
host-issued `x-tuic-session` for a live PTY/ACP peer. Internal identity recovery
adds no legacy response session header. Missing identity returns structured
`identity_context_required` with `effect=not_started`, `retryable=false` and one
context-change repair attempt; a request repeated unchanged cannot repair it.

## Durable peer-mail subscriptions

These endpoints accept a loopback or credential-verified caller, use the existing MCP peer identity from `Mcp-Session-Id` and
respect the `agent` tool enable switch. They do not accept a recipient identity.

| Method | Path | Contract |
|---|---|---|
| POST | `/agent/subscriptions/action` | Same `subscribe`, `inbox`, `ack`, `unsubscribe` request and validation as the MCP agent tool |
| GET | `/agent/subscriptions/{id}/events` | Continuous SSE; one `mail` event per pending batch cursor, with messages, cursor, acknowledged_cursor, missed_count and has_more |

Create with `{"action":"subscribe","subscription_id":"pump","filter":"actionable"}`.
Process each batch and post `{"action":"ack","subscription_id":"pump","cursor":N}`.
The filter defaults to actionable; alternatives are all, exit, failure and report (TUIC `child_report` mail only).
Reconnect replays retained **unacknowledged** batches. `Last-Event-ID` is not an
acknowledgement. The journal retains 1000 messages per peer across restart;
matching unacknowledged evictions are explicit in missed_count. Legacy inbox
reads do not consume this reader. Subscription ACK observes exact live delivery
IDs without advancing the legacy cursor or acknowledging its loss watermark.
`byte_budget` and `continuation` are unsupported for subscriptions; acknowledge
each bounded batch, then read again when `has_more` is true. These endpoints
require the bound `Mcp-Session-Id`; a stateless `x-tuic-session` alone is not an
HTTP subscription binding. See [retention and notification semantics](../backend/mcp-http.md#durable-independent-mail-subscriptions).

## Inbound agent webhook

`POST /agent/webhook/{to}` delivers an external event, or the result of a script, to
an agent as mail. `{to}` is the recipient: its `tuic_session`, registered peer name,
PTY id or terminal alias (for example `tu-3`). The raw request body is the payload,
as UTF-8 text; any content type is accepted, so a service can post its own JSON.

```bash
curl -sS --fail-with-body --unix-socket "$TUIC_SOCKET" --data-binary @result.json \
  "http://localhost/agent/webhook/$TUIC_SESSION"
```

`--fail-with-body` makes a refused request exit non-zero. Windows has no `$TUIC_SOCKET`,
and the TCP port listens only while remote access is on, so Windows launch instructions
use `tuic agent send <recipient> "<result text>"` over the named pipe instead (same send
path; the sender is then the calling session, not `webhook`). With remote access on, any
device can post to the TCP port. The caller must be on loopback or authenticated; the
`agent` tool enable switch applies.

The payload uses the same `send` path as `agent action=send` with normal urgency. The
sender is always `webhook`, which is not a peer, so a reply to it is refused. A managed
recipient receives only the payload-free inbox notice in its terminal; the payload is
never typed into the terminal. The response is the `send` result (`message_id`,
`delivered`, `delivery_path`).

| Status | Cause |
|---|---|
| 200 | Mail filed; read `delivered` and `delivery_path` for the wake route |
| 400 | Unknown recipient, the `orchestrator` role address (the webhook has no caller to resolve it from), empty body, non-UTF-8 body, or `agent` tool disabled; nothing is filed |
| 403 | Remote caller without authentication |
| 413 | Body larger than 64 KB (the mail size limit); nothing is filed |

Plugin catalogue entries returned by `fetch_plugin_registry` can include optional
`contentSha256`. Installed plugin discovery returns the same field computed from
the installed payload, not from manifest input. Both transports use the same Rust
manifest serialization and payload identity algorithm. See [Plugin Registry](../plugins.md#plugin-registry).

Session state can carry `question_is_declared: true` only when its read-time snapshot publishes a declared progress question. It is absent when a native dialog or confirmed CLI question wins, or no declared question is published. Only phone presentation reads it: with `shell_state: "busy"`, show working and hide answer keys while keeping the Needs you item. Idle shows the question controls. Older hosts without this field retain their previous phone presentation. Other published question and activity fields are unchanged.

Session state can carry `question_card` (`{request_id, kind: "questions" | "plan_approval", questions: [{header?, question, options: [{label, description?}], multi_select, free_text}]}`) while `awaiting_input` belongs to the same native request. `choice_prompt` can then carry `header`, `question_index` and `question_count` (1-based) from that card. Both are absent otherwise and never change the option keys. Desktop IPC state uses the same Rust snapshot. `phone_choice_prompt` carries the existing ego single-question fallback only when no terminal `choice_prompt` exists. It is projected once in Rust for phone controls and write validation; it does not change the native wait or desktop selector. `question_takes_text` is `true` while an open ego dialog takes a text and has no options, so a yes or no does not answer it; it is absent otherwise, also for a question that the agent declared.

Session state can carry `current_tool` (string, at most 64 characters): the newest live native tool name of an agent session, from verified hook or protocol metadata (#2636-5551). It is absent when no tool call is live and while the shell is idle. It never carries tool arguments and never changes `shell_state`, `agent_state` or `awaiting_input`.

An ego session can also carry `native_children` (array of child labels in flight, omitted when empty) and `native_turn_outcome` (outcome of the last settled native turn, such as `completed`, `interrupted` or `failed`) (#2674-1be8). Both come from ego `agent-event` frames, are cleared on process exit and never change `shell_state`, `agent_state` or `awaiting_input`.

`choice_prompt.command` is optional display-only command text from the uniquely
owned pending Claude Bash hook receipt after a matched PermissionRequest.
A Notification alone, or missing or ambiguous ownership, omits it.
Claude sends that receipt after it draws the dialog, so the first snapshot can lack the
command. The text itself is not in `expected_choice_signature`, but `dialog_id` changes
with it, so an answer for the dialog without its command is then refused.
Desktop IPC snapshots carry the same field.

Native question `choice_prompt.selection_mode` can be `navigate-only` for a
clipped Claude form. Its `↑`, `↓`, and `↵` option keys denote previous, next,
and select-highlighted controls, not native answer labels. Send one Up, Down, or
Enter respectively; never append Enter to a navigation key. The same payload
and semantics apply to desktop IPC state.

### Remote session closure

MCP `session action=close` accepts a remote `connection_id` or connection-qualified session reference. The host resolves aliases on the owning daemon and sends authenticated `DELETE /sessions/{id}`. The caller's own PTY remains protected from self-close, and non-loopback MCP callers cannot invoke destructive close actions. A disconnected connection reports an error; it never falls back to a local session. HTTP DELETE and local MCP close use the same teardown, session-closed events and retained output tombstone. Repeating a close of a retained tombstone succeeds. Both also close a suspended session on the daemon that owns it, by stable `tuic_session`, old PTY id or alias: its saved record is deleted, as `forget` does, so later mail cannot resume it. A reference that matches no live, exited or suspended session returns `Session not found`. Explicit close remains user-directed and is not limited to abandoned shells.

GitHub diagnostics (`GET /github/diagnostics`) also returns `repo_access_errors`:
owner/account/host groups with `repos: [{repo, reason, message}]` and an
optional `oauth_app_url` for every github.com OAuth group, regardless of reason.
`reason` is `not_found`, `forbidden` or `unknown`. Messages are the exact per-alias GraphQL errors.
Only confirmed root `NOT_FOUND` responses enter `repos_not_found` and its 24-hour
exclusion. Other denials are eligible for the next monitoring poll.

Manual GitHub diagnostics refresh uses `POST /github/diagnostics` (no body). It
clears the NOT_FOUND cooldown for all accounts and returns the same diagnostics
DTO. `GET /github/diagnostics` remains read-only. This maps to
`github_diagnostics` with `refresh: true` over IPC; omitted or false is read-only.

### Detached checkout inventory

`GET /repo/structure` and `GET /repo/summary` add `detached_worktrees` beside `worktree_paths`. Each record is `{path, head, short_head, directory_name, state: "detached"}`. The branch map and its workspace IDs do not change. `GET /worktrees/paths` remains a branch-only map for lifecycle and terminal placement. Both discovery backends retain detached checkouts in the additive inventory and exclude only the configured TUIC archive pool. Detached records are read-only sidebar information, not selectable workspaces.

### Directory listing link metadata

`GET /fs/list?repoPath=…&subdir=…` returns the same `DirEntry` shape as `list_directory` IPC. Symbolic links include optional `symlink_target` (link text) and `symlink_target_kind` (`directory`, `file`, or `unavailable`) fields and size 0. These fields are metadata only. Repository reads follow links wherever they point; the requested path itself must stay repository-relative.

### Session usage

`GET /sessions/{id}/usage` mirrors `get_session_usage(session_id)`. It returns
`{agent, model, scope, source, availability, reason, observed_at_ms, stale, lines, quota_windows}`.
Each non-quota line has `label` and `value`; Rust owns token and cost semantics.
Each quota window has `provider`, nullable `plan`, nullable `window_seconds`,
`window_name`, `used_percent`, and nullable `resets_at` (an ISO instant).
The shared desktop/mobile presenter owns quota wording and converts reset and
report instants to the viewing client’s local short date and time.
Availability is `available` or `unavailable`; unknown identity/timestamp fields
are null, not inferred from defaults. Scope is `account_quota` or `session_usage`.
Claude/Codex quota windows describe shared account windows, not session spend.
Claude mobile refreshes retain the local credential plan in the profile-scoped cache
shared with desktop. A missing credential plan stays absent; stale fallback data
keeps its original plan and is marked stale. A mobile primary GET that returns HTTP 429 sets the
same profile backoff used by desktop reads. The delay is at least 120 seconds;
a numeric Retry-After can extend it up to 300 seconds. During backoff, reads
return stale cache or unavailable without another request. Mobile quota reads
never use the generating messages fallback. Timeouts and other errors do not
activate rate-limit backoff.
ego v3
lines retain token categories, currencies, unknown costs and separate subscription
API-equivalent estimates. `observed_at_ms` for ego is report creation, not latest
settlement. Remote sessions are forwarded to their owning daemon or are unavailable.
The request is bounded to 30 seconds locally; ego stdout is capped at 4 MiB.

Worktree discovery diagnostics (#2157): `/repo/structure` and `/repo/summary` also return `worktree_diagnostics: Array<{path: string, branch: string | null, state: "missing" | "duplicate_branch", guidance: string}>`. These records have no workspace ID and cannot select a branch workspace. `/worktrees/paths` remains a branch map with the same deterministic primary path used by lifecycle resolution. Discovery failures return errors and are not cached as empty inventories. MCP repository list entries expose discovery failures as `worktree_error`; ACP workspace resource entries use `worktreeError`. For a repository registered under a remote connection, MCP `repo action=list` reads `branch`, `status`, `is_git_repo` and `worktrees` from the owning daemon (`GET /repo/info`, `GET /worktrees/paths`), never from local git. A disconnected or failing daemon gives `status: "unavailable"` with `remote_error`. Remote rows carry no `ahead`/`behind`.

Unavailable detached registrations are excluded from automatic orphan cleanup in both Ask and On modes, including the Ask countdown. They remain repair diagnostics until restored or explicitly removed. Safe-only removal rechecks availability, so a directory moved after assessment cannot be pruned automatically. Explicit user-confirmed removal remains available.

### Append-only story notes

The shared story service accepts `add_note` with `story_id`, `expected_revision`, `text`, and optional `receipts` (an array of `{runId, commandId}`). `list_notes` takes `story_id` and returns `{type:"notes",value:StoryNote[]}` in append order; `add_note` returns `{type:"note",value:StoryNote}`. Each note includes `id`, `storyId`, `storyRevision`, `text`, `actor`, `createdAt` (Unix milliseconds), and `receipts`.

The backend derives actor provenance and time. It checks the current story revision atomically with the append. A note does not advance the story revision or change its status, claim, criteria, or integration proof. Notes have no edit or delete action. Text must be nonblank and at most 16,000 characters; a note can reference at most 16 distinct receipts. Invalid note input is a user error (HTTP 422).

Receipt references identify persisted workflow event receipts by run ID and command ID, not a policy check name. Each receipt must exist in the same project and plan as the story. The note stores only these identifiers, not a copy of the receipt. A reference is historical evidence, not an assertion that the story is approved or its integration checks are current. All actions use the existing project-scoped IPC, HTTP, MCP, and CLI boundary.

ACP attachment snapshots include `availableCommands`, the latest complete session
command offer, from the answer that opens the session or a later update: each entry has `name`, `description`, and optional `input.hint`.
An empty list revokes earlier commands. IPC and HTTP snapshots use the same shape;
the existing ACP stream carries the original `available_commands_update` update.

### Shared AI Chat selection

`GET /acp/chat/selection` returns `{ workspace, sessionId, replacing }` for the host-configured canonical AI Chat workspace (`sessionId` is nullable). `replacing` names the conversation that `sessionId` continues while the selection is a compaction successor, else `null`; a follower replaces that tab in place. The link is held in memory and is not persisted. `PUT /acp/chat/selection` accepts `{ sessionId: string | null, replacing?: string | null }` and requires local or authenticated access. It persists through the shared config delta writer. Last committed selection wins. Changes, including config deletion cleanup, dual-emit payload-free `ai-chat-selection-changed` on desktop IPC and `/events` SSE. Clients reread on this event and on reconnect; adopting a snapshot does not write it back. Repository focus and session CLI | Chat remain per device.

### Ego terminal usage

`GET /ego/usage?sessionId=<terminal UUID>` returns the same `{ text, tooltip?, usage_agent }` as `get_ego_usage`. Ego terminal usage uses the exact live pid lease and `ego usage --json --session <id>` reports v3–v6. The badge shows the short model name and observed context tokens/capacity. Its tooltip shows the full provider/model. Anthropic models use the existing Claude usage endpoint and ticker; openai-codex models use the existing Codex usage endpoint and ticker. Other providers show model/context only. Ego ledger costs and provider-limit observations do not supply badge quotas; session details still show ledger accounting. Unsupported report versions return an error and log one warning per process, rather than silently emptying the badge. The executable comes from the live terminal, not the AI Chat setting. Local or authenticated access is required. The shared reader caps stdout at 4 MiB and has a twenty-five-second child deadline; the ticker polls every five minutes.

### Headless TLS transport

With `services.tls.mode: "manual"`, daemon TCP routes support HTTPS, SSE over
HTTPS, and WSS on the same port. Like desktop remote access, plain HTTP/WS stays
available on that port for local relay and SSH clients. TLS off retains HTTP/WS. Invalid PEM stops startup before bind;
`tls_active` reports the live TLS listener, not configured certificate paths.

### Cancellable story drafts

The prepare, cancel and story-draft routes require loopback or authentication.
Prepare returns a single-use cancellation handle. Pass it as `requestId` to
story-draft; this invokes the same isolated ego one-shot driver and returns
`{title, storyType, priority, problem, criteria}` only after Rust validation.
The request is nonblank and at most 20000 characters. Cancel signals the owned
turn, including before it starts, and removes the handle. A running draft request
settles after connection shutdown. Dropping an HTTP caller does not skip cleanup.
Unused handles expire after 301 seconds. These calls never save a story.
`create_story` accepts optional `problem` beside `input` and saves both atomically.

### Task-scoped secret injection

The MCP `secret` tool accepts `action: "put"`, `names: string[]`,
`values: string[]` (same order), `scope: string` (task ID), and a positive integer
`ttl` in seconds. It returns `{names,status:"stored"}` without values. Use the
existing authenticated `/mcp` transport; there is no public value-read endpoint.

`POST /sessions/agent` accepts optional `scope`, with the same meaning as MCP
`agent action=spawn scope=...`. Values are injected only into the child env.
Expiry stops new injection; already-bound session masks survive until teardown.
Output is sanitized before raw/text/log HTTP, raw/log/grid WS, terminal history
and tcap output captures. Potential split-secret prefixes are withheld until
resolved, and incomplete trailing prefixes are discarded at teardown. See
[Private secret forms](../user-guide/secrets.md#task-scoped-controller-entry).

## Archive retention cleanup

Archive retention runs on the backend scheduler using repository settings. There is no client-triggered retention endpoint.

`GET /worktrees/archived?repoPath=/absolute/repository` lists every checkout under `__archived/` as `{ path, name, branch, size_bytes, status, changed_entries, ignored_entries, non_build_ignored, non_build_ignored_entries, cow_clone_ignored, cow_clone_ignored_entries, identical_to_main_ignored, identical_to_main_ignored_entries, blocked }` (`non_build_ignored` names up to 20 ignored paths outside `target`, `node_modules`, `dist`, `build` and `.tmp` directories that hold data of their own; `cow_clone_ignored` names up to 20 such paths that are unmodified copy-on-write clones and share every block; `identical_to_main_ignored` names up to 20 such paths that own their blocks but are byte for byte the same path in the main checkout) (`blocked` is null when removal would proceed). `POST /worktrees/archived/remove` accepts `{ "repoPath": "/absolute/repository", "paths": ["…/__archived/name"] }`, rechecks each path (changes, locks, live sessions, index flags, detached commits on no ref), removes it without force and returns `{ "removed": [...], "failed": [{ "path": "...", "error": "..." }] }`. Branches and archive refs are kept. Desktop IPC: `list_archived_worktrees`, `remove_archived_worktrees`.

### AI Chat voice targets

`GET /dictation/hands-free/targets` returns `[{ id, name, chatSessionId }]` for attached host-managed AI Chat sessions. Pass the opaque `id` unchanged as `sessionId` to the existing hands-free arm endpoint. The arm, status, disarm and speech payloads remain unchanged. Terminal session ids continue to work.

Native Windows agent hook state returns `unsupported`. Both hook instrumentation and native status setters reject changes without writing preferences or hook files. These routes share the desktop command cores; availability belongs to the backend machine, not the browser OS.

Agent reports: `POST /mcp` tool `agent` action `send` accepts structured `report` metadata alongside required `message`. `GET /sessions` exposes `report`, `report_at` (host Unix ms), `report_message_id`, `stage` and `stage_reason`; stage is null when unknown or not live. [Contract](../user-guide/agent-teams.md#typed-reports-and-agent-stages).

`GET /sessions` and MCP peer/session inventories also include boolean `stalled`, evaluated for local managed PTYs from report, input and output activity. A stall sends one `state_change` parent notice with `state: "stalled"`, `recovery` (`nudged_worker`, or `parent_decides` when the worker gets no nudge because it already sent a RESULT, runs Codex or has a caller that is not registered), `background_work` and `stop` (the explicit `session action=kill` command), and, with `nudged_worker`, one nudge typed into the worker's terminal; actionable and failure subscriptions include the parent notice. Recovery never stops the PTY. See [silent workers](../user-guide/agent-teams.md#silent-managed-workers).

### Waiting items and agent health

The snapshot also contains `bots`: rows with `id`, `name`, `shortcutIndex` (Orchestrator `1`, Architect `2`), `status`
(`idle`, `paused`, `working`, `waiting`, `error`), nullable `detail`, `needsYou`
and `children`. Each live worker child has `id`, `name`, `status` and
nullable `reference: { source: "story" | "plan" | "issue" | "pr" | "request", id }`.
Story attribution reads current native/external claims; other sources come from
explicit typed reports. Unknown references remain null. The count comes from
the same attention items plus PTY worker rows already lifted into Needs you.
These rows are display data, not a second attention queue.

`GET /agents/attention` mirrors IPC `boss_attention()` and returns `{ items, health, warnings, fabbrica }`. Items contain `id`, `kind` (`manual_check`, `bot`, `help`, `approval`, `outside_request`, `acp_permission`, `acp_question`, `workflow`, `trigger_error`, `run_failed`, `run_timed_out`, `lost_worker` or `delivery_blocked`), `title`, `detail`, `options: [{ id, label }]`, `project`, nullable `connectionId`, nullable `planId` and nullable `story: { id, title, status }`. Remote manual checks have owner-qualified IDs and a `connectionId`. A failed or partial read keeps that owner's last complete snapshot and adds a warning; an authoritative empty read clears it. `?local_only=true` returns only the manual checks of that machine and their warnings: connections never aggregate an item across multiple hops, and an older client never receives a `kind` that it does not know. Health entries contain `sessionId`, nullable `connectionId`, `name`, `kind` and `reason`. `boss-attention-changed` invalidates the projection after local changes and owner refreshes.

Native ACP items are read from the live manager even when no conversation panel is mounted. A bot-owned item carries `bot: {id, name}` and its title starts with `Name ›`. Optional `target` routes to the source: `{type:"acp", connectionId, sessionId, requestId}`, `{type:"workflow", runId}`, or `{type:"automation", automationId, runId, startedMs, sinceMs, lastSuccessMs}`. For an automation, `startedMs` is the saved start time of the run (null when it was never claimed) and `sinceMs` is the saved time when it failed or timed out. Clients show `sinceMs`, never their own first-read time. An item whose `target` has no time can carry its own optional `sinceMs`: for the notice of interrupted bot work (`bot:<id>:interrupted:<seq>`) it is the saved time of the notice, and it stays when an interrupted run joins the notice; for a workflow run that ended blocked, failed, expired, limited or with a lost worker (`workflow:<runId>`) it is the time when the run ended. The title is only the story title for a delivery and the workflow name for any other run; `kind` names the state: `delivery_blocked`, `run_failed`, `run_timed_out` or `lost_worker`. The item of such a run has one option, `dismiss`: send `{ "action": "dismiss_ended_run", "run_id": string }` to `POST /workflows/neutral/action` (Owner only). An item without a time keeps the first-seen time of the client. `trigger_error` means that the automation failed before its agent, bot turn or workflow was launched; `run_failed` and `run_timed_out` describe a launched run. A run in `needs_you` has no automation item: the question that it waits on is the item. Native permission prompts remain blocking native requests; queue projection does not grant permission. Workflow facts come from replay of the existing escalation ledger. Failed triggers use the latest existing automation run, its reason and its last successful completion. Retry uses ordinary Automations Run Now. A typed worker `lost` outcome is shown without starting a replacement. No second queue store is created. Telegram `needs_you` returns this same snapshot through its existing registered-agent tool boundary.

`POST /agents/attention/outside-request` mirrors IPC `answer_outside_request({ requestId, decision })`. The body is `{ "requestId": string, "decision": "accept" | "decline" }`; the reply is `{ "ok": true }`, or `502 { "error" }` when the Fabbrica control MCP refuses (for example a second answer). Items of kind `outside_request` (id `fabbrica:outside:<requestId>`) are Fabbrica outside requests in the ask state.

### Close completed run tabs

Set `close_on_finish: true` on an automation definition, or select **Close the run
tab after confirmed completion** in the Automations editor. The optional boolean
defaults to `false`. Create and update accept the same field over MCP, HTTP and
desktop IPC, and store it in `automations.json` and the immutable run snapshot.

An agent run becomes `completed` on a `done` report, on exit code 0, or 15 seconds after
its agent ended a turn without a report. An open question, background work, queued
input, unread agent mail or a live child agent keeps it open.

Only a positively confirmed `completed` run closes its recorded session through
the existing session-close path and tab countdown. Failed, unknown, timed-out,
interrupted and `needs_you` runs do not trigger this option.
The option never removes a worktree or branch and never closes sibling sessions
in an existing checkout. Worktree removal remains a separate explicit
`cleanup_worktree` action with its existing safety checks.

When the run session still parents a live managed child at completion, the close
waits: a child must be able to report its RESULT to the run. TUIC closes the run
session later, through the same session-close path, once it has no live child,
its agent is idle or completed, and its inbox has no unread peer mail (TUIC
lifecycle notices do not count). A line submitted to the run session after
completion, by a human or a coordinator, means the session was taken over: the
deferred close is cancelled and the session stays open. The pending close lives
in memory only; after a restart nothing closes the session.

### AI Chat message actions

- `GET /acp/chat/{session_id}/reactions` (`acp_message_reactions`) returns
  `{ [nativeMessageId]: ["thumbs_up" | "thumbs_down" | "heart" | "celebrate"] }`.
- `POST /acp/connections/{connection_id}/sessions/{session_id}/message-action`
  (`acp_message_action`) accepts `{ messageId, text, action }`. `text` is the source snapshot;
  `action` is `{ kind: "reaction", reaction, remove: boolean }` or `{ kind: "comment", comment }`.
  It returns `{ turnId, reactions }` after the original conversation queue accepts the prompt
  and the reaction mark is saved. It does not acknowledge model consumption. The prompt contains
  the exact native ID, a source excerpt capped at 4000 characters, the action, and an explicit
  statement that the action is conversational, not evaluation or authorization. Empty IDs/source
  text/comments are refused. A disconnected or missing attachment fails without a replacement
  conversation. If persistence fails after acceptance, the error states that acceptance occurred
  and warns against resending. Accepted marks are invalidated through the existing dual-transport
  `settings-changed` event; clients reread on reconnect.

### Plugin binary ranges

`GET /api/plugins/:plugin_id/fs/size?path=<absolute>` returns the byte count.
`GET /api/plugins/:plugin_id/fs/range?path=<absolute>&offset=<n>&length=<n>` returns exact Base64 bytes. Both require `fs:read`; length is capped at 8 MiB and past-EOF reads fail.

### Heap profiling diagnostics

`GET /diagnostics/heap` verifies profiler availability, process-start configuration and active sampling. `POST /diagnostics/heap` accepts `{"action":"activate"}`, `{"action":"deactivate"}` or `{"action":"dump","path":"/absolute/file.heap"}`. Dump responses contain `path`, `bytes`, `duration_ms`; unavailable profiling or dump errors return HTTP 400 with `error`. Shared by desktop and headless, using existing diagnostics authentication. See [the heap runbook](../backend/heap-profiling.md). `/diagnostics/memory` now qualifies `malloc_scope` and reports separate `allocator` allocated/active/resident/retained bytes when available.

## Neutral workflow actions

Use `author` to preview edits to a definition, template or existing draft. Review the routes, changes, diagnostics and warnings in `authored`. Submit the same proposal with `save_digest` set to the returned `value.digest` to save a valid draft. This does not publish or start a run. See [Draft proposals](../backend/workflows.md#draft-proposals).

Native `start` captures backend Owner provenance only for loopback/verified user
credentials, before waking execution; transport admission alone cannot bind it.
Native `answer` requires authenticated Owner or the bound Agent with captured
and current Operator. Exact retries preserve the original binding. Published
constant verification requests select installed check names; start JSON does not.

Neutral `inspect` includes `value.progress.escalations` (`sequence`, readable `reason`, optional `effect` digest, `telegram`). These records use the existing cursor SSE; HTTP and desktop read the same projection. See [workflow attention](../backend/workflows.md#durable-workflow-attention).

`POST /workflows/neutral/action?path=<project>` accepts the same `NeutralAction` as desktop IPC; the JSON body is the action itself. Local/authenticated guard, closed request fields, snake_case `{type,value}` replies, cursor-based inspection and lifecycle SSE are shared. See [neutral transport](../backend/workflows.md#neutral-workflow-transport-015).

The `catalog` reply keeps readable publications in `value.metanodes` and reports
unreadable rows in `value.unreadable_metanodes` as `{id, revision, reason}`. Each
per-publication read error is returned verbatim as its reason. Saved operations whose
Subflow target is unreadable are excluded from both activity lists. Other operation
validation failures still fail the call. A failure to list
publication references still fails the whole call; single publication reads,
starts and publication admission keep their strict refusal behavior.

For `start_delivery`, supply `verify_command` as an argv array on first installation;
without it, `delivery_verification_required` is a caller refusal and no delivery
artifacts are saved. Later runs use the installed policy; a different supplied
command is refused rather than ignored. The Owner can also supply `target_branch` on that
first installation. The Orchestrator can supply `pull_request {number, head, findings}` in a
project where it may publish, to
[correct that pull request](../backend/workflows.md#publication-of-a-bot-to-github). See [delivery setup](../backend/workflows.md#plan-and-story-delivery-workflow).

`start_delivery` also accepts `publish: false` to suppress GitHub publication for
this run only. Omitted keeps the standing behavior; true is refused. The existing
retained publication input preserves off across resume. Local target-branch
integration and the durable grant do not change. Explicit-off inspection replies
include `delivery_publication {project, enabled: false, reason}`.

`delivery_runs {story, include_policy: true}` returns
`{type: "delivery_policy", value: {project, policy, runs}}`. Only the Orchestrator
with an existing delivery grant for that registered project can use this read.
`policy` includes `project`, `bot_id`, `limit`, `allowed`, `publication_enabled`,
`publication`, `target_branch` and `commands`. It works with zero runs. Omitted or
false keeps the existing `{type: "delivery_runs", value: [...]}` response.
IPC, HTTP and MCP use this same action contract. See
[run-local intent](../backend/workflows.md#run-local-publication-intent).

`delivery_limit` accepts an optional `target_branch` from the Owner: an existing local
branch that receives each reviewed commit, or `""` to remove it. An unknown branch returns
`delivery_target_invalid`. The reply has `target_branch`, and a merged `delivery_runs` result
has `target`, only when set. A result with a pull request has `pull_request {number, url}`. Each `delivery_runs` entry has `reason`: one line that says why
a blocked run stopped, or `null`. See [local target branch](../backend/workflows.md#merge-into-a-local-target-branch).

Each run also has nullable `evidence`: exact delivered `commit`/`tree`, retained
`verification {effect, command, policy, passed, report}` and independent
`review {effect, approved, findings, criteria,
criteria_supplied, criteria_current, criteria_current_error}`. Only stopped,
linked candidate/reviewed-map records qualify. The ordered criteria are the
exact reviewer input; a backend read failure leaves
`criteria_current` null and names the error. A mismatch is false. These are
existing ledger records, not invented per-criterion results or a new test run.
IPC, HTTP and MCP return the same projection.

`delivery_publication {publish?, review_binding?, review_revision?}` lets the Orchestrator
publish deliveries, or review and merge, without a question. Only Owner can call it; both are
off by default. It returns the `delivery_limit` reply; the first `publish: true` publishes a new
revision that the Owner must allow. Refusals are `conflict`: no allowed
delivery, a local target branch, or a changed binding; an unknown binding is `not_found`. See
[publication of a bot to GitHub](../backend/workflows.md#publication-of-a-bot-to-github).

Native verification receipts include optional `diagnostics` with separate `stdout`,
`stderr`, `stdoutTruncated` and `stderrTruncated` fields. These are the original
check's bounded, redacted output, retained with its commit/tree, not a rerun.
See [check diagnostics and retention](../backend/workflows.md#native-correction-observations).

Neutral `start` and trigger binding limits may include an `effect_quotas` map from handler names (or `loop:iteration`) to unsigned counts. See [run-wide effect quotas](../backend/workflows.md#run-wide-effect-quotas). Exhaustion appears in run inspection as `status.type: "limited"`, not as an HTTP error.

For `save_script` (immutable script-source capture), see the [shared action contract](../backend/workflows.md#register-a-script-source).

Status codes of `POST /workflows/neutral/action`. The error body is always `{"error": "<text>"}`, and MCP returns the same text:

| Code | Meaning | Examples |
|------|---------|----------|
| 400 | The request is malformed | relative project path, invalid event cursor or limit, empty draft name, oversized draft, invalid story id or delivery key |
| 403 | The caller may not act on the object | run or publication of another project, approval without owner or bound Operator authority, trigger replay without owner authority |
| 404 | The named object does not exist | unknown publication, draft, preset or run id; unavailable native caller/run binding |
| 409 | The current state refuses the request | approval that is expired, stale or already answered, operator answer that differs from the exact current wait/sequence/reason, stale draft revision or operation version, changed run sequence, reused command or request identity, run already ended |
| 500 | A fault or an unclassified legacy refusal | store, decode or host failure; see the limitations below |

An `answer` or `operator_answer` for an unknown run returns 404 even when
native caller binding rejects it before a run lookup. A stale `operator_answer`
returns 409, including a moved sequence or a wait that is no longer current.
An answer with an unknown effect key still returns 500 because its error text
also describes an internal callback identity fault. Status mapping does not
change the error text returned by HTTP, IPC or MCP.

The neutral `resolve_mutation` action reconciles a stopped uncertain mutation in an
ended run. Supply `run_id`, `command_id`, `expected_sequence`, exact effect `key`
and bounded reconciliation `evidence`. It uses the existing effect
answer authority, preserves the original uncertainty and procedure, records the
operator disposition, releases that effect's resources and wakes waiting runs.
Inspect conflicts through the retained `resource_wait` event and snapshot field
(`resource`, `owner_run`, `owner_effect`). See [the effect ledger](../backend/workflows.md#neutral-asynchronous-effects-and-approvals-005).

For `resolve_mutation`, an active run, absent backend stop proof or an immutable
prior disposition returns 409; invalid evidence returns
400. A stopped observation or the installed script host's original-process proof
is required. `mutation_resolution` retains both `evidence` and `stop_proof`.

### Scheduled neutral bindings

The existing neutral action accepts trigger source `scheduled` with `kind: "schedule"`,
`resource_prefix: "schedule:<binding id>"`, `events: ["due"]`, and optional draft field
`schedule: {"cron":"0 9 * * *","timezone":"UTC","text":"Review the summary"}`.
Only scheduled bindings accept that field, and it is required for them.
The installed mapping fields are `text` (string) and `occurrence_ms` (integer).
Starts and exact local approval answers use the existing run/Answer envelopes.
See [trigger admission](../backend/workflow-trigger-admission.md#scheduled-neutral-starts).

### Provider quota registry

- `GET /provider-quotas` returns the complete cached `QuotaAccount[]` inventory: one row per proven account, with real credential sources in `aliases`. Discovery includes host-default CLI keys, saved CLI run-profile keys and configured ego connections, without quota reads. Unknown identities remain separate.
- `GET /sessions/{session_id}/quota-binding` returns the subscription key for the session, or `null`.
- `POST /provider-quotas/refresh` accepts `{ "key": { "owner": "…", "provider": "…", "credential": "…" } }` and returns the updated view. An ego named-account key also includes `"connection": "<stable account ID>"`; `provider` stays the vendor. Missing/null connection identifies a legacy credential. Preserve this field in refresh requests and cache keys, as in binding and quota events. The registry limits forced refresh to once per minute per key; an early request returns an error with the retry time.
- Each quota view includes `session_ids`, the initial client binding inventory for its key.
- Quota views include `retry_warning` (boolean), a display-only signal set from the third consecutive transient quota-read failure, even if a retained snapshot is still fresh. Skipped reads and client events do not count. Success or a newer passive quota resets it. Authentication and contract errors remain immediate; cooldowns are unchanged.
- `/events` publishes `provider-quota-changed` with the complete canonical account array as its payload (replace, do not append). Desktop clients receive the same payload through the Tauri event.
- `/events` also publishes `provider-quota-binding-changed` with `{session_id, key}` when a binding changes. A null key retracts the binding. Desktop clients receive the same event. Clients subscribe before reading initial session bindings so a late read cannot overwrite a newer event.
- Rows retain `used_this_launch` after their last session closes; live `session_ids` are separate. Membership is process memory only. Only live bound keys receive scheduled quota reads; inventory-only keys are refreshed explicitly on demand.
- `aliases` preserve each source's access state, `reason_code`, `message`, `last_attempt_ms`, `retry_at_ms`, and `fresh_until_ms`. An account's freshest usable observation does not certify every alias's login. Credits are raw provider strings and are never summed across aliases.
- Refresh accepts a real alias key from this inventory, returns that selected source's view, and never switches credentials. Unknown keys fail. Authentication, cooldown and single-flight policy apply; explicit provider cooldowns are not shortened. A retained number and its access diagnostic are independent. `credential_expired` means waiting for the owning agent to renew saved access, not a proven sign-out.
- MCP `agent action=quotas` returns the identical cached inventory; `agent action=quota_refresh key=<alias key>` uses the same refresh operation and unavailable/refusal reasons. Both are available to coordinators and bots through the existing local/authenticated transport.
- The scheduler publishes age transitions for retained accounts even when no provider read is due. A passed reset never means a full window: capacity stays unknown until observed again.
- A subscription key can include an optional `profile`. A named profile remains separate from the credential path. Owners that do not support it return `unavailable` with reason `profile not supported`; they do not use the default profile.

`open_story_count` uses the existing story action envelope and returns
`{type:"open_story_count",value:{project,backend,generation,openCount}}`. It counts
open, non-archived stories across all non-archived plans through the selected
backend project projection. It returns no story content; unavailable or changed
backends fail without native or filesystem fallback.

Neutral workflow run discovery uses the existing `POST /workflows/neutral/action?path=<project>`
with `{"action":"list_runs"}`. The `runs` reply contains newest-first project run
summaries (`id`, `publication`, `name`, `status`, `current_node`,
`waiting_on_approval`, `started_ms`, `updated_ms`). `inspect` includes a `progress`
object with retained publication, complete-replay node states, current approvals
and timestamps. Desktop IPC uses identical snake_case fields and action bodies.

### Shared worktree cleanup policy

`POST /worktrees/cleanup-keep` accepts `{ repoPath, workspaceId, kept? }` and returns a boolean. Omitting `kept` reads the lease. `true` records a shared, fingerprint-bound 24-hour Keep; `false` resets it. A write returns an error if the checkout moved or changed identity, or if a competing worktree operation holds the repository lock. Refresh after a move; retry after the competing operation finishes. Desktop uses `workspace_cleanup_keep` with the same fields.

`POST /worktrees/post-merge-cleanup` accepts `{ repoPath, workspaceId, branchName, baseBranch, steps, keepWorktree, isCrossRepository, worktreeAction?, worktreeDirty, worktreeFingerprint?, unstash }`. Step ids are `worktree`, `switch`, `pull`, `delete-local`, and `delete-remote`. It returns ordered `{ id, error, note }` entries and stops at the first failed step. A fork PR skips remote deletion. A dirty cleanup requires the confirmed fingerprint. Desktop wraps this same object in the `request` argument of `post_merge_cleanup`.

Repository structure returns `cleanup_keeps` and, when present, temporary `archive_refusals` by workspace id. Lifecycle returns the backend `cleanup_decision` (`eligible`, `reason`, `detail`). Automatic archive and archive retention are backend-clock work, not effects of these read endpoints. The existing local-branch deletion endpoint accepts optional `automatic: true` to enforce the shared Keep before mutation.

### Factory workflow credentials (private IPC only)

Workflow-owned ACP connections resolve that same run binding for each launch
through the node's `/credential` request `kind: openai-codex`, with the registered
repository and bearer. Only a successful `{token}` response becomes the child's
`OPENAI_CODEX_ACCESS_TOKEN` connection environment. No secret or environment map
is accepted in the durable start request. Denied/missing leases refuse before
connection creation; resolver refusal bodies are not returned to callers.

The neutral action `start_factory` has `{request, credential_reference, merge_grant?}`. Its
`request` is the same durable start contract as `start`; the opaque reference
is consumed only in memory and is not included in the persisted request or its
idempotency digest. A daemon with `--factory-credentials-socket PATH` requires a
live registration matching that request ID, project and repository. Desktop
`start` and repository-account credential behavior are unchanged.

An authenticated Owner may supply `merge_grant` as
`{"repository":"owner/repo","actions":["pr.merge_pr"]}` for the selected project.
No other action or wildcard is accepted. Omit it for human merge. The panel owns
this project opt-in; agents, graph inputs and prompts cannot grant it. It is
persisted in native run provenance, separate from the durable request digest and
credential reference. Replaying a keyed start must keep the original grant,
including absence; a different grant requires a new key. Restored runs retain the
grant, but still need their live credential registration. This uses the existing
standing-grant check and does not bypass the exact verified/reviewed-head merge
fence. The grant acknowledges permission, not delivery success. See
[Factory project merge grants](../backend/workflows.md#factory-project-merge-grants).

Only TUIC's private local IPC listener mounts `POST
/workflows/credentials/register`. This is a node control operation, not a
public TCP route or agent MCP tool. Registration JSON is
`{reference,bearer,request_id,project,repository,expires_at_ms}` and returns 204
on success. Expiry and revocation belong to the node's effect-time resolver;
TUIC has no separate revoke route or expiry clock. Registration rejects
replacement of a live handle and never journals bearer bytes. A terminal run
releases its registration after all effects settle. See [Factory workers](../backend/workflows.md#ci-wait-and-factory-workers)
for effect-time resolution and restart limits.

## Bot lifecycle (2.1.6 foundation)

`BotInput.harness` accepts the AI Chat launch identities `ego`, `codex` and
`claude`. The retained launch snapshot pins that identity with executable,
argv, environment and engagement text/version. ACP snapshots expose the same
`contractVersion` after reconnect; workers inherit its pinned version. A generic
adapter without advertised `session.systemPrompt` support fails before session
creation with an explicit engagement-contract error. IPC and HTTP share these
semantics.

The bot main session is backend-owned and survives view closure. The same command
functions serve both transports; IDs in paths must be URL encoded.

| Tauri command | HTTP | Body / arguments beyond `id` |
|---|---|---|
| `bot_session` | `POST /bots/{id}/session` | none; starts the process when none runs, but never a saved change of the program or the working folder: it is refused while that change has not started |
| `bot_submit` | `POST /bots/{id}/work` | `{text, steerTurnId?, idempotencyKey?}`; Steer targets the running turn after bot admission |
| `bot_fork` | `POST /bots/{id}/fork` | none; forks the main conversation in the process of the bot, or returns the fork that is open. Returns `ForkView {connectionId, sessionId, createdMs, frames, next}`. Refused for a paused bot. Prompts and Stop use the ACP session routes with these ids |
| `bot_fork_history` | `GET /bots/{id}/fork?from=N` | `from`: the last `next`, or 0 for all retained events of the fork; `null` when no fork is open |
| `bot_fork_close` | `DELETE /bots/{id}/fork` | none; closes the ACP session of the fork, or does nothing without one |
| `bot_rotate` | `POST /bots/{id}/rotate` | none; waits for an idle turn. Without a process it starts one with a new session and resumes nothing. A saved program change that is due is the rotation; it is refused while running work delays that change |
| `bot_pause` | `POST /bots/{id}/pause` | `{paused}` |
| `bot_stop_children` | `POST /bots/{id}/stop-children` | none |
| `bot_history` | `GET /bots/{id}/history[?from=N]` | optional `from`: first sequence of the page; absent returns the latest page. `problem {text, missing}` is what stops the bot now, and `sections` leaves its notice out; `missing {agent, executable, installCommand}` is set when the program is not installed |
| `bot_mark_read` | `POST /bots/{id}/read` | `{through}`: greatest displayed retained sequence |
| `bot_check_setup` | `POST /bots/{id}/check-setup` | none; looks for the program of the bot again and updates its notice. Starts nothing and keeps a pause |
| `delete_bot` | `DELETE /bots/{id}` | `{confirmed:true}`; false or absent does not delete |

Session/work/rotation/pause/stop routes use the existing ACP owner policy (local
loopback or authenticated owner). The record/delete route retains its existing
transport admission. Deletion now requires explicit confirmation and stops the
main bot and its child sessions before soft deletion.

History returns one page: `firstUnread`, `nextSeq` (one past the newest retained
entry), `from`, `earlier`, and backend-projected `sections` for the shared ACP
renderer. Each retained entry appears once on the wire, inside `sections`, except the user
message in which a program sends the carried text of a rotation back: the divider of
that section already holds this text. Section
event session IDs are display namespaces; the stored entries keep the original
binding provenance.

Paging contract. Without `from`, the page starts after the last settled or failed
turn that leaves at least 500 entries in the page, so a page never opens inside a
turn. When an unread entry lies before that start, the page starts instead at the
turn boundary at or before the first unread entry, with no size limit, so no unread
entry is skipped. With `from`, the page holds every entry from that sequence to the newest. A
client that polls sends the `from` it received, so the page grows only by appends
and the rendered cards never shift. `earlier` is the `from` value that adds the
previous page, or `null` when the page starts at the oldest entry. `firstUnread`
and the unread marker refer to the entries in the page. Measured on 2026-12-20
(story 3583-2117): a 5,000-entry history was a 5.7 MB response that took 282 ms
to build; the latest page is the bound.
Rotation carries an explicit excerpt and previous-session link atomically with
binding replacement. If recent conversation text cannot transfer after the switch, the new binding stays active and history records a `needsYou` reason. Read cursors are monotonic and cannot exceed retained history.
Paused work returns the shared typed bot error and stores its
reason in the backend attention snapshot. See [Bots](../user-guide/bots.md).

Bot history `sections` contain one continuous projection per session binding. Each section has ordered `items`: `{kind:"event", frame:<ACP stream frame>}`, `{kind:"unread"}`, or `{kind:"needsYou", reason:<text>}`. Rotation provenance remains in the section divider; unread/refusal metadata does not change reducer identity. IPC and HTTP return the same shape.

When unread events patch a tool or message already shown before the read cursor, the display marker precedes the earliest affected card; `firstUnread` still identifies the exact first unread retained event.

## Work references and request receipts (2.1.6)

A work reference contains only `{source, id}`, with source `story`, `plan`, `issue`, `pr`
or `request`. It is not a copied document: the worker reads the current source
through the existing story, issue or PR tools when it starts. There are no pinned
revisions, hashes, outside-revision decisions or local addenda. See [Hand requests](#hand-requests-216) for dispatch.

`bot_request(input)` and `POST /bots/requests` use the same backend command and
response. IPC wraps the command in `{input}`; HTTP uses it as the body:

- `{action:"create", botId, text, sourceObject}` returns an `R-n` receipt.
- `{action:"get", id:"R-n"}` reads that request, without rewriting its text.
- `{action:"state", id:"R-n", state}` updates `queued`, `working`, `needs_you`
  or `done`.

The cross-platform CLI command `tuic request R-n` sends the same read command over the local HTTP/IPC transport and reports non-success responses as errors.

The response contains `reference:{source:"request",id:"R-n"}`, `botId`, `text`,
`sourceObject` and `state`. Request rows live with their bot in `tuic.sqlite3`;
existing bot cleanup removes them when the bot's retained history expires. No
separate request retention clock or source refresh workflow is introduced.

### Model settings of a bot

`POST /bots/model-settings` mirrors IPC `bot_model_settings({ input })` and has the access rule
of the other bot lifecycle routes. The input is one of:

- `{ "action": "get", "id" }`
- `{ "action": "setModel", "id", "model" }` and `{ "action": "setEffort", "id", "effort" }` change the open session. Values come from its `configOptions`, categories `model` and `thought_level`.
- `{ "action": "setDefault", "id", "on" }` stores the current model and effort for later sessions, or removes the default.
- `{ "action": "setAuto", "id" }` stores Auto. Only a bot on ego accepts it.

Each returns `{ autoOffered, auto, isDefault, pick }`. `pick` is null when Auto is off or no
credit is known, else `{ model, left, window }`: the model that a session opened now gets, the
percent left and the window that it belongs to (`five_hour`, `weekly`, `monthly` or `other`). A
bot without an open session answers 422. Reading the credit never contacts a provider.

### Optional bot questions and Automation targets (2.1.6)

`POST /bots/questions` accepts `{ "action": "get", "id": "..." }` or
`{ "action": "answer", "id": "...", "answer": "..." }`. This mirrors IPC
`bot_question({ input })`. The camelCase ticket contains `id`, `botId`,
`sessionId`, `question`, `options` (an array of labels), nullable `answer`, `createdMs`, nullable `answeredMs`,
and `delivered`. The first answer is immutable; an identical retry uses the
same normal user-mail ID. Native MCP `agent` action `question` creates a
non-blocking ticket from its registered bot connection, not a caller-supplied
bot or session ID. Creation accepts optional `options`: at most eight nonempty labels, each at most 64 UTF-16 units with no control characters. The configured Telegram channel sends these as buttons; a reply to the question message answers a free-text ticket. Stored source/chat/message routing survives restart. Telegram answers use the existing private-chat allowlist and normal answer command, not the current Telegram agent owner. Repeats send a new alert and clear old buttons. Replies to an older notice still answer the question; late replies receive an already-closed notice. Non-binary text on a yes/no question is ordinary user mail with the question quoted; it also settles the question. Bot answers are acknowledged only after the common durable mail journal commits them, including while that bot is offline.
The existing MCP `agent` `question` action also accepts `id` and `answer` instead of `question` to settle the bound bot's own ticket after a chat reply. It returns `{ ticket, settled }`, sends no mail, and returns `settled: false` without changing an already answered ticket. A delivery permission ticket refuses this call: only the Owner's Allow or an answer from the user closes it.

`GET /agents/attention` adds `question_ticket` items with
`target: { type: "question", ticket }` and a `resolved` list of recent delivered
tickets. A ticket for a refused bot `start_delivery` also has
`delivery: { project, revision, planId, story }`, and its item carries the same
project, plan and story. Its answer never changes the permission. ACP questions and permissions remain native requests.

The existing Automation API adds `targets` and a `bot_id` filter on `list`.
Definitions add `target`: `{ type: "agent" }` (also the absent-field default),
`{ type: "bot", id }`, or `{ type: "workflow", publication, inputs, subject }`.
`publication` is `{ project, id, revision }`. Run history carries nullable
`target_binding` for the exact native turn or run.

`POST /agent/webhook/bot:<id>` submits the body to the saved Bot runtime.
`POST /agent/webhook/automation:<id>` starts an enabled saved Automation target,
including a Workflow target, with its saved prompt and structured inputs.
Ordinary peer addresses retain the existing webhook-mail behavior.

### Agent launch service

`POST /sessions/agent` uses the same PTY launch service as managed agent launches.
Each adapter supplies an internal origin, not a JSON parameter. HTTP retains its
owner guard, session cap (HTTP 429), request validation and `{session_id}` response.
Phone launches do not enroll in managed trust-dialog handling or peer/inbox
registration, and do not create a spawn task. See [Shared PTY launch service](../backend/agent-session-management.md#shared-pty-launch-service)
for argv, event and task behavior.

### Reference handoffs (2.1.6)

Agent spawn (MCP `agent spawn`, HTTP `POST /sessions/agent`)
and neutral workflow start accept optional `work_item: {source, id}` and
`engagement_note`. Sources are `story`, `plan`, `issue`, `pr`, and `request`.
The note requires a reference and is capped at 4,000 Unicode characters.
Agent spawn refuses missing or malformed request references before launch effects.
For a direct user task, supply `prompt` and omit `work_item`; bot-launched children
still receive Worker standing directives.

The launch brief contains the reference, the engagement-contract content version,
and a separately headed, JSON-quoted **Engagement note (not the source item)**.
TUIC does not fetch, copy, summarize or pin the source document in that brief.
The worker is instructed to read the current source item itself before starting
and to re-read it when needed; there is no stale-worker or revision protocol.
MCP spawn may omit `prompt` when a reference is supplied; free-text launches
remain available. Workflow start retains these fields in its existing run request
and adds the brief at PTY worker and mediated-model launch boundaries.

### Bot notes folder suggestion

`GET /bots/notes-folder?botType=<orchestrator|architect>` (`suggest_bot_notes_folder({botType})`
over IPC) returns a JSON string: `<config_dir>/bots/<role>` on the serving host. It
creates nothing; the bot form uses it only to prefill an empty new-bot field.

### Bot executable check

Bot create, update and trigger resume look for the bot's executable without running
it. A missing executable does not refuse the save: it is recorded as the bot's launch
refusal, so its sidebar `status` is `error`. An executable that is found clears the
refusal. A bot with a live process is not checked, because the process keeps its
executable. The form uses `POST /agents/detect-all` for the same lookup.

### Bot workspace projection

`GET /bots/{id}/workspace` (`bot_workspace` over IPC) returns the same object on
both transports: `bot`, `crew`, `triggerHealth`, `context`, `contextPercent`, `status`, `workflowRuns`, `gates`.
`contextPercent` is the integer percentage of used context (rounded down), or
null when context is unavailable or its size is zero. `context` keeps the exact
token count. `status` uses the bot sidebar state (`idle`, `working`, `waiting`,
`paused`, or `error`).
Crew rows contain `id`, `name`, `state`, nullable `intent` and `workItem`, and
`lost`. Workflow rows contain `id`, `title`, `status`; they use the ledger's
initiating session, not a title or prompt match. Gate rows contain `runId`,
`checkId`, `script`, `exitCode`, `durationMs` and originate only from retained
`native.verification.run` receipts. Reading the workspace never runs a check.
Bot definitions also accept optional `boundary` (default empty) as engagement
text, preserved by CRUD and injected into the main bot's next launch.

### Orchestrator repository coverage (2.1.6)

The unique Orchestrator covers all registered repositories.

Workers receive source references and the standing engagement contract, not
rewritten story bodies. The existing conversation workspace projects native gate
receipts and lost crew members; Needs-you history retains escalations. These are
source-owned outcomes, not claims inferred from bot prose.

### Hand requests (2.1.6)

`POST /bots/hand` and IPC `bot_hand({input})` share a tagged `input` body:

- `{action:"targets",path}` returns `{id,label,kind,disabled,disabledReason}[]`.
  `disabledReason` is a string for an unavailable target and `null` otherwise. Target ids are
  `bot:<id>` or `agent:<saved-profile>`. Bots precede profiles, sorted by name.
- `{action:"hand",path,target,work_item?,branch?,engagement_note?}` returns the
  existing Request shape, including on dispatch failure. At least one source is
  required; with `work_item`, `branch` is only receipt-placement metadata.
- `{action:"receipts",path}` returns the latest request per branch, keyed by branch.
- `{action:"trail",receipt}` returns `{receipts,pendingQuestions,firstPendingQuestion}`.
  `receipts` holds the selected receipt when it has an attempt, otherwise it is
  empty. Explicit replacements keep separate receipts and trails; evidence is not
  merged. `firstPendingQuestion` is nullable
  and otherwise identifies the attempt/question as `<attempt>:<question>`.
  The bot workspace's `pendingHands` exposes every unfinished owned hand, with
  its reason, including older hands and earlier conversations.
- `{action:"record_answer",receipt,attempt,question,answerer,text,routed_to_user}`
  records an answer already given through the native question channel. It returns
  the Request and refuses a different second answer. `answerer` identifies the
  Orchestrator or user; `routed_to_user` records approval routing. It neither
  supplies native input nor grants authority.
Direct-agent `sourceObject.attempt` contains `id`, `workerSession` and `questions`. A question contains `id`, `asker`, `text`, `askedMs`, `sourceRef`
and nullable `answer` with `answerer`, `text`, `answeredMs`, `routedToUser`.
Old ledger fields are ignored when loading a receipt; there is no migration.
Request states remain `queued`, `working`, `needs_you`, `done`. Use the existing
request state command to close a hand. A read-only projection derives each
hand's state from its dispatch and live worker evidence; receipt reads write no
state or history. Normal report mail wakes the bot without a separate reminder.
The receipt's bot is the owner. `sourceObject.launch` identifies a pending launch
for either target type; while that launch is active, the receipt is queued without
an error. Terminal agent outcomes are saved when the worker exits. Questions,
answers and terminal outcomes survive a restart, but report mail is in memory.


Paths resolve through the existing Git/workspace owning-project helpers. A branch
handoff uses the new request as its work reference; other sources keep the original
reference. The original source and optional note remain in `sourceObject`, with
dispatch session/turn or task identity, or an `error`. Direct agent receipts use
the existing Orchestrator owner. Dispatch source updates atomically in the
existing request table; failed dispatch adds the existing Needs-you history event.
An unknown profile creates no receipt. A branch hand runs in the selected worktree. Completed receipts stay `done` across later turns. If TUIC restarts without a saved completion, the receipt becomes `needs_you`, not `done`.

### Referenced workflow delegation

The existing neutral workflow `start` request accepts `work_item: {source, id}`
with `source: "story" | "plan"` for Orchestrator delegation, alongside the normal
publication, request id, inputs, subject and limits. It uses the same IPC/MCP/HTTP
workflow action and durable run, with no separate delegation endpoint.
Crew shows the 20 most recent workflow runs. An unreadable run does not hide attention items from other runs. TUIC logs the run ID for missing crew or gate details.

Bot workspace `workflowRuns` entries include `workItem` (the reference or null)
and `implementers: [{id, name, status}]` from native worker effect attempts; `id`
is the attempt digest, not a live session id. See [criterion coverage](../backend/workflows.md#delegating-a-story-or-plan-from-the-orchestrator)
for the integration request's required analyst partition on referenced runs.

## Custom mods

The local custom-mod inventory, approved source and review diff use `GET /custom-mods`, `GET /custom-mods/source`, and `GET /custom-mods/review`; enable state uses `PUT /custom-mods/enabled`. The `custom-mods-changed` SSE wake carries `{reload: string | null}`. Approval is native desktop IPC only.

### Terminal and Progress attention (#3741-b1cf)

The shared `boss_attention` / `GET /agents/attention` projection includes `terminal_question` and `progress_question` kinds. A terminal target is `{type:"terminal", sessionId, entryId, sinceMs, parented}`; `entryId` is null for a native terminal dialog. An ACP-authored Progress target is `{type:"progress", entryId, sinceMs}`. Progress entry ids open the existing journal and reply path. A zero `sinceMs` means the client shows its first observation time. No answer or permission API changes.

`GET /api/push/vapid-key` also returns `enabled: boolean` beside `publicKey`. Phone restoration registers an existing subscription only when this server preference is enabled; it does not turn a disabled preference on.
