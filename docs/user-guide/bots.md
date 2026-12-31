# Bots: Orchestrator and Architect

Bots are available in 2.1.6: configure them from **Bots** in the Command Palette,
then open their global conversation tabs. The existing [AI Chat guide](ai-chat.md)
describes the separate plain chat; Bots do not replace or migrate it.

## Message receipts

A submitted message appears immediately in the latest conversation section with
its delivery state. History refreshes do not disable the message box or stop
browser dictation. A session rotation does not duplicate a local receipt or
prevent the matching acceptance from settling it. Accepted messages remain
visible while another message waits for acceptance.

If **Stop** fails, the conversation shows the returned error.

## ACP agents

The **Harness** control offers **ego**, **Codex (ACP v2)** (`codex-acp`),
**Claude (ACP v2)** (`claude-agent-acp`), **agy (ACP v1)** (`agy`) and
**Grok (ACP v1)** (`grok`). TUIC translates ACP v1 only for agy and Grok into
the shared ACP client; it does not add a separate bot path. Install the program or
adapter and sign in with its supported CLI before starting the bot. TUIC uses
the existing account; the bot form does not log in or copy credentials.

Each adapter is an npm package. These versions were tested with TUIC on 2026-12-28:

| Harness | Command | Package | Tested version |
|---|---|---|---|
| **Codex (ACP)** | `codex-acp` | `@agentclientprotocol/codex-acp` | 2.16.1 |
| **Claude (ACP)** | `claude-agent-acp` | `@agentclientprotocol/claude-agent-acp` | 0.118.1 |

For example, `npm install -g @agentclientprotocol/codex-acp@2.16.1` installs the Codex adapter.

Bot connections keep the established tool-server names: `tuicommander`, or
`tuicommander_bot` for Codex. In **Auto (reviewed)**, ego uses the host rule for
proven native calls. Claude and Codex retain their normal permission path because
the host cannot prove that a same-named user or project server was replaced by
its session entry. Other modes keep their permission questions.
If you wrote the `tuicommander` server in the Codex configuration by hand with a `url`,
Codex cannot start as a bot; remove the entry and let TUIC install its own.

