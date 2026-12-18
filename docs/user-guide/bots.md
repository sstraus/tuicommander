# Bots: Orchestrator and Architect

Bots are available in 2.1.6: configure them from **Bots** in the Command Palette,
then open their global conversation tabs. The existing [AI Chat guide](ai-chat.md)
describes the separate plain chat; Bots do not replace or migrate it.

## Two engagement contracts

A bot is a long-lived agent session with an identity, not a new kind of worker.
There are two bot types, with at most one active record of each:

| Bot | Responsibility | Engagement boundaries |
|-----|----------------|----------------------------------|
| **Orchestrator** | Coordinate work across registered repositories, react to changes in direction and receive worker outcomes | Hand work to ordinary agents or per-story/per-plan workflow runs; retain coordination and judgment |
| **Architect** | Discuss design with you, maintain notes, stories and plans, and perform configuration micro-operations | Read all repositories, never edit repository code, and talk only to you and the Orchestrator |

Reviewer, release, triage and CI work remain ordinary agent jobs, not additional
bot types. Bot types define what a session reads, may do, whom it talks to and
what wakes it. Workers remain generic.

These engagement contracts are launch instructions, **not enforced tool restrictions**.
Role and limits live in the engagement contracts; there is no separate per-bot tool-enforcement step.

## Architect and existing AI Chat

Open **Architect** from the Command Palette to open the configured Architect in
an ordinary, splittable bot conversation tab. If none exists, the shared bot form
opens with **Architect** selected. Complete the executable and notes folder
(on desktop, **Browse…** picks the folder; the path stays editable). A new bot
suggests a `bots/<role>` folder inside the TUIC config directory on the host
(macOS `~/Library/Application Support/com.tuic.commander/bots/<role>`, Linux
`~/.config/com.tuic.commander/bots/<role>`, Windows
`%APPDATA%\com.tuic.commander\bots\<role>`); a path you enter is not
replaced, and existing bots keep their folder. Then choose **Create and open**. The **Bots** entry also lists the Architect.
There is one Architect across projects: use its conversation and optional
**Boundary in words** to identify the project or source work item being discussed.

AI Chat stays a separate plain chat for questions unrelated to projects. Its
model selection, settings, history, panel and existing entry points are unchanged:
Cmd+Alt+A, voice, mobile Chat, Explain and Fix still target AI Chat. There is no
conversation migration or history transfer to the Architect.

Sidebar position 2 opens the Architect tab; the AI Chat entry points still open AI Chat.

Architect notes belong in a configured notes folder. The Architect may amend a
work item and notify the Orchestrator by normal mail without interrupting its
turn. Workers read the current source; changes need no revision/addendum ceremony.

## Work by reference

The hand-off contract is `{source, id}` for a story, plan, issue,
pull request or request record. An optional engagement note is marked separately;
it does not rewrite the work item or repeat the standing directives. TUIC injects
a versioned engagement contract at launch.

Issues do not need promotion to stories unless they need acceptance criteria,
a split or dependencies. Workers read the current source when they start; there
is no snapshot, revision decision or stale-worker protocol.

## Delegation and capacity

The Orchestrator can delegate a story or plan to a workflow run. This does not
introduce agent leads, nested teams or mail chains. When splitting work, the
analyst must cite each acceptance criterion by index and verbatim text;
integration must account for each criterion exactly once.

TUIC does not add a capacity scheduler. Capacity remains with Fabbrica slots,
the build scheduler and the user's load hold. A crashed worker has a typed
**lost** outcome; there is no automatic worker resume.

## Shared surfaces

- A bot conversation opens in the existing Session Chat / ACP transcript view.
- **Needs you** is one backend queue with bot attribution, shared by desktop,
  phone and Telegram. It includes questions, workflow escalations, trigger errors
  and lost workers.
- A bot can ask an optional, non-blocking question and receive the answer by
  mail. Desktop and phone can both answer. This does not intercept outward
  actions or add grant/deny enforcement.
- Automations own trigger configuration for agent, bot and workflow targets.
- **Hand to** and the CLI hand-off return a durable request receipt.

Receipt controls and hand-off notifications use the selected language catalog.
Request IDs, backend state values and provider error messages stay unchanged.

