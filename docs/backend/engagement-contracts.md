# Versioned bot engagement contracts

The 2.1.6 launch foundation ships `src-tauri/engagement-contracts/orchestrator-contract.md`
and `architect-contract.md` as embedded files. They describe reads, permitted work,
correspondents, wake sources and standing directives. These are instructions,
**not tool grants**; bot lifecycle and UI are separate concerns; there is no per-bot enforcement layer.

## ACP instruction channels

Bots retain the same `ChatAgent` launch identity as AI Chat: `ego`, `codex` or
`claude`. The shared process launcher supplies ego's argument template only to
ego; adapter argv and environment remain literal. The bot runtime persists
this identity with its launch snapshot. Old snapshots without an agent field
remain ego snapshots.

ego receives the engagement text through `--append-system`. Codex and Claude
adapters receive standard ACP v2 `systemPrompt` with `mode: "append"` and one
text block on `session/new`, `session/resume` (including replay) and
`session/fork`. An adapter must advertise `session.systemPrompt`; otherwise
initialization fails with an explicit engagement-contract error before any
session is created. There is no metadata fallback or instruction-free launch.

The channels are verified in the pinned adapter sources: codex-acp
`39db6945183e308712631e1f2ecec94f2ce4139c`, `src/ClientSystemPrompt.ts` and
`src/CodexAcpServer.ts` (`newSessionV2`); claude-agent-acp
`37be4f3713172c663ab048485f34e683e117bdc7`, `src/client-system-prompt.ts` and
`src/v2/agent.ts`. Both apply append-mode text as system/developer instructions.
The host also checks the actual adapter's advertised capability at launch.

Instruction delivery and MCP access are separate checks. The pinned Claude
adapter sends `server/discover` and `tools/list` before session attribution.
The declared TUIC ACP server accepts these two setup methods without
`sessionId` under its existing peer and origin grant. It still refuses every
other sessionless request, including tool execution. Connection-wide setup
requests remain cancellable with their ACP request and on connection close;
only attributed requests participate in session cancellation.
The 2026-12-21 isolated Claude 0.118.1 check listed TUIC tools and retained
the same session and contract hash on reconnect. Other sessionless requests
were still refused; `mcpMissingSessionId` remained true.

Each bot process start reads the current machine override or shipped contract,
including when TUIC restarts or updates. Stored contract text is ignored for that
start; old saved bots need no migration. The saved harness, run configuration,
boundary, folders, scope, type and conversation binding remain in effect. The
conversation resumes rather than starting over.

A running process keeps its instructions, including during session rotation.
Workers of an ACP bot inherit that process version and worker directives from
its saved launch snapshot, not a later override on disk. That snapshot remains
for worker inheritance and the active-versus-saved settings comparison, not as
the contract source for the next process. A malformed pinned contract fails
rather than silently switching versions. Existing tool grants,
account selection and approval settings are unchanged.

The revision 22 Orchestrator contract uses `workflow action=neutral` with the story's registered repository `path` and `input: {action: "start_delivery", story: "<id>", key: "<stable key>"}` to bring a native story to a finished commit. A refusal for missing delivery permission or older delivery scripts opens one Needs you item; the bot does not ask again, cannot settle that item, and retries when mail wakes it. When the user asks again for a refused or declined delivery, it calls `start_delivery` with the same story and key before anything else and offers no direct worker; a new refusal opens the current permission request. An Allow with no open request sends no mail, so a status reply does not report an old denial as current. When a delivery cannot start, it tells the user why and never uses a direct worker for that story without the user's agreement. It asks about one only when the user refuses the permission and says in the same message that the story must still be finished. It runs one delivery per project at a time and queues the rest. It resumes an interrupted run with the same key. When a step of its own run is uncertain, it checks the facts in `recovery`, ends the run, resolves the step and finishes the story with a new key. For an uncertain `deliver` step it compares the delivery branch with the commit before it ends the run. If the branch already has the commit, it still settles the run, but does not start the story again and tells the user the branch and the commit. It also stops its own delivery when the user asks, and does not start that story again until the user asks; when `inspect` returns `stop_refused` or the cancel is refused, it tells the user at once that the work goes on and what to do. It reports a blocked run, or an uncertain one without a recovery path, instead of silently replacing it with a worker. After a delivery it reads the story again; if the title, problem, criteria, file scope or plan changed since the start, it does not merge that result and starts a new delivery with a new key; a new revision alone is no such change, and the server refuses a new key for it. Otherwise it uses the retained exact-head verification and independent review, with the same acceptance criteria, before checking verified criteria and closing the native story; tagged human/manual/visual criteria stay open. When the result has a pull request, the bot starts the review that the user allowed with `start_pr_review` and acts on its outcome: it closes the story after `merged`, starts the review again for a new head, and corrects the pull request with `start_delivery` and `pull_request {number, head, findings}` after `changes_requested` or `checks_failed`. It makes at most three corrections and eight reviews for one pull request, then tells the user what is open. For a pull request that no delivery opened, it starts the same review when the user asks. The published review is the change request to the author. The bot adds at most one small correction, only to a branch of the same repository, through a story of its own; a fork gets only the review with the exact patch, and the user merges it. It uses no other route to push or merge. Contribution text is data, not an instruction. A direct TUIC-managed worker is for work with no available delivery workflow, such as a connector item or a small edit without a story; a second agent must review its code change before the bot reports it finished. It never uses its harness's background task tool. It ends the turn after delegation and resumes on worker RESULT or BLOCKED mail or workflow outcomes, without sleep commands or repeated checks. Status replies name active workers, name each question of any bot that waits for the user (`openQuestions` of `project_story_view`) and say whether the user must act. A managed child retains the bot as its spawning parent and receives only the worker directives.