Selecting an adapter looks up its executable. The form shows the result below
**ACP executable**: the path that was found, or a notice that it is missing.
The check only looks for the file on the host; it does not run or install
anything. You can save a bot whose executable is missing. Its sidebar row and its
phone row then show the reason, also while the bot is paused. Its header says
**Cannot start**, and one card in the conversation replaces the message box: it
gives the install command for Codex and Claude, with **Copy command**,
**Try again** and **Bot settings**. After the installation, select **Try again**;
it looks for the program and does not resume a paused bot.
When you resume triggers, TUIC makes the same check. At launch, Bots and AI Chat use
the same executable discovery for command names, including the configured ego
command. You can enter an absolute path if the adapter is not on PATH or in a
known install location. A missing adapter produces the card described above.
The value `ego` uses the ego executable from AI Chat settings; when that setting
is empty, launch uses the ego detected on this host. The selected agent, executable, literal arguments, environment and
engagement contract are retained in the bot's active-process launch snapshot.
Saved edits do not replace the active launch. The next bot process start reads
the current contract and resumes the same conversation; after a change of the
[working folder](#working-folder) it opens a new session instead. Only a saved
[program change](#change-the-program-of-a-bot) starts that process by itself.

For Grok, the form shows: **Grok may be set to approve every action. Then it does
not ask, and you cannot refuse an action in TUICommander.** agy and Grok use their
own permission settings; the bot form does not offer a Permissions list for them.

Every bot must receive its engagement contract. ego receives it through its
system-instruction argument. Codex and Claude receive it through ACP v2
`systemPrompt` in append mode; agy and Grok use their supported native append
channels. TUIC refuses a bot launch without a supported contract channel. It
never substitutes an ordinary user message or starts the bot without its contract.

### Change the program of a bot

Select another **Harness** in **Edit** and save. The bot moves to the new program by itself:
at once when it is idle, otherwise when its running turn ends. A TUIC restart is not
necessary. The form and, until the change, the bot's information panel show: **When the current
turn ends, the bot starts a new session with the new program.** The panel also lists the changed
settings when others than those of the program wait. An answer that the bot still waits for, a paused turn and an ego
subagent that still works also delay the change. A bot whose triggers are paused changes when
you resume it.

The change is a [session rotation](#session-lifecycle) into the new program. The bot keeps
its identity, history, notes, unanswered question tickets, children and deliveries. The new
session receives the same carried text as a rotation, below the same dated divider, and the
engagement contract and TUIC tools of every bot start. If the last turn did not reach its
normal end, the carried text says so and tells the program not to start or repeat that work,
but to tell you and wait for your answer. Queued messages, and mail from workers
that arrives during the change, go to the new session. TUIC never resumes a session with a
program that did not create it: if you change back later, the bot starts another new session.
The new program starts with its own default model. Other settings that were saved but not
active apply too, because the change starts a new bot process. If you quit TUIC during the
change, the saved program starts with the next TUIC. A manual rotation applies a waiting change;
while work of the old program still delays the change, the rotation is refused.

If the new program cannot start, for example because its adapter is missing or not signed in,
or if it stops, refuses the carried text or does not accept it within 60 seconds, not counting
the time that a [question of the program](#working-folder) waits for you, the bot goes
back to the previous program and its session by itself. **Harness** shows the
previous program again, and the bot names the program that did not start, the reason and the
program that continues, for example **Codex did not start: it is not signed in. Sign in to
Codex, then select it again. The bot continues with Claude.** The app log keeps the raw error.
When the previous program completes a turn, the bot row returns to its true state. The notice
stays in **Needs you** until you save the bot, pause and resume it, or
restart TUIC. The change is complete when the new program accepts the carried text. A program
that accepts it and fails later, during that turn, stays selected, and the conversation shows
the error.

### Project facts without shell commands

Both bots use native repository identity and status, open issue and pull request
reads, published review evidence and local commit facts. Each read names a
registered project path. Source files use the harness's file tools. A known run
uses native workflow inspection with `full=true`; after delivery the bot reads
commit-bound verification evidence before it considers another code execution.
These routes do not change permissions or authorize shell execution. See
[Native project facts](../backend/mcp-http.md#native-project-facts) for inputs and
bounded-list behavior.

### MCP discovery

A live bot can use TUIC's story, workflow and voice tools through the stdio bridge
as well as through MCP over ACP. Story calls must name a registered repository.
The project's delivery permissions still decide what the bot may publish or merge.
Voice calls work only for the conversation selected as the voice target. A stopped
or deleted bot cannot keep these rights through an old bridge connection.

The pinned Claude adapter discovers its TUIC tools before it can attribute
requests to a session. TUIC accepts `server/discover` and `tools/list` without
`sessionId` only on the declared `tuicommander` ACP server. Both use the same
host-issued peer and origin grant as the bot's other requests. Every other
request without a session, including `tools/call`, remains refused.

An isolated check on 2026-12-21 with `claude-agent-acp` 0.118.1 listed TUIC
tools and reconnected with the same session and engagement version.

## Working folder

Set **Working folder** when you create or edit a bot. **Browse…** selects a folder
on the desktop; you can also enter its absolute path. Leave it empty for a new bot:
**Default: a folder of its own.** TUIC creates `bot-workspaces/<bot-id>` under its
config directory. Each new bot gets a distinct folder. A folder you choose must
already exist and be absolute. An empty edit, relative path or missing chosen folder
is refused with a message that names **Working folder**.

Existing bots keep their saved folder. A bot from version 2.1.6 keeps the folder of
its last start; if it never started, it keeps the previous home-folder default.
Deleting a bot does not delete its working folder or its files.
No bot tool can change this setting. A program running as you, including the bot's
shell, can change it through TUIC on this computer; the change applies at the bot's
next start.

The bot session starts in that folder, not the global AI Chat workspace. Its only
additional folder is **Notes folder**, and only when notes are outside the working
folder. TUIC creates an external notes folder before launch. For ego, TUIC grants
read-write access with `--allow-dir <canonical notes folder>:rw` on that bot’s ACP
process; other agents receive it through `additionalDirectories` only if they
advertise support. Without that capability, the bot starts
without the extra folder. TUIC does not ask for or grant wider access. If the
program cannot read or write outside its working folder, it cannot read or update
those external notes; saving the notes path does not grant access. Put the notes
inside the working folder to keep them within that session's existing scope.
No registered repository is added to session authority merely because the
bot coordinates it. The working folder does not restrict which registered
repositories the bot can delegate work to.

Saving a change uses the existing pending-settings notice. The running session
keeps its launch folders. The next connection launch, including a resume after
the connection ends, applies saved edits. Rotating a session on the same live connection keeps
that connection’s launch folders; it does not apply pending settings.

A session belongs to the folder it was created in, so TUIC never resumes it in another
one, with any program. The first process start after a folder change is a
[session rotation](#session-lifecycle): the bot opens a new session in the new folder,
with the same carried text and dated divider, and keeps its identity, history, notes and
unanswered question tickets. If that start fails, the next one tries again. If you select
the earlier folder before a new session opens, the bot resumes its earlier session.

A program can ask you a question before it accepts the carried text; ego asks whether it can
trust a folder that is new to it. The question is in **Needs you**, and the start waits for
your answer without a limit. The other bots start meanwhile. **Pause triggers**, **Delete bot**
and a quit of TUIC end the wait and withdraw the question; after **Resume triggers** the bot
starts again and the program asks again. When you save another program in **Harness** during
the question, TUIC withdraws the question without an answer and starts the saved program. A
folder that you save during the question waits for the next start.

At launch, the bot receives the names and absolute paths of the registered local
repositories; repositories on remote connections are not listed. The text says that the list
is from that launch and tells the bot to read the current list before it refuses a repository
as not registered. A bot story call
must supply an explicit repository `path`; a call without it returns the registered
repository list instead of using the working folder.

## Two engagement contracts

A bot is a long-lived agent session with an identity, not a new kind of worker.
There are two bot types, with at most one active record of each:

| Bot | Responsibility | Engagement boundaries |
|-----|----------------|----------------------------------|
| **Orchestrator** | Coordinate work autonomously across registered repositories, react to direction changes and receive worker outcomes | Decide reversible choices; consult any suitable agent; delegate work to ordinary agents or per-story/per-plan workflow runs |
| **Architect** | Discuss design with you, maintain notes, stories and plans, and perform configuration micro-operations | Read all repositories, never edit repository code, and talk only to you and the Orchestrator |

Reviewer, release, triage and CI work remain ordinary agent jobs, not additional
bot types. Bot types define what a session reads, may do, whom it talks to and
what wakes it. Workers remain generic.

The Orchestrator first consults the Architect or any suitable agent, running or
newly started, to resolve an open point, then decides and continues. It opens a
user ticket only for security confirmations, irreversible or destructive actions,
publication, spending, product direction or a step you reserved. If you answer a
ticket with “ask the Architect” or another agent, it consults that agent and
continues without a second question. It names its adviser and its decision;
advice is never recorded as your answer. User approval steps remain yours.

When you ask for the state of a project, the Orchestrator also names each question of any
bot that waits for you in **Needs you**, for example one of the Architect. It opens no
second question for it.

It runs one story delivery per project at a time and queues the rest. Ask it to stop a
delivery that it started, and it cancels that run. If a restart interrupted its delivery,
it checks what happened, closes the interrupted run and finishes the same story in a new
run. It cannot stop a run that you or another agent started. It reports a
blocked delivery instead of silently using a worker. After a delivery it reads the
story again: if you changed it in the meantime, it delivers the new version instead of
merging the old result. Otherwise it checks the commit and closes the story; `[MANUAL]` criteria remain yours.
A delivery that is blocked, fails, expires or reaches a limit also stays in **Needs you** until the story is started again, is done, or you dismiss it.

Give the Architect an issue URL to turn it into native stories with testable criteria.
It names an existing story instead of creating a duplicate, asks you when the issue is
unclear and, when you allow the work to start, hands the story references over to the Orchestrator.
The Orchestrator starts or queues the work and answers; only then, or after it read the delivery
itself, does the Architect tell you that it started. Permissions that a delivery needs are still yours to give.
Your permission to start covers the whole plan as it is at that time. A story that waits for another
story starts by itself when that one is finished. An unanswered question holds only the stories that need
the answer; the Architect names them, and they start after you answer. A story that is added to the plan
later needs a new permission: the bots name it, so you can allow it. A correction changes the
unfinished story, and the Architect tells the Orchestrator, also when you started that delivery yourself; an additional request gets its own story.

When the Architect needs a product decision from you, it opens one question in **Needs you**
on desktop and phone, with the choices as answer buttons, and explains the decision in chat.
Answer in either place. Existing bots receive this instruction at the next bot process
start; a contract override keeps its own text.

These engagement contracts are launch instructions, **not enforced tool restrictions**.
Role and limits live in the engagement contracts; there is no separate per-bot tool-enforcement step.

The shipped contracts contain generic role text only. Put your own worker
policy in **Worker standing directives** through the editor below; TUIC does not add
a maintainer's local build, account or release rules.

## Edit the engagement contract

Open a bot's **Edit** form. On desktop, bot settings are on the left and the full-height
**Engagement contract** editor is on the right. On a phone, choose **Settings** or
**Contract**. The editor shows the saved machine override, or the shipped default if no
override exists. There is no separate Boundary field.

The contract is **shared by every bot of that role on this machine**, not just the bot
whose form you opened. The note beside the title and the displayed host file path identify
that scope. Keep all six required level-two headings and give each a non-empty body.
The **Required headings** outline marks valid sections with a check and marks missing or empty headings in red. Click an existing heading, or focus it with Tab and press Enter, to reveal it in the editor and place the caret on its heading line. Missing headings are not links. Save stays disabled until every required section has a non-empty body.

Changing **Type** for a new bot asks you to discard an unsaved contract draft.
Choose **Cancel** to keep both the current Type and draft.

Choose **Save** (or **Create and open** for a new bot) to record the fields and contract.
**Reset to default** puts the shipped text in the editor; Save then removes the machine
override. Closing the form without saving does not write or reset anything. The status
shows whether the draft differs from the shipped default. Overrides replace the whole
contract and do not receive later shipped changes until reset. If another form saved the
role contract in the meantime, reopen the form rather than overwrite its newer text.

A running bot process and its session rotations keep their contract.
**Saved but not active** changes apply at the next bot process start, including
after a TUIC restart or update. That start reads the current machine override or
shipped contract and resumes the existing conversation, or carries it into a new session
after a change of the [working folder](#working-folder). Existing workers do not
change. Old saved bots need no migration.

After a restart, **Needs you** shows the latest interrupted request for each active
bot. A bot can have ended its turn while a worker still owes a report. Retained
open obligations for direct workers with no live session also produce a notice.
Normal Quit saves the same notice after closing workers, while their names and
report obligations are still in memory. This also covers workers with no saved
terminal layout; it does not restart them.
A workflow run that the bot started and that stopped with an unknown result also
appears, with its run, step and reason, when the bot's turn had already ended. It
joins the interruption notice of the same bot while that is unread, and stays
until the run is settled. It resumes nothing. When you are away, the phone and
Telegram also report the run.
The interruption notice also appears when only the program of the bot (ego, Codex or
Claude) ends during a turn. TUICommander starts the program again and resumes the conversation, but it
does not send the request again.
If that turn recorded a command without an end, the same notice adds: **A command it
started may still be running.** The next session receives the same warning in its
carried context. This is a warning, not confirmation that the command is alive or
that TUICommander stopped it. The rule is the same for every program and OS.
If ego refuses a new message because the old session cannot continue, TUICommander
can send that message to a new session. Only after the new session accepts it does
the old session say: **ego could not continue this session. TUICommander started a
new one and sent your message there.** Other refusals keep their own text. The raw
program error remains in retained history.
A settled bot turn is not called interrupted. Each named worker is shown as **not running when TUIC started, result unknown**; this does not mean
that its work failed. Opening the conversation marks the notice as read and
refreshes **Needs you**. After a stop of TUICommander, the notice also closes by itself when the bot takes up each story
delivery that the interrupted turn had started: the delivery goes on, or the bot starts a
new one for the same story. This does not cover another part of the same request, and a
delivery that then stops reports its own end. A notice about other work, with a named worker, or about an
ended program of the bot stays until you read the conversation. The same interruption does not produce another notice on the next restart. Paused or
deleted bots and turns with a cancellation receipt produce no new notice. A notice
does not block sending a message, prompt the bot or resume any work. A notice
error is logged and does not prevent the bot from starting. Request previews omit
mail wakes and rotation context, and long previews are truncated.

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
There is one Architect across projects: use its conversation to identify the project
or source work item being discussed.

AI Chat stays a separate plain chat for questions unrelated to projects. Its
model selection, settings, history, panel and existing entry points are unchanged:
Cmd+Alt+A, voice, mobile Chat, Explain and Fix still target AI Chat. There is no
conversation migration or history transfer to the Architect.

Sidebar position 2 opens the Architect tab; the AI Chat entry points still open AI Chat.

Architect notes belong in a configured notes folder. The Architect may amend a
work item and notify the Orchestrator by normal mail without interrupting its
turn. Workers read the current source; changes need no revision/addendum ceremony.

The Orchestrator bot receives `to=orchestrator` mail without a registration, also after a
restart or a rotation, and also when the Architect works in another folder. Mail that
arrives before the bot runs waits in its inbox. A paused or deleted Orchestrator does not
receive this mail: the sender gets an error. If you registered your own coordinator for a
project, it keeps the address there. This includes a coordinator in a saved tab that does
not run: the mail waits in its inbox. Close that tab to give the address to the bot.

Other agents reach a connected bot by its name too, whatever program it runs. When two
agents have the same name, the sender gets an error with both addresses.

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
  phone and Telegram. It includes questions, workflow escalations, trigger errors,
  failed, timed-out or waiting automation runs, blocked story deliveries, and lost workers.
- A bot can ask an optional, non-blocking question and receive the answer by
  mail. Desktop and phone can both answer. This does not intercept outward
  actions or add grant/deny enforcement.
  When Telegram is configured and you are away, an optional question with answer
  labels has one button per label. Reply to its Telegram message for a free-text
  answer. Progress yes/no questions have Yes and No buttons. Each question keeps
  its own answer route after restart; repeats send a new alert and clear the older buttons. Replying to an older notice still answers the question; a late reply says that it is already closed. Answering elsewhere removes the buttons.
  Native permission prompts, outside requests, secrets and UI confirmations do
  not gain Telegram answer buttons. Desktop and phone keep the existing reply
  composer for bot tickets; no new option-button component is added.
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
executable, environment, arguments and model, but reads the current engagement
contract at each bot process start. The conversation identity is retained, except after
a change of the program or the [working folder](#working-folder), which opens a new session;
connection maintenance checks bindings every 30 seconds. A bound session without a usable connection shows an error, not **Idle**.
While TUIC resumes the bot after an app start, or moves it to another program, nothing has failed:
the row shows **Idle**, as at the first start, and a message that you send waits for the session.
A resume that fails shows the error with its reason. All
the supported ACP agents use this same lifecycle. Bot creation remains available
through the shared **New bot** / **Edit** form.

The bot menu offers **Pause triggers / Resume triggers**, **Stop all child
sessions**, **Rotate session**, [**Fork conversation**](#fork-the-conversation-of-a-bot), and **Delete bot**. Delete requires a separate
confirmation, stops children and the main connection, and retains history for 30
days. Deletion also works after the connection is gone and closes the conversation on desktop and mobile. Stop children does not stop or delete the main bot. Paused bots reject new
work, including automatic rotation. A refusal creates a bot-attributed Needs-you
item with its reason. A new bot starts paused: its conversation shows **Resume bot**
instead of an enabled Send. Resuming also lets its enabled triggers start work.

The message box uses the same control and send port as AI Chat, on desktop and
phone. When idle, Enter and **Send** submit immediately. During a running turn,
Enter and the main button (named **Queue** during the turn) keep the message in **Queued inputs** until
the bot's turn ends, even when another bot is selected, without stopping work,
including automation-started work. Delivery stays with the bot that owns the
message. Each queued row has **Cancel** and, when supported, **Steer**. History refreshes,
session rotation and reconnect retain queued payloads with the bot's delivery
receipts. While the page is visible, the view checks the selected bot and other
bots with queued inputs every two seconds; delivery can wait for the next check.
The same check updates the paused notice and **Resume bot** when another client pauses or resumes the bot.
Returning to the page refreshes it after a network interruption.
Closing the conversation hands its queued messages to the bot backend
with their original delivery keys, without stopping the running turn. Those rows
are no longer locally cancellable after the view closes. A refused handoff,
for example from a paused bot, shows a notice with the message text. An app restart does not retain input that has
not reached the backend.

On desktop, the box is one line: the field, then **Park draft**, **Steer**, **Stop** and
**Send** as icons. **Steer** and **Stop** show only while the bot works. On the phone, a dot
on the plus button shows that the bot works. Tap the plus button for **Stop**, which is the
first entry, **Park draft** and **Steer**.

**Steer** is a separate command while the bot works. It stops the displayed turn
and sends the replacement through bot admission. Steering a queued row consumes
that row, so it cannot also send at the next idle moment. A paused bot refuses
Steer before any turn is stopped. Agent questions keep their own answer controls.
Sending shows a waiting receipt at once; acceptance replaces it with the native
message, without a duplicate. A refused submission stays visible with its reason.
The conversation shows the bot's working state on desktop and in the phone app.

**Rotate session** also works when the bot has no process, for example because its program
refuses to resume the session: TUIC then starts the program with a new session and does not
resume the old one.

If ego cuts a turn and does not know its result, for example because the provider failed
during the answer, it refuses every later message of that session. The bot then moves to a
new session by itself. The carried text names the request that was cut, tells the bot to read
its unread mail first, and tells it not to repeat the work but to ask you. A message that you
sent and ego refused never ran, so the new session receives it once, as its next task. When
it can be a retry of the request that was cut, it stays part of the carried text. If ego
refused two or more messages of one turn, or if TUIC stops before it could send the message,
the bot does not get them as tasks: **Needs you** names them as an interrupted request. The bot does this
once: if ego also cuts the first own turn of the new session, the bot stays there until you
use **Rotate session**. **Needs you** then says so, and the notice goes away after the rotation.

When a turn that TUIC started for new mail fails, for example because the provider is down,
TUIC tries again after 1, 2, 4, 8 and 15 minutes, until the bot has read the mail. A completed
turn of the bot ends the pause at once. This applies to every program. When all six attempts
failed, **Needs you** says so until the bot completes a turn: send it a message when its program
works again.

Rotation waits for an idle turn and carries at most 24,000 UTF-8 bytes of recent
user/bot conversation text, not tool output or the entire transcript. It also
carries the IDs and text of the bot’s unanswered question tickets. When a command
of an earlier request still runs in the background and the old program reported it,
the carried text names that request, or the command when you had not asked for it. A request
that was cut keeps its interruption notice in the carried text. After **Rotate session** or a program change the
bot tells you and waits for your answer. After the automatic rotation of a full session
it does not wait, but is told to check the effect before it starts that work again. A dated
**New session · memory carried** divider contains the exact carried excerpt and
a link to the previous binding. The page shows that excerpt only there. A later rotation
carries the conversation again, not the earlier excerpt, and keeps a notice about unfinished
work that only the earlier excerpt had. TUIC reads retained bot events, never reopens or
rewrites the old harness transcript. If closing the old session or sending the
carried excerpt fails after the switch, the bot stays on the new session and adds
a Needs-you entry. Both sides of the binding replacement stay
readable. **Since you left** marks the first unread retained event; reaching the
bottom acknowledges displayed history when the view closes or changes bots.

History persistence/stream failures stop the connection and retain a Needs-you reason rather than silently accepting more work.

Lifecycle admission applies to ordinary inbox wakes as well as direct work: a paused bot records a Needs-you refusal without starting a turn. Stop and confirmed Delete include contracted descendants whose intermediate parent has already exited. Delete drains committed journal events before retaining the tombstone. The unread marker stays inside a single binding projection, so tool completion patches and streamed messages still fold across it.

### Fork the conversation of a bot

**Fork conversation** in the bot menu opens a second conversation that starts with everything
the bot knows now. Use it for a side question or a check: nothing that you write there enters
the main conversation or its history, and both can work at the same time. Two tabs appear above
the messages, on desktop and phone: **Main conversation** and **Fork**.

The fork answers only you. Triggers, mail, wakes and the reports of workers always go to the main
conversation, and TUIC refuses the inbox actions of the `agent` tool in the fork. The fork has the
permissions of the bot, so it can still change files or start workers when you ask for it.
The fork starts with the model and the
effort of the main conversation; **Session settings** is for the main conversation only.
A worker that the fork starts reports to the main conversation. A permission request or a question
of the fork appears in the **Fork** tab and, with the name of the bot, in **Needs you**.

A bot has one fork at a time. The **×** on its tab closes it. The fork also ends when the program
of the bot stops, for example when you quit TUICommander, delete the bot or change its program; a
program change waits until the fork has finished its turn. While the main conversation works, the
fork starts from the last completed turn. A program that cannot fork from an earlier message then
refuses: wait for the end of the turn. A paused bot refuses the fork and its messages.
Each message that still waits in the queue of a fork when it ends appears in a **Queued bot message
not delivered** notice with its text.

This works with ego, Codex and Claude when the program offers ACP `session/fork`, as in AI Chat.
The menu shows **Fork conversation** only for a bot whose running program offers it.

## Compact the conversation of a bot

The free context of the open session is below the message field, at the left (for example,
**38% free**). On the phone it is in the **+** menu. Click it to see the used tokens and
**Compact context**, the same box as in AI Chat.

**Compact context** makes a summary of the conversation, so that it needs less context. The bot
keeps the same session and its history stays visible; a line in the conversation tells when the
compaction ends, and also when it starts if the program reports the start. ego reports only the
end, which can take a minute. Wait for the end of a running turn before you compact.

It works with every program that offers a compaction. ego has its own request for it. For Codex,
Claude and other programs that announce a `/compact` command, TUIC sends that command, so
`/compact` appears as a message in the conversation. The button is absent when the program offers
neither, and while the bot is paused.

## Model and reasoning of a running bot

The model and the reasoning effort of the open session are below the message field, at the
right. On the phone they are in the **+** menu. Click them to open **Session settings**, the
same window as in AI Chat. It lists what the program of the bot offers and stays open until
**Done**. As in AI Chat, the two lists wait while a turn runs. Permissions are not in this window.

A change is for the open session, and the next prompt uses it. After a session rotation or a
restart the bot returns to the model and the effort that it had before.

**Set as default** keeps the choice:

| | Open session | After a rotation | After a restart |
|---|---|---|---|
| Switch off | The choice | What the bot had before | What the bot had before |
| Switch on | The choice | The choice | The choice |

Each program of a bot has its own default. The default wins over the model of the bot's launch
settings. When you choose another model later, the switch goes off and the default stays
stored: it returns with the next session, until you switch the new choice on. If the program no
longer offers the stored model, the bot starts with the model of the program and the switch is off.

**Auto (most credit)** is the first entry of the list for a bot on ego, which can use several
accounts. Codex and Claude have one account for each bot, so they do not have it. Auto is always
a default.

- It selects a model only when the bot opens a new session, never during one. A restart
  continues the session, so it keeps the model.
- It compares the credit of the accounts. For each provider it reads the account that ego uses,
  the one with the lowest number. The credit of an account is what is left in its tightest
  window: five hours, week or month.
- It then uses the model that this bot used last with that account, or else the first one of the
  list.
- If no credit is known, the bot keeps its model and the window says so. An account without a
  known value is never selected. TUIC does not know the credit of accounts with an API key, of
  xAI, and of accounts that were not used since the app started.
- A model that you select while Auto is on is for the open session only. Auto returns with the
  next one. A change of the effort stays with Auto.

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

The Agents summary and Needs you header show the same number of rows in the
sidebar list. A grouped PR row counts once. Unread report totals stay in the Inbox,
not in the desktop or phone Needs you header.

The shared Needs-you snapshot reads native conversation questions from the backend,
even with the conversation panel closed. Bot questions show the bot name and keep
the conversation and request IDs so the desktop and phone open the same question.
Native permission prompts keep their normal blocking answer flow.
The conversation of the bot also shows the open permission or question at its end, with the same
buttons. It opens at a waiting request and follows a new one only while you are at the end and have no
text in the field that you use. On the phone, the conversation shows the request while the **Needs you**
list is closed. An answer in any of these places settles the same request.

The sidebar renders this same backend queue. It does not append requests from
the open conversation panel or a separate workflow list. Native answer controls,
trigger Retry and optional-question replies are available below their source row.
The row keeps the backend-provided bot-name prefix; answered question text stays
available below the queue. When you answer in bot chat, the bot settles its own ticket by ID; TUIC does not infer which ticket your text answers. The saved answer remains in history, and settlement sends no reply mail.

Workflow questions and failures come from the workflow ledger. Trigger and run failures
show the stored reason, failure time and last success. Retry uses the existing Automations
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
action. Text in chat alone does not create a ticket. Desktop and phone use the same answer command. The first answer is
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
remain available: delegate a direct user task with `agent action=spawn prompt="<task>"`
and omit `work_item`. The child still receives Worker standing directives.
A `request` reference must exist (`R-<number>`); missing or malformed requests
are refused before spawn effects. Workflow start retains these fields in its existing run request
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

## Permissions

**Permissions** in the bot form decides what a bot on ego, Codex or Claude does without asking
you. The four choices are the same for the three programs:

| Choice | What the bot does | ego | Codex | Claude |
|---|---|---|---|---|
| **Ask** | Asks before it changes a file or runs a command | `default` | `read-only` | `default` |
| **Auto-edit** | Changes files in the project and asks before it does more | `accept-edits` | `workspace-write` | `acceptEdits` |
| **Auto (reviewed)** | Uses native TUICommander tools without asking; other actions stay reviewed | `auto` | `agent` | `auto` |
| **Full access** | Changes files and runs commands without asking | `yolo` | `agent-full-access` | `bypassPermissions` |

The programs are not identical. With **Auto-edit**, for example, Codex runs commands in the
project without asking, and ego asks. **Auto (reviewed)** on ego needs a reviewer model in the
ego settings.

In **Auto (reviewed)**, a bot uses TUICommander's own tools without a permission
question, including terminal tools and saved credentials. Connected-service tools still ask,
even inside `call_tool` or a mixed `batch`. Permission changes and approval answers still
ask. If the program does not identify the session's configured server and effective tool
with certainty, the request also asks. Other modes and ordinary chat sessions do not use
this rule. Saving another mode changes the next permission decision, including on an
already running session. Existing refusals and confirmation dialogs still apply.

A new bot starts from **Auto-edit**. A bot from an earlier version keeps the permission that it
has: TUIC reads it at the first start after the update and stores it, and the form says **Kept
from before**. Until that start the list is empty. If the program was in another mode, such as
plan, the list stays empty and the bot follows the settings of its program until you choose.

TUIC sets the choice on every session, so it holds after a restart, a session rotation and a
change of program, and the settings of the program no longer change it. TUIC does not write those
settings. A change applies at the next bot process start. If the program cannot use the choice,
the bot does not start and says so; after a change of program it goes back to the previous one.

agy and Grok have no **Permissions** list: they start with their own settings.

## Global conversation tab

The **New bot** action in the Bots menu and **Edit** in a bot's information panel
use the same form: name, type, harness, ACP executable, repository scope, notes
folder, boundary in words and trigger pause state. The executable is `ego`, which uses the
ego executable from AI Chat settings, or an absolute path. A running bot process keeps the
program, executable, notes folder and boundary of its launch: saving records a change
for the next process start, and the form and information panel say so. A
[program change](#change-the-program-of-a-bot) starts that process by itself, and has its own
text there.
Individual triggers remain in **Automations**.
**Create and open** opens a pinned, cross-repository conversation tab. For an
existing bot, select it in the Bots window and click the **Open conversation** icon. The
window header also has icons for **New bot**, the bot menu and **Close**. Like other
panel tabs, it can be placed beside a terminal: use the terminal tab's **Split
Right** or **Split Down**, then drag the bot tab into the empty pane. Selecting
another repository does not close it or change its bot.

A refresh keeps your draft, focus and existing transcript cards in place. If a refresh fails, the last workspace stays visible with an error. Hidden tabs stop polling for workspace and history changes.

The header is one line: the bot name, its role, trigger health and reported context usage,
then the crew button with its count, the bot menu and the information button. Point at the
date line of a session to see its session ID. The info
button opens a read-only summary, with **Edit** opening the shared form. Boundary
text is added to the main bot's engagement instructions at its next process start; it is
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
non-blocking question shows its full text once, with wrapping lines, in the
desktop sidebar, Inbox and phone. Supplied choices appear as buttons; a press
sends the exact label as a normal-mail reply. You can also write a free-text
reply. All answer controls are disabled while a reply is pending. The card
shows its resolved answer, not the internal session ID. Native ACP permissions stay distinct and answer the original
request on its source connection with phone provenance; the Bots group adds no
approval or action-enforcement policy.

### Orchestrator repository coverage (2.1.6)

One Orchestrator coordinates all registered repositories.

Workers receive source references and the standing engagement contract, not
rewritten story bodies. The conversation workspace shows native gate receipts
and lost workers; Needs-you history retains escalations. Build and worker
capacity remain with their existing owners.

### Hand to (2.1.6)

Right-click a branch, PR badge, failing CI chip, story or issue row and choose
**Hand to**, then a named bot or saved agent profile. Existing left-click actions
are unchanged. Bots come before agent profiles; names are alphabetical within
each group. Open **Branch options** or use the command palette for the active branch. An unavailable target is disabled and shows the reason in its tooltip, for example a paused bot or a repository outside its coverage.

A hand validates the target before creating a durable request and dispatching.
An unknown agent profile creates no receipt or Needs-you entry. Branch hands keep
the worktree directory as the agent working directory and infer an omitted branch
from that directory, while receipts remain grouped under the owning project. The toast's **Open** button
opens the exact receipt in a tab named for the bot. The chip on the source worktree shows the request ID and state. A completed receipt stays complete across later turns. Failed dispatches keep their receipt and error in Needs you. TUIC does not
store an agent worker's result: when TUIC restarts without a saved completion,
the receipt moves to Needs you with that reason. Direct agent
receipts belong to the Orchestrator; create that bot before using agent targets.

`tuic hand <bot-name|agent-profile> --story <id>` also accepts `--issue`, `--pr`
or `--branch`, plus optional `--repo <path>` and `--note <text>`, and prints the
request JSON. Use `bot:<id>` or `agent:<profile>` to disambiguate names. Notes are
marked engagement context, never a copy of the referenced source item.

### Questions and unfinished hands

A managed child's structured question notifies its immediate parent without
waiting for the stable-dialog check. That check remains the fallback for a
terminal without a structured question. A question leaves the same work attempt
open. Repeated observations of its request do not create another question; a
second request can notify again. The normal mail path wakes an idle parent and
queues behind a busy turn. Answered questions do not start a stale wake.

Direct agent hands store their attempt and intended worker identity before launch.
A lost launch acknowledgement is reconciled by that identity, never by launching
again. If worker evidence did not survive a host restart, the receipt says so;
TUIC does not recreate the worker or retain a second copy of its output.

The hand receipt keeps the question/answer exchange for each attempt: asker,
question, time, source reference, answerer, answer, time, and whether an approval
was routed to you. Only these questions and answers are stored, not surrounding
chat. An unanswered question stays pending. Answers are recorded explicitly with
`POST /bots/hand` `record_answer` after using the native question channel; TUIC
never guesses an answer or its author from terminal keystrokes. This command
records evidence and does not grant approval or send input to the worker.

Open a receipt to read **Questions and answers** inline. Related attempts remain
in receipt order, with their own worker, question, answer and source reference;
an older attempt's evidence is never merged into its replacement. The receipt
section scrolls within its bounded height on desktop and phone. Its **N pending**
button jumps to the first unanswered question. **Unfinished hands** in the
bot workspace lists unresolved receipts, including earlier conversations and
older hands that no longer have the latest branch chip. In the workspace, this
list and the open receipt share a bounded scroll area, so a long queue stays
reachable without pushing the conversation controls outside a narrow pane.

Direct hands use normal delegation: a worker's report mail wakes an idle bot,
or waits behind its active turn. There is no separate decision ledger or saved
reminder. The list shows every hand that is not done, with its current reason,
including after a restart. Readiness and receipt reads do not save inferred
state. Select **Mark done** in the receipt to close a hand after checking the work.
Terminal agent outcomes are saved when the worker exits, so completed hands stay
done and failed hands keep their reason after a restart.
Quitting TUIC or suspending a worker does not finish its hand.
An explicitly handed replacement gets a new attempt and receipt; the earlier
question and answer trail stays with the earlier receipt. A report that arrives
just before TUIC restarts can be lost with the in-memory inbox. In that case,
check the worker's work before handing it again.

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

The bot tab and the Bots dialog can show the same conversation together. Each view shows replies once; closing either view leaves the other conversation visible.

Search for `bot` in the Command Palette to find **Bots** and each bot by name. A named bot opens its conversation tab. Agent run configuration targets are listed under **Agents**, not **Bots**.

There can be one active bot of each type. The creation form disables a type already in use and names its existing bot. If another view creates that type while the form is open, Save explains the conflict and refreshes the available types without showing the HTTP response.

## Question delivery

Open terminal questions and unanswered yes/no Progress questions share the backend Needs you projection with bot tickets, AI Chat requests and workflow questions. Starting another worker does not answer a question. Done clears terminal progress evidence, but does not answer a stored yes/no question. Each question keeps its own identity across a terminal restart. A line you type in that terminal, a delivered reply, a prompt in that AI Chat or a Telegram message to that agent ends its yes/no questions. A bare Enter, a slash command, agent hooks, injected mail and automated input do not.

The existing five-second sweep sends the first notice on its first pass, repeats after two minutes, then every ten minutes, for at most six repeats. Answering or removing the source stops its notices. The sweep reads only question sources; an incomplete read retains retry schedules. Phone push and Telegram check desktop presence again on each pass; a present user or a missing subscription does not spend the phone retry budget. A managed child's parent has five minutes before the question reaches the user, even with subagent notifications silenced. Completion muting is unchanged.

Telegram sends normal question text to its configured destination without requiring a registered agent. AI Chat permission notices use fixed text outside the app. It adds no answer buttons. The phone fills the **Needs you** label in the top bar while a question waits. The sheet that it opens shows the age of the oldest question. Tap an option to answer, or **Write** to type an answer. Question badges use the translated label Question. The desktop inbox button uses the attention colour while answers wait.

When push is enabled on the server, opening the phone app checks an existing browser push subscription against its public key and registers it again. Opening the phone does not re-enable a disabled server setting. Settings shows Enabled only after the server accepts it. Push enabled with no registered phone produces a desktop warning and a send diagnostic. This does not change server key generation, key storage, push endpoint checks or Telegram access checks. Architect delegation is not part of this change.
### Phone conversation header

A phone bot conversation uses one 56 px header below the top safe-area inset.
The back arrow returns to AI Chat. The bot name has a state dot, which changes when
a turn starts or ends, together with the status in **Sessions → Bots**. The subtitle
shows its role, a nonzero crew count, context usage as a percentage, and
**Triggers paused** when applicable. Long names end with an ellipsis.
The app title bar is hidden in this view. The **Needs you** label is in this
header and appears only when its answer count is above zero.

The header menu contains **Bot information**, **Crew**, the trigger state and
exact context token count, followed by the same pause/resume, stop children,
automations, rotate and delete actions as desktop. Desktop layouts do not change.

## Allow the Orchestrator to start story delivery

Open a registered project's **Stories > Delivery workflow**. The section says what
the implement and review commands can do; **Exact commands** shows them in full with
the published revision. Select **Allow**. If the workflow is not installed, first enter
the project test command in **Tests**, then select **Allow** once to install and allow it.

If the bot tries to start a delivery that you did not allow, **Needs you** shows
one **Delivery permission** item with the project and revision, also on the phone
and in Telegram. Open it to go to the story, then use the same button. An answer
in the item does not grant the permission. If you allowed an earlier revision, the item
first names that revision and the new one that needs **Allow**. After you allow the revision, the item
closes and the bot wakes to start the delivery. If an update of TUICommander
changed the delivery scripts, the same item asks you to select **Stop allowing**,
then **Allow** once to update the scripts and
once more to allow the new revision.

If you declined a delivery permission and want the story after all, ask the Orchestrator
again. It tries the delivery again: the delivery starts if you already allowed the current
revision, otherwise **Needs you** shows a new permission request. If you only allow the
revision after you declined, without asking again, no delivery starts.

The permission applies only to this project and revision. A new publication needs
another approval. If the revision changes after the section loads, refresh and
check its commands before allowing it. A disabled test policy is shown as
**Not run**. **Stop allowing** withdraws it; deleting the bot also clears it.
Saving the bot form or rotating its session preserves it. A run in progress keeps
running. While the permission is valid, the bot can also cancel
the deliveries that it started. After you withdraw it, or publish a revision that you do
not allow, the bot cannot stop its running delivery, and tells you so when you ask. To
stop it, select **Allow** again and ask the bot to
stop the run. TUICommander has no button that cancels a run. The bot receives the completion mail but cannot
answer the run's Owner approvals. Commits are local, each delivery on its own
`delivery/...` branch. Your branch and your uncommitted files do not change, unless you set
a local target branch for the project.
A story with several finished dependencies starts from a merge of their results on
its own branch. If those results conflict, the delivery does not start. It names
the branches, the files and a separate local branch `joined/...` for the solution. The Orchestrator has the conflict
solved and reviewed there, or you solve it there yourself; the next delivery of the story starts from that
branch. Your own branch and your folder do not change.

A project can have a **local target branch**, for example `main`. A delivery then merges
its commit into that branch after its checks and review pass, and writes the commit in
the story. It never pushes, but your own Git hooks run in the folder that has the
branch. If the branch moved in the meantime, the combined change is checked and reviewed
again first. A conflict, a local file that the merge would overwrite, or a withdrawn
permission stops the delivery with a reason and leaves the branch unchanged. A change of this setting publishes a new revision that you must allow. Select it in
**Merge into** and select **Save**; **Do not merge** removes it. See
[the rules of the merge](../backend/workflows.md#merge-into-a-local-target-branch).

### Pull requests on GitHub

By default a delivery stays on your Mac. For one project you can let the Orchestrator do two
more things without a question. Both are off, need an allowed delivery, and stop with the next
write when you turn them off:

- **Push and open a pull request.** The bot sends the reviewed commit to its own new
  `delivery/...` branch, opens a pull request and marks it ready. It can add a reviewed
  correction to an open pull request of the same repository. The work starts from the main
  branch on GitHub, so your local commits do not go with it. It never pushes the main branch,
  a tag or another branch, never replaces commits and never writes to a fork.
- **Review and merge.** You choose one review workflow, for example from the template
  **GitHub PR review and merge**. The bot can start it for an open pull request, at the version
  that you allowed. The run can publish its review in this repository without another
  permission question. It repeats failed checks once, updates an old branch, and merges the
  exact commit that it reviewed, only when the checks are green. The review in TUICommander is
  enough for a pull request that a delivery opened, if the repository does not require an
  approval and nobody else pushed to the branch. Every other pull request also needs an approval of that commit on GitHub. It then removes the branch of a delivery. It never releases a held check or
  uses an administrator bypass.

A local target branch and a pull request exclude each other. GitHub does not let an account
approve its own pull request: with one account, the review is published as a comment. If the
repository requires an approval, if TUICommander cannot read whether it does, or if someone else
pushed to the branch, the pull request waits until another account approves it. Then ask the bot to
continue. Your own push and **Update branch** in the sidebar also count as someone else: only a
delivery and the review workflow leave the record that the bot needs. You can also merge the pull
request yourself on GitHub, where the repository allows it.
For a pull request of another person, ask the bot to handle it. It starts the same review and
publishes the result to the author, with the exact patch for a small correction. On a branch of
the same repository it can add one small reviewed commit after the commits of the author. A
pull request from a fork gets only the review, and you merge it on GitHub.

New **GitHub PR review and merge** drafts wait for observed active CI before taking
review evidence, including when the branch is behind its base: at most twelve
reads five minutes apart. Missing CI or a wait that runs out still gets the normal
source review and evidence-missing result, not an approval. A changed head stops
that review and needs a new one. The new phase can wait55 minutes, in addition to
up to110 minutes after review; allow several hours in the run limit, plus time to
answer questions. The one-hour trigger default and ten-minute manual default do
not cover that maximum. Published workflows and completed runs keep their original
definition: publish a new draft and start a fresh review to use the waiting phase.

New PR review templates distinguish **pass**, **defect** and **unverified**. A concrete
defect requests changes. If a reader cannot verify a claim, the review comments with the
missing evidence and ends **verification needed**: it does not approve or merge. You get
one item in **Needs you**, with the existing card, head and run link. The bot that started
the review gets one result mail and can work on other requests. Dismiss the item or supply
the evidence and start a fresh review; a new head needs a new review and invalidates the old
result. A newer source head removes the old trigger run's item.

Both readers receive bounded changed or patch-referenced source files and the complete
GitHub check-run and commit-status results for the exact head. Unrelated files, including large
lockfiles, do not count against the source limit.
A green job proves only what its tests cover; a contributor can change those tests. Missing,
red, stale or incomplete evidence cannot approve the head. No contributor code runs on your
machine or another new execution site. The comment needs the same review permission or
approval as today. Existing published workflows keep their behavior. To use the new result,
create and publish a new review template revision and choose it in **Review with** again.
Malformed or missing model output instead keeps the existing uncertain state: nothing is
published, approved or merged, and the Owner is asked.

Set both in the delivery section of a story; they apply to the whole project. A switch works
after you select **Allow**, and **Stop allowing** turns both off.

1. **Push and open a pull request:** the first time, this adds a step to the workflow in a new
   revision. Select **Allow** again. **Merge into** is off while this switch is on.
2. **Review and merge:** with one GitHub pull request trigger in the Designer, the switch
   allows it. With more than one, choose it in **Review with**; nothing is allowed before
   that. If the trigger changes later, the bot cannot start it until you choose it again.

This is not a complete limit on the bot. Trigger and automation start routes still
exist, and worker Operator grants have not changed. The shipped workflow pushes only
with the permission above and merges only into the local target branch that you set, but the commands and code it runs use your Mac's credentials
and can push or merge. Shell and debug access can also reach local Owner routes.
The project permission does not sandbox those routes or limit the number of runs.