Bot-record and lifecycle commands are documented in the HTTP and Tauri API
references. Open conversations from the Bots menu, a bot row or its sidebar shortcut.
Signed remote Automation webhooks are opt-in; see
[Remote Automation deliveries](#remote-automation-deliveries-216).
Engagement contracts and optional questions add no per-action grants.

## Session lifecycle

Open **Bots** from the Command Palette and select a configured bot. Its main ACP
session belongs to the backend, not to the dialog: closing the dialog does not
stop work. Startup resumes the persisted binding with its saved workspace,
executable, environment, arguments, model and engagement-contract snapshot; connection maintenance checks bindings every 30 seconds. A bound session without a usable connection shows an error, not **Idle**. Only
the ego ACP harness is supported by this lifecycle. Bot creation remains available
through the shared **New bot** / **Edit** form.

The bot menu offers **Pause triggers / Resume triggers**, **Stop all child
sessions**, **Rotate session**, and **Delete bot**. Delete requires a separate
confirmation, stops children and the main connection, and retains history for 30
days. Deletion also works after the connection is gone and closes the conversation on desktop and mobile. Stop children does not stop or delete the main bot. Paused bots reject new
work, including automatic rotation. A refusal creates a bot-attributed Needs-you
item with its reason. A new bot starts paused: its conversation shows **Resume bot**
instead of an enabled Send. Resuming also lets its enabled triggers start work.

Rotation waits for an idle turn and carries at most 24,000 UTF-8 bytes of recent
user/bot conversation text, not tool output or the entire transcript. A dated
**New session · memory carried** divider contains the exact carried excerpt and
a link to the previous binding. TUIC reads retained bot events, never reopens or
rewrites the old harness transcript. If closing the old session or sending the
carried excerpt fails after the switch, the bot stays on the new session and adds
a Needs-you entry. Both sides of the binding replacement stay
readable. **Since you left** marks the first unread retained event; reaching the
bottom acknowledges displayed history when the view closes or changes bots.

History persistence/stream failures stop the connection and retain a Needs-you reason rather than silently accepting more work.

Lifecycle admission applies to ordinary inbox wakes as well as direct work: a paused bot records a Needs-you refusal without starting a turn. Stop and confirmed Delete include contracted descendants whose intermediate parent has already exited. Delete drains committed journal events before retaining the tombstone. The unread marker stays inside a single binding projection, so tool completion patches and streamed messages still fold across it.

## Engagement-contract launches

The backend now ships versioned Orchestrator and Architect instruction contracts,
with per-machine file overrides. New bound bot sessions and their workers pin the
selected content version; editing an override does not change a running session.
Workers receive standing directives, not the bot role. See
[engagement contracts](../backend/engagement-contracts.md) for override paths,
required headings and launch integration. The lifecycle above hosts these launches; contracts do not enforce tool grants.

## Work references and request receipts (2.1.6)

A work reference contains only `{source, id}`, with source `story`, `plan`, `issue`, `pr`
or `request`. It is not a copied document: the worker reads the current source
through the existing story, issue or PR tools when it starts. There are no pinned
revisions, hashes, outside-revision decisions or local addenda. Worker launch
uses the same reference contract described under [Reference handoffs](#reference-handoffs-216).

`bot_request(input)` and `POST /bots/requests` use the same backend command and
response. IPC wraps the command in `{input}`; HTTP uses it as the body:

- `{action:"create", botId, text, sourceObject}` returns an `R-n` receipt.
- `{action:"get", id:"R-n"}` reads that request, without rewriting its text.
- `{action:"state", id:"R-n", state}` updates `queued`, `working`, `needs_you`
  or `done`.

The response contains `reference:{source:"request",id:"R-n"}`, `botId`, `text`,
`sourceObject` and `state`. Request rows live with their bot in `tuic.sqlite3`;
existing bot cleanup removes them when the bot's retained history expires. No
separate request retention clock or source refresh workflow is introduced.

## Needs you

The shared Needs-you snapshot reads native conversation questions from the backend,
even with the conversation panel closed. Bot questions show the bot name and keep
the conversation and request IDs so the desktop and phone open the same question.
Native permission prompts keep their normal blocking answer flow.

The sidebar renders this same backend queue. It does not append requests from
the open conversation panel or a separate workflow list. Native answer controls,
trigger Retry and optional-question replies are available below their source row.
The row keeps the backend-provided bot-name prefix; answered question text stays
available below the queue.

Workflow questions and failures come from the workflow ledger. Trigger failures
show the stored reason and last success. Retry uses the existing Automations
Run Now action. A lost worker is reported as lost; this view does not resume it.
The Telegram tool's `needs_you` action returns the same backend snapshot.

## Automations

Use **Automations** in the bot menu to open the existing panel filtered to that
bot. The target picker supports an Agent run configuration, a Bot, or a published
Workflow. Bot and Workflow targets use an existing workspace. Workflow targets
use the selected publication revision and JSON inputs; publish a new revision
and select it to change the workflow. The existing precheck, schedule, overlap,
duration, history and Retry controls still apply.

A Bot run owns its exact ACP turn; a Workflow run owns its exact workflow run.
Completion and cancellation never refer to a replacement turn on the same bot.
`POST /agent/webhook/bot:<id>` submits the body to that bot.
`POST /agent/webhook/automation:<id>` runs the saved Automation target, including
a Workflow target, with its saved prompt and inputs. It does not replace inputs
from the webhook body. Saved Automation Workflow starts and cancellation use
the same Owner backend provenance as existing local workflow triggers. Existing
peer-addressed webhooks still send normal mail.

## Optional questions

A bot can call the native `agent` tool with `action: "question"` and `question`.
Its registered MCP connection supplies the bot identity and current session.
The call returns a ticket immediately; it does not pause work or authorize an
action. Desktop and phone use the same answer command. The first answer is
saved and sent as normal user mail. A delivery retry uses the same mail ID; a
different second answer is refused. Native ACP questions and permissions keep
their existing answer flow.

Needs you keeps undelivered tickets and shows the most recent 20 delivered
answers. Answered tickets expire after 30 days; retained bot deletion removes
the remaining tickets.

The ordinary registered agent role includes `question` and its text field.
The handler still requires a registered Bot identity with a current session;
an ordinary peer that is not a Bot cannot create a ticket.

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

### Remote Automation deliveries (2.1.6)

An Automation targeting a Bot can opt into signed, replay-protected HTTPS
webhooks through the shared Automations API. Payloads append to the saved task
as escaped untrusted data, not instructions. This opens no listener and is off
per definition until enabled. See [the sender protocol](automations.md#remote-https-webhooks-216).

## Sidebar attention controls

The pinned **Needs you** block uses the backend queue shared with mobile. Native
permissions and questions are answered with their own controls, failed triggers
use Automations **Retry**, and non-blocking question tickets send a normal-mail
answer. The sidebar does not append another list from whichever conversations
or workflow panels happen to be open.
Answered question history is in the scrollable part of the sidebar under
**Answered questions**. This disclosure starts closed; open it to read replies
without keeping old answers in the pinned queue.

The section order is **Needs you → Bots → Agents → Delivered**. A bot has one
line for its monochrome glyph, name, status and Needs-you count. Only working
or errored bots show a second detail line. Worker rows are folded behind a count
unless that bot is selected in the Bots view; selection is shared with the existing
Bots selector. Hold the sidebar number-shortcut modifiers to reveal `1` for the
Orchestrator and `2` for the Architect; pressing either opens that conversation
tab. Visible branches start at `3`. Clicking a bot row opens the same conversation
tab and selects that bot, revealing its workers. See [sidebar shortcuts](sidebar.md#switch-branches-by-number).
The Bots block stays visible when no bot exists and shows **Set up a bot**, which
opens the bot form. The phone session list shows the same row.

Workers retain their bot attribution even after an intermediate parent exits.
Each assigned worker shows the source glyph and identifier of its current story
claim (native or external), or its explicit `report.work_item: {source,id}` for
issue, pull-request and request work. Unknown work stays labelled **No work item**,
never guessed from an intent or a prompt.

## Global conversation tab

The **New bot** action in the Bots menu and **Edit** in a bot's information panel
use the same form: name, type, harness, ACP executable, repository scope, notes
folder, boundary in words and trigger pause state. The executable is `ego`, which uses the
ego executable from AI Chat settings, or an absolute path. Harness offers only `ego`. A started bot keeps the
executable, notes folder and boundary of its first launch: saving records a change
but does not apply it to the running bot, and the form and information panel say so.
Individual triggers remain in **Automations**.
**Create and open** opens a pinned, cross-repository conversation tab. For an
existing bot, select it in the Bots menu and choose **Open conversation**. Like other
panel tabs, it can be placed beside a terminal: use the terminal tab's **Split
Right** or **Split Down**, then drag the bot tab into the empty pane. Selecting
another repository does not close it or change its bot.

A refresh keeps your draft, focus and existing transcript cards in place. If a refresh fails, the last workspace stays visible with an error. Hidden tabs stop polling for workspace and history changes.

The header shows crew count, trigger health and reported context usage. The info
button opens a read-only summary, with **Edit** opening the shared form. Boundary
text is added to the main bot's engagement instructions on its next launch; it is
not a tool restriction and does not change an already running launch snapshot.

**Crew** lists contracted child sessions with state, intent and their current
source-owned work item. A retained session with no live process and no completion
is marked **lost**. Workflow runs are attributed using the initiating session
retained by TUIC, including previous bot bindings and its crew. Crew shows the 20 most recent runs. If one run is unreadable, other requests remain visible. Check the log for the affected run ID if crew or gate details are missing.

TUIC's native workflow verification receipts appear as separate **TUIC gate
result** cards containing the executed argv, exit code and duration. They are
read from the workflow ledger, never inferred from bot prose or a tool message.
The cards do not run checks or introduce another gate engine.

## Mobile Bots group

On the phone, **Sessions → Bots** shows each bot's glyph, current status and
child count. Tap a bot to open its existing conversation in **Chat**, with the
same transcript, header, crew and information view as desktop. This does not
start another generic AI Chat session or another bot connection. Open **Automations** from the bot menu to see definitions for this bot. **Back to AI
Chat** leaves the bot view and returns to normal Chat without browser navigation.

**Needs you** labels bot-owned entries with their requesting bot's name. A
non-blocking question uses the shared normal-mail reply controls and shows its
resolved answer. Native ACP permissions stay distinct and answer the original
request on its source connection with phone provenance; the Bots group adds no
approval or action-enforcement policy.

### Orchestrator repository-set cutover (2.1.6)

One Orchestrator coordinates all registered repositories. To move a repository
set from a registered coordinator to the bot, first stop that coordinator or
unregister its coordinator role, then call `bot_cutover({id,repositories})` or
`POST /bots/{id}/cutover`. Overlapping coordinators are refused in both directions;
a coordinator with no repository scope overlaps every set. An empty set releases
the claim. The claim does not limit the bot's cross-repository coverage.

Workers receive source references and the standing engagement contract, not
rewritten story bodies. The conversation workspace shows native gate receipts
and lost workers; Needs-you history retains escalations. Build and worker
capacity remain with their existing owners.

### Hand to (2.1.6)

Right-click a branch, PR badge, failing CI chip, story or issue row and choose
**Hand to**, then a named bot or saved agent profile. Existing left-click actions
are unchanged. Bots come before agent profiles; names are alphabetical within
each group. Open **Branch options** or use the command palette for the active branch. Unavailable targets show the reason next to their name, for example a paused bot or a repository outside its coverage.

A hand validates the target before creating a durable request and dispatching.
An unknown agent profile creates no receipt or Needs-you entry. Branch hands keep
the worktree directory as the agent working directory and infer an omitted branch
from that directory, while receipts remain grouped under the owning project. The toast's **Open** button
opens the exact receipt in a tab named for the bot. The chip on the source worktree shows the request ID and state. A completed receipt stays complete across later turns. Failed dispatches keep their receipt and error in Needs you. TUIC does not
store an agent worker's result: when TUIC restarts before it sees the worker finish,
the receipt moves to Needs you with that reason. Direct agent
receipts belong to the Orchestrator; create that bot before using agent targets.

`tuic hand <bot-name|agent-profile> --story <id>` also accepts `--issue`, `--pr`
or `--branch`, plus optional `--repo <path>` and `--note <text>`, and prints the
request JSON. Use `bot:<id>` or `agent:<profile>` to disambiguate names. Notes are
marked engagement context, never a copy of the referenced source item.

### Workflow overload relief

The Orchestrator can hand a story or plan to the existing workflow start action
with `work_item: {source: "story" | "plan", id}` and an ordinary request identity.
Open **Crew** in its conversation to see each run's state and its implementer
attempts for the 20 most recent runs; those states come from the workflow ledger,
not summary mail. An unreadable run remains listed with no implementers and does
not hide the rest of the workspace.

The analyst must assign every acceptance criterion exactly once, citing its
story id, one-based index and verbatim text. The full partition goes to each
worker integration request. Integration checks the current story source (or all
unarchived stories of the plan), and refuses a missing or duplicated criterion,
a paraphrase, or an unassigned worker before merging. Read a plan with the native
story tool's plan read action; the work item reference is not a copied brief.

### Recovering a history recorder failure

A recorder error retries the retained event before stopping the bot. If recording still fails or the stream has a gap, inspect the retained history, then pause and resume triggers to acknowledge the gap and retry the bot without deleting its identity or history. Resuming triggers in **Edit** also acknowledges the gap. Other edits do not clear it. Resuming does not reconstruct missing events.

Background recovery does not launch paused, unsupported or history-faulted bots. Failed automatic resumes wait five minutes before retrying; editing the definition permits an earlier retry. Explicit user actions are not delayed by that background retry window.

Workers read a request reference with `tuic request R-12`; this is a CLI command backed by the existing request API, not an MCP tool named `bot_request`.