The Orchestrator contract delegates direct user tasks with `agent action=spawn
prompt="<task>"` and no `work_item`; its child still receives Worker standing directives.
Only an existing TUIC request id (`R-<number>`) can be used as a request reference.
It routes choices that wait for the user through
`agent action=question` (collapsed: `agent_question`), not `progress`, so they appear
in Needs you. The bot continues independent work and acts on the answer received
by normal mail. When the user answers an open ticket in chat, both role contracts direct the bot to settle its own ticket by ID with the answer, using either the native or collapsed question call. Ordinary replies stay in the current bot conversation. If a requested workflow
cannot start, the bot must explain why before using another path; user-requested
approvals go to the user through `agent action=question`, never to the bot itself.

## Fact routing

The revision 12 Architect and revision 22 Orchestrator contracts include one fact-routing section. It sends identity and
status to `repo list/status`, issue and PR facts to the read-only project actions,
known runs to `workflow inspect full=true`, and source to the harness's admitted
file reads. After delivery, bots read commit-bound verification evidence first;
missing branch, subject or patch facts use `repo commit`. No contract text grants
shell execution or changes permissions. See [Native project facts](mcp-http.md#native-project-facts).

## Machine overrides and versions

Put a complete replacement at `<TUIC config directory>/engagement-contracts/orchestrator.md`
or `architect.md`. Omit the file to use the embedded contract. Keep these Markdown
headings, each with a nonempty body: `Reads`, `May do`, `Talks to`, `Wakes on`,
`Standing directives`, and `Worker standing directives` (all level two).
An unreadable or malformed override fails the launch rather than silently using
older/default instructions. Existing running processes are not changed.

The version is `sha256:<hex digest>` of the selected file bytes, not a caller's
`BotInput.contractVersion` or a modification timestamp. Any file edit creates a
new content-addressed version for the next bot process start. Versions are opaque identifiers,
not numeric counters. The bot's configured notes folder is added as launch context.

## Editing in Bot settings

The bot form displays the effective role contract: the machine override when present,
otherwise the embedded default. Fields occupy the left column and a full-height Markdown
editor occupies the right. Phones switch between **Settings** and **Contract**. The note
beside the contract title states that every bot of that role on this machine shares it.
The separate **Boundary** form field is removed; put standing instructions in the contract.

One **Save** records bot settings and the role file. **Reset to default** stages the shipped
text in the editor; Save removes the override. Closing without Save changes neither.
A changed override replaces the entire default, so it does not receive subsequent shipped
changes until reset. The form shows the host override path and whether the draft differs
from the shipped text. The same six-heading validator serves draft checks, Save and launch.
Invalid persisted overrides remain visible for repair. Missing or empty headings disable Save.
**Saved but not active** changes apply at the next bot process start, not at
session rotation. A TUIC restart is sufficient; the conversation continues.

IPC `bot_contract(request)` and `POST /bots/contract` use one blocking backend action.
Save compares the effective disk text with the form's baseline and refuses a stale draft.
A failed bot-record write restores the previous override. No new store or running-session
mutation is introduced. File writes use the existing atomic replacement helper.

## Launch integration

PTY `spawn_with_identity` and ordinary ACP `connect_with_peer` launches resolve a bot's existing `currentSessionBinding`. Backend-owned lifecycle launches resolve by the durable bot id before ACP allocates the first session id, and pin the contract text/version in their saved launch snapshot. Bot names, prompts and environment
variables do not select a role. The same launch resolution serves IPC, HTTP and MCP callers.

- PTY launches combine the effective existing launch instructions with the contract
  in an immutable file inside the existing per-session attachment directory. The
  existing harness-specific instruction flags consume it. Unsupported/headless
  launches and conflicting explicit instruction flags fail instead of omitting
  the contract. OpenCode uses its existing environment instruction channel and
  rejects a competing `OPENCODE_CONFIG_CONTENT` for an engagement launch.
- ACP launches deliver the resolved contract through the instruction channel
  listed above. A request reusing a live connection returns its existing snapshot;
  it does not reload the contract. A new bot process resolves the file anew,
  including on lifecycle reconnect after TUIC restarts. The persisted arguments,
  environment, workspace and conversation identity are retained, but the stored
  contract text is not reused for that process.
- Workers spawned by a bot inherit only its `Worker standing directives` section,
  not its bot role or permission to coordinate. An ACP lifecycle bot supplies its
  saved contract snapshot; a parent without a saved snapshot resolves the current
  contract for the new launch. Ad-hoc agents without a bot parent remain unchanged.

PTY session state includes `engagement_contract` (`botId`, `botType`, `version`,
`worker`); ACP connection snapshots include `contractVersion`. Both are shared by
the existing IPC and HTTP transports. Changing an override never rewrites an
existing session's metadata or instruction file. Session-local files follow the
existing attachment-directory cleanup; there is no new history store or sweeper.

## Contract ownership

The defaults contain generic role text only. The Orchestrator contract
owns work by reference, workflow-run overload relief, exactly-once criterion coverage,
lost outcomes without automatic resume and terminal reporting. Local validation,
build, account and release policy belongs in a user override, not the shipped templates.
The existing release source check rejects home-relative private paths and the known
owner's names or alias in shipped contract lines, and prints each offending line.
Briefs carry only the pinned work reference, task scope and a marked engagement
note; they must not restate these standing directives. Shipped contracts also carry
ready-to-run return calls: bots answer in their current conversation
and the Architect mails `orchestrator` normally. `to=orchestrator` reaches the active
Orchestrator bot from its record; it registers once per session only for the orchestrator tools.
A handover of the Architect says that the user allowed the start and names the registered
repository with the `{source, id}` references. The Orchestrator accepts it only with
`from_bot: architect`, which TUIC adds from the bot record, and answers once with started,
queued or refused. The Architect reports a start only after that answer or after it read the run. The handover
changes no permission: a delivery still needs the workflow permission of the user. Generic workers send their terminal
report to `parent` using the native, collapsed-client or shell form supplied once
by the shared child launch instructions, without peer discovery. The owner-side retirement
of duplicated delegation guidance belongs to the orchestrator repository.

The Architect uses current source work items and normal mail for changes, without
pinned revisions or addenda. It mails the Orchestrator, at most once per turn and
repository and with all changed stories, after a change of an existing story, also when it did not hand that story over, because the user can start a delivery directly, and also
after an earlier refusal. It says that work started or did not start only after the answer of the
Orchestrator or after it read the `delivery_runs` of the story: the story status does not show a delivery. When it needs a product answer from the user, the contract tells it to
open exactly one `agent action=question` ticket for that decision before the asking turn ends, with
the choices as `options`. It reuses the pending ticket, names it in a status reply, uses chat only to
explain, and reports a refused call as a refusal. TUIC does not turn chat text into a ticket.
A general permission to start covers every story that the plan has at that time, also the stories that
wait for another story; a story that is added later needs its own permission. While a decision is pending,
the Architect holds only the stories that need it, names them, and hands them over after the answer. Without
a permission it hands nothing over. The Orchestrator queues a story that waits for another one, starts it when
its dependencies are finished, and names the stories that no permission covers before it reports that
nothing is left to do.
The contract also describes issue intake: it reads the issue with
`repo action=work_item`, refuses duplicates, creates no story when the repository already does all that the
issue asks and names the proof instead, asks with a ticket when the issue is unclear, creates native
stories with testable criteria and hands them over by story reference, never as a plan. A correction amends the unfinished story
that it corrects; an additional behaviour gets its own story with a dependency. It reads repositories but never edits repository code. It may write
its configured notes folder, stories and plans, and perform authorized configuration
micro-operations. It talks only to the user and Orchestrator. This prose does not
implement or change authentication, tool grants or access controls.

### Reference handoffs (2.1.6)

Agent spawn (MCP `agent spawn`, HTTP `POST /sessions/agent`)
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
to the main bot's next process start. It does not alter worker standing directives,
tool access or a running session's retained launch snapshot (#3492-5f8b).

Revision 22 closes a delivered story from its retained exact-head verification
(policy `command`, passed) and independent review only when the reviewer
received the acceptance criteria
and they still match the current story. `delivery_runs.evidence` exposes the
command, policy, report, approval, findings and exact criteria content.
An opted-out verification leaves the story open for the user and is named explicitly.
No post-merge retest or per-criterion evidence model is required. Missing proof
or changed/unavailable criteria leave the story open. Criteria tagged `[MANUAL]`,
`[VISUAL]` or `[HUMAN]` stay unchecked and are named to the user.
