# AI Chat

> AI Chat remains a plain chat, independent of projects. The separate
> [Architect bot](bots.md#architect-and-existing-ai-chat) handles project design
> in its own tab; it does not replace or migrate AI Chat.

While public reasoning streams, AI Chat keeps the **Working…** indicator in place. Completed public reasoning is not shown in the transcript. Private provider continuation data is never displayed.

While an agent works, Chat shows a breathing dot and ring in the theme accent color beside **Working…**. Desktop and mobile share this indicator. With reduced motion enabled, the dot is static and the ring is hidden. The indicator disappears when the turn ends; provider retry messages take its place while a request waits to retry.

The open AI Chat conversation follows across desktop, phone and tablet connected to the same host. Open or select a conversation on either device to show it on the others. The last selection saved by the host wins. When desktop and phone reopen the same saved conversation together, they share its connection and history replay rather than resuming it twice. A device that was offline reads the current selection when it reconnects. This does not change a session header's **CLI | Chat** choice: that view stays per device. Drafts, tab layout and repository pins also stay local.

On desktop, AI Chat and session Chat share the same 14px default reading scale. Terminal zoom in, zoom out and reset also update AI Chat using the active terminal's zoom step. With no active terminal, AI Chat uses its default size. Font family, line height, weight and colors do not change when you switch between the two Chat views. Mobile keeps its device-local Chat font preference.

Use **⋯ → Delete conversation…** to delete saved conversations. Each row has a trash button. Confirm the conversation name before deletion; this permanently removes its history and closes its open tab. If ego refuses deletion (for example, while the conversation is running), the conversation stays and the error is shown. The list offers deletion only when ego advertises the ACP delete capability. If you select another conversation while deletion cleanup is pending, that selection stays active.

AI Chat is a conversation with **ego**, which TUICommander launches and speaks to
over ACP. TUICommander is the environment — terminals, repositories, the MCP
server — and ego is the intelligence. TUICommander keeps no provider, no API key,
no tool loop and no sandbox of its own.

Click the free-context indicator (for example, **92% free**, or **Context** before usage is reported) to see context occupancy, nominal remaining tokens, and session cost when reported. The same popup offers **Compact context** when the agent has a compaction of its own or announces a `/compact` command, and **Fresh start**. Use **Hide goal** to collapse goal details without stopping or changing the goal.

The setup checklist uses the executable selected in **Settings → General**, just
like the AI Chat settings page. An installed ego found on the host is only a
suggestion until you select it. With no selected executable, the checklist shows
**Not configured** and asks you to configure ego before choosing a provider or
signing in. Provider-query failures do not clear a selected executable.
Chat opens while this check runs. The checklist shows **Checking providers…**
until the result arrives; a slow check does not hide the panel or composer.


## ACP programs and adapters

Use **New conversation → Agent** to select **ego**, **Codex (ACP v2)**,
**Claude (ACP v2)**, **agy (ACP v1)** or **Grok (ACP v1)**. TUIC detects
`codex-acp`, `claude-agent-acp`, `agy` and `grok` beside the terminal CLIs on PATH. You can also supply the adapter's absolute executable
path. Selecting a terminal CLI alone does not provide ACP support.

The adapter launches with literal arguments and environment, without ego's
`acp`, `-C`, profile or instruction flags. Its workspace travels in `session/new`.
The selected agent, executable, arguments and environment are saved with the
conversation and reused on reopen. Existing conversations retain the ego
argument template. Ego profiles, repository profile ceilings and AI Chat master
instructions apply only to ego; adapters use their own configuration and policy.
Do not put secrets in saved launch environment values.

Sign in using the agent's existing authorized account outside TUIC. AI Chat
queries the adapter's advertised read-only `auth/status` method and displays
**authenticated**, **needs login**, or **unknown**. An absent status capability,
unrecognized state or failed status query is unknown, not authenticated. TUIC
adds no login flow. Only agy and Grok use TUIC's ACP v1 translation boundary;
other programs must negotiate ACP v2. Controls for capabilities the program does
not offer stay hidden.

When Grok is selected, the dialog warns: **Grok may be set to approve every
action. Then it does not ask, and you cannot refuse an action in TUICommander.**
TUIC does not change the program's permission settings.

TUIC still replaces incoming MCP lists with its host-issued `tuicommander` grant.
A grant is an offer, not proof that the adapter started the server. Startup tool
failures and policy notices are retained in the transcript, including notices
sent before `session/new` returns. Existing adapter or organization policy can
exclude the host server; TUIC does not override that policy. Only reported
currency amounts are shown as cost. Missing prices are **unknown**; quota is not
converted to money.

Unpaid setup probes on December 19, 2026 used `codex-acp` 2.16.1 and
`claude-agent-acp` 0.118.1: both negotiated v2, created a session, returned model
and mode options, and were sent idle-session cancel notifications. Codex reported authentication unknown and
excluded the offered MCP server because its own configuration already defined
`tuicommander`. Claude reported authenticated and attempted MCP discovery without
a `sessionId`; TUIC's existing MCP-over-ACP boundary requires that field and
refuses such requests, with an explicit MCP-unavailable warning in AI Chat. Neither policy was widened. A paid prompt, tool execution,
replay and live cost reporting remain unverified; paid validation needs explicit
operator approval.

## Before it can talk

AI Chat shows a setup checklist until it receives a first successful reply. The checklist uses the configured executable, the model selected in ego, and ego’s credential status. On phones, steps that cannot run there tell you where to finish on the host. A failed or stopped turn does not complete setup.

1. Open **AI Chat** from the desktop status bar or **Chat** on mobile. No experimental switch is required.
2. Set **ego executable** in `Settings > General` (**Install latest** downloads and selects the latest ego release; **Select…** opens a file picker). While it is empty, the panel treats ACP as not
   configured: it explains why it is inactive and offers **Configure ego**, which opens
   the ego section in General. Use `Settings > AI Chat` to log in to a provider and select
   the default model (`ego config set model`). Saving the executable enables the composer
   immediately, without restarting TUICommander.
   If the panel is detached, return to its window after saving; it refreshes the settings on focus.
   At the launch boundary, AI Chat and Bots resolve an empty setting through host
   detection; direct ego ACP connections still require an explicit setting.
3. Optionally set **ego profile** in `Settings > General` to select a profile from ego's user configuration.
   An empty value leaves ego's usual profile selection in effect. TUICommander passes only the name at launch;
   it does not send profile rules in `session/new`.

A repository can select an ego profile with `"ego_profile": "team"` in its
`.tuic.json`. For that conversation's workspace, TUIC sends the selected name and
the explicit machine profile from Settings as `ceilingProfile`. Ego restricts mode,
sandbox and perimeter to that ceiling and returns warnings, shown in AI Chat's
existing warning notices. The repository cannot raise the machine policy.
A repo selection requires an explicit machine profile and an ego build that
acknowledges the ceiling. Without a repo selection, launch behavior is unchanged.

The desktop composer uses one compact card. Its header shows **Repository · name** and an independent repository pin. The document button on the right parks the draft; its tooltip offers restore or swap when a draft is parked. The blue play button sends while idle; while ego works it sends too, and ego takes the message into the running turn. Stop remains beside the input during a running turn. The desktop input grows with the draft. Stop and Send keep their fixed control size and align to its bottom edge. The header, input row and footer use the same content edges.

Pasting an image starts ego when needed before checking image support. Finder image copies attach the image rather than its filename; mixed clipboard data with substantive text pastes as text, as in Ideas and terminal Compose. An empty text clipboard flavor does not suppress an available image.

A file upload that finishes after you switch conversations is not added to the new draft. Send choices on a reply can be used once; recreating the reply row does not unlock it.

While ego waits to retry a provider request, AI Chat shows the cause, attempt
number and a live countdown. The countdown starts when the update arrives and
ends at **retrying now**. Select **Retry now** to skip the rest of the wait
without sending the message again. Recovery removes the line; a final failure replaces it
with the error. The message actions button beside a user message stays on one line.

With the transcript focused, Cmd/Ctrl+K clears only its local view. A notification confirms that saved history and agent context are unchanged; reopening the conversation restores its history. These clear actions are local and synchronous, not requests to erase an ego session.

Click an empty part of AI Chat or its transcript to focus the message composer. Clicked controls keep their own focus. Selecting transcript text keeps the selection for copying; typing while a chat control or selection has focus does not send characters to a terminal.

Submitted text and attachments appear immediately in a gray conversation bubble
with **Sending…** below, even while another turn runs. The status clears and the
bubble takes the normal sent color only when ego confirms that specific
submission. The bubble has no cancel or recall action. If ego withdraws a held
submission when you stop the turn, or submission otherwise fails, **Send failed**
retains the original payload with a
**Retry** action. Retry uses that payload and leaves newer drafts and attachments
alone. Retry sends the same submission key, so ego answers with the message it
already inserted instead of inserting it twice when the first attempt did reach it. Receipts belong to
their source conversation in the current panel, even after Recover replaces its
connection. Recovery does not resend them. An explicit Retry uses the conversation's
current attached connection and the original repository context. If
missing-session recovery replaces the source tab, its receipts follow the successor
without an automatic resend. Turn evidence from the old session does not confirm a
successor submission. A failure with no conversation selected follows the next newly
created conversation, even if old tabs remain listed. Selecting an unrelated saved
tab does not adopt it, and sending the retained payload still needs explicit Retry.
They are not a durable outbox and do not claim delivery to the agent before confirmation.
When dispatch starts, Chat waits up to 30 seconds for the matching admission
result. A new transcript message that arrives first may wait for that result so
Chat can show the outgoing bubble only once. If no matching result arrives, Chat
shows recorded messages and replaces the local bubble with a **Delivery not
confirmed** status. Use **View original submission** to review its contents. Check the
conversation before sending again. **Dismiss receipt** removes only the local
receipt. It does not cancel the agent request. Update and restart the host with
the frontend: older host builds do not include the submission key in admission
results, so the frontend cannot use those results to confirm a local send.

## Slash commands

Agent-advertised commands are available unless an active host handler owns the
same name. For example, advertised `/name` and `/retry` pass through unchanged
with their arguments. A missing host capability does not hide an agent offer.
Unadvertised commands remain explicitly unsupported, not ordinary model text.

Start a draft with `/` to see the commands available in the selected conversation.
Type a command name to filter the list. Each agent command shows its description
and input hint. Use Up/Down and Tab or Enter to complete a name, or click a row.
Completion does not submit it. Add arguments and press Enter or Send to run it.
Escape closes the list without stopping a turn.

Agent commands come from the ACP answer that opens the session and from
`available_commands_update`, and are sent as `/<name> <arguments>`. The latest offer replaces the previous list, including an
empty offer. Commands from another conversation do not enter this list.

TUICommander handles these actions locally instead of sending them to the model:

| Command | Action |
|---|---|
| `/new` | Start a new conversation with the existing New action. |
| `/clear` | Same as **Fresh start**: start with empty agent context without deleting the old conversation. |
| `/quit`, `/q` | Stop the current AI Chat connection through the existing stop action. Saved history remains. Other tabs on that connection also disconnect. |
| `/usage` | Show the context usage and cost already reported for this conversation. |
| `/compact` | Run the same action as **Compact context**. Available only when advertised; wait for the turn to finish. An agent that announces its own `/compact`, such as Codex or Claude, also takes instructions after the command. |
| `/fork` | Fork into a new tab. While busy, use the last successful completed turn observed on this connection; requires message-point fork support. |
| `/pause`, `/resume` | Run the advertised pause/resume controls in their applicable turn state. |

Host actions do not accept arguments or attachments, except `/clear`, which
can start a fresh conversation with attachments staged. The old conversation and
its draft remain available in its tab. In the current view, earlier messages stay above a timestamped divider for reference until the app reloads; they are not sent to the new session.
`/clear` is unavailable until the current turn (including a paused turn) finishes. If the
reset is unavailable or fails, the composer text and attachments are kept.
An agent offer named `clear` does not replace this host lifecycle action.
Unsupported commands, including `/name` and `/retry`, stay
in the composer with an inline **not available in AI Chat** explanation and a
list of available names. A leading path token with another `/`, such as
`/Users/x/file.ts` or `/tmp/error.log`, is sent as prompt text unless it matches
an advertised command name. Bare names such as `/retry` remain command attempts;
write `/tmp/` with its trailing slash when referring to a top-level directory.
Nothing is sent silently. Open a conversation with
**New** or `/new` to receive its agent command offer.

## Automatic context compaction

When ego reports an exhausted context and supports compaction, AI Chat shows **Compacting conversation**, and ego continues the same conversation in compacted form; AI Chat then sends the original prompt again once. Text, images, file references and repository context stay the same. **Conversation compacted** confirms the compaction. A compaction failure stops recovery and shows the error. If the repeated prompt exhausts context again, AI Chat stops instead of compacting in a loop. The manual **Compact** action uses the same path. The conversation keeps its tab, its id and its repository pin; compaction never opens a second tab. Switching conversations while compaction is pending keeps your newer selection and prevents an automatic replay into it. A different conversation can still send while compaction is pending. Its own manual or automatic compaction waits for the first operation, then runs only if that conversation is still selected. In the compacting conversation, Send leaves your draft and attachments in the composer until compaction finishes; submit them again when ready.

## Compact panel controls

After a pause is accepted, the active status says **Pause pending…** until the running tool reaches the paused boundary. **Resume** remains available. If you click it before the pause is reached, the pause is released as soon as it is reached. With ego, **Resume** releases the conversation but does not continue the interrupted turn: your next message does. **Stop** cancels that, and a restart of TUICommander forgets it.

Closing a chat tab stops its running turn without disconnecting other conversations, including a prompt that is still being sent. The tab closes immediately; its saved history stays in the session list. If the stop request fails, an error notification names the conversation and warns that it may still be running. Reopen it and try **Stop** again. After a successful stop, reopen it to see the cancelled turn or send another prompt.

The header contains the conversation title picker, **New**, **⋯**, and window controls. The tab strip appears only when two or more tabs are open. **⋯** contains labelled session settings, pause/resume, compact, fork, new-conversation options, and deletion actions. Capability and busy-state restrictions still apply.

Changing **Session settings → Model** updates the current conversation in place. Fast and Ultrafast appear as model variants when ego advertises them.
It does not reconnect ego or create a conversation, and the transcript stays visible.
After ego confirms the option, the next turn uses that model. **Settings → AI Chat →
Default model** is different: it changes the default for new ego runs only. An open
conversation keeps its selected model; use Session settings to change it.

The footer shows context occupancy, used/window tokens and approximate free tokens when ego publishes usage. It also keeps any reported cost. The model, reasoning and permission summary stays on the right and opens Session settings. Repository pinning stays in the card header. Process titles and tool disclosures share one line; failed groups and calls stay collapsed until you open them, with a red dot and Failed label. Suggested replies appear only under the latest answer. Loaded history does not show execution durations measured from the view mount.

## Tables

AI Chat keeps short fields and headers on one line. Longer text uses the remaining space. Tables with multiple long columns use the approved wide layout; the first column stays visible while you scroll. A scroll hint appears only when the table is wider than its viewport. Priority values use compact badges.

Point at a table, or move the focus into it, to show its **Markdown**, **Copy as Markdown** and **Open as document** icons; a touch screen always shows them. Markdown toggles the original source, including inline formatting and escaped pipes; Copy uses that source in either view. Open creates a read-only TUIC Markdown tab. In a detached AI Chat window, the document opens in the main window. On mobile, it opens a document view with **Back to Chat**. Other Markdown documents and terminal transcripts retain their existing layout.

## Opening it

`Cmd+Alt+A` (macOS) / `Ctrl+Alt+A` toggles the panel; so do the status-bar
button and the command palette. The detach control moves it into its own window,
and the main window shows the *Bring back* placeholder. Drag the left edge to
resize — the width applies for the session and is not persisted. The detached
transcript shows a scrollbar when the conversation is longer than the window.
Opening the configured panel automatically connects ego and restores the selected
conversation. With no saved conversation, it opens a new one without sending a
message. Terminal input remains available while it connects. Switching repositories
does not start another agent. A failed connection stays visible for explicit Retry;
Retry starts the connection and shows its connecting state without requiring Send.
When ego reports `no model: pass --model …` (no provider or model configured), the failed turn shows
**Set up provider and model**, which opens Settings > AI Chat for provider login and model selection.
TUIC collects no credentials there.
It does not retry in a loop. Stopping ego keeps the selected transcript visible.
Reopening the panel, or sending another message, reconnects the same conversation.

Mobile offers the **Chat** tab only when the host has a configured ego executable, using the same availability predicate as desktop. Host settings changes update the tab without reloading. Removing ego configuration returns an open Chat view to **Sessions**; unavailable saved Chat links also stay on **Sessions**.

On the mobile PWA, **Chat** is the second tab, after the default **Sessions**
tab, and opens without choosing a repository. It uses the same workspace root
and saved sessions as desktop. The composer shares the session input styling,
auto-grow, right-side attachment icon and round Send button. Enter sends when idle and queues during a turn;
Shift+Enter inserts a new line. Long transcript content wraps, while tables scroll
inside their own block.
A repository in a push link is sent with a message as context, not used as the
chat root. The conversation picker shows the titles of saved sessions;
choose one to load its history, or tap **New**. Messages, collapsed tool
activity and pending permission or form cards use the same ACP stream as desktop.
Tap a file link in the transcript to open it in **Files**. A directory link
opens that directory in **Files**. Links use the AI Chat workspace as their base.
Leaving the mobile Chat tab does not cancel or resend a message. Return to the same conversation to see its pending send or retry a refusal. This status is not saved across a page reload.
Saved tabs are attached before a message is sent. If ego no longer has a saved conversation, Chat opens a fresh one automatically and removes only the stale local tab. Other load failures remain visible for explicit retry; they do not replace history.
If the connection drops, the client resumes from its last received event. A
missing part of the journal is shown as a gap with a **Recover** action.

When ego requests permission or a form response, a subscribed phone receives
one push linking to that conversation in mobile Chat if the desktop is unfocused or idle. Answering
on desktop before the notice is delivered suppresses the alert. Repeated
requests in one conversation share a 30-second push limit. Activity updates
do not alert the phone.

## What it is bound to

**One chat for the whole app, never a terminal.** Every conversation works
across all your repositories: ego runs in `~/Gits`, and the repository on screen
is sent with each message as context — a hint, never a limit on what ego may
reach. The header names that repository. Switching repository keeps the same
tabs and the same conversation, and starts or loads nothing.
If desktop and mobile open the chat together, they attach to the same running ego.

ego connects when you open the panel. Sending after a stop, clicking **+**, or
selecting a saved tab also connects it when needed. There is one ego for the app: a reloaded window or the phone
gets the one already running, and quitting TUICommander ends it. **New chat tab** in the
tab bar starts another conversation; the conversation picker lists previous
conversations by title, newest first. Selecting one loads its history. The open
tabs and the selected tab are restored after restarting TUICommander, and their
history is replayed when ego starts. Selecting a saved tab connects and loads it
without sending a message. The panel shows **Connecting conversation…** while
it attaches, or the failure reason and **Retry** if it cannot open the conversation.
Reopening the panel on an existing connection also attaches the selected saved tab.
If the host already has that conversation open on the same connection, Chat keeps
any messages already visible and does not request another replay.
If ego no longer has that conversation, Chat opens a fresh one automatically,
without requiring a message or **Retry**. Other load failures remain visible.
Opening a new chat leaves that failure behind, including when its connection is still pending. A saved conversation that finishes
loading later does not switch you away from the new chat.

The saved-conversation list loads separately from the active chat. You can keep sending while the list is slow or unavailable. A missing background tab does not fail the selected conversation; its refusal is handled when that tab is selected.

The panel has chat tabs for parallel conversations. Each tab shows whether its chat is working, waiting for input, idle, or not connected. Tabs show more of the title when space allows; hover to see the full title and state. Double-click a title (or press **F2** on a focused tab) to rename it. Press **Enter** to save or **Esc** to cancel. The name is local to TUICommander and stays with the open tab across restarts; it does not rename the saved ego conversation.
Click **+** or press `Cmd+T` (`Ctrl+T` on Windows/Linux) while the panel has
focus to start another ACP session; in browser mode use `Cmd/Ctrl+Alt+T` so the
browser keeps its own new-tab shortcut. **New chat** opens a fresh conversation
without first loading the saved selection. A saved greeting or title does not
become the new tab's name, and an unavailable saved conversation cannot block it.
Click a tab to switch, or close it to
remove it from the panel. Closing a chat tab does not delete ego's conversation:
the conversation picker can reopen it. Each tab keeps its own transcript and
unsent composer draft. Open tabs and the selected tab return when the panel is
hidden and shown or detached into its own window; the detached view replays
their histories from ego.

Tabs and the picker use the conversation title, its first prompt, or its latest
activity time. A conversation without these details shows **Untitled conversation**;
its session ID is available in the tooltip. The model/mode row remains visible
with **pending** values until the selected session publishes its options.

The header and conversation picker stay on the selected transcript when the saved-conversation list loads or refreshes, even when other sessions are attached.
When ego updates the session title, the panel header and conversation picker
show the new title. During a turn, the footer shows context-window use as a
percentage and shows the cumulative cost when ego reports one.

ego reaches terminals and repositories by calling TUICommander's own MCP
server. With ego 0.4.25 or later it travels over the ACP connection itself
(MCP-over-ACP). With an older ego, each conversation starts it over stdio
through the installed `tuic-bridge` (the same bridge Claude Code uses). Either
way no network port is opened. The former `ai_chat_mcp_http` setting (a loopback
HTTP listener) was removed; a `config.json` that still contains it loads
normally and the key is dropped at the next save. The entry is built by TUICommander, not by whoever
opened the session, so a conversation can never be pointed at some other
endpoint, and a second copy started with `TUIC_APP_INSTANCE=<id>` serves its own
terminals and repositories.
ego also reads a workspace summary and its inbox from that server, and new mail
wakes an idle ego with a short notice.

## During a turn

Select text in user messages, answers, code blocks, and tool output and use
`Cmd/Ctrl+C` to copy it. The **⋯** message actions button appears when a message is
hovered or has keyboard focus, and always on touch screens. Its menu has **Copy message**
(the whole raw message, including fenced code, through the same clipboard adapter as the
terminal), **Show raw Markdown** / **Show formatted message** (answers only; a per-message
view that does not change what Copy copies) and **Quote reply** (every chat surface, one shared
flow: AI Chat and Terminal Chat on desktop and mobile append the message as a `>` quote to the
composer draft and focus it; it never sends).

In desktop and mobile web Terminal Chat, clicking a suggested reply from the terminal transcript sends it through the composer's send path: it is queued while the agent is busy, and the current draft is kept. Alt+click fills and focuses the draft instead, so you can edit it before sending. A suggestion never answers a native confirmation. On mobile web, Markdown links to files open in the session file viewer. Terminal Chat does not expose ACP controls such as model switching or context compaction. It reads only the exact transcript owned by that terminal. If the agent cannot publish an exact binding or its transcript is missing, Chat is unavailable; it never substitutes a newer session from the same folder. Complete standalone paste envelopes with matching IDs display their inner text without the envelope’s outer newlines. Quoted examples, incomplete or mismatched envelopes, and ordinary code stay unchanged. **Copy message** keeps the original decoded text.

AI Chat answers with a native source message ID also offer **Thumbs up**, **Thumbs down**,
**Heart**, **Celebrate**, and **Comment on message** in the same menu. These are conversational
reactions, not correct/wrong votes, model evaluations, or permission to execute actions.
Adding a reaction sends an ordinary user turn to that conversation, with its exact message ID
and a readable source excerpt (up to 4000 characters). Click its visible mark, or select the
same item in the menu, to remove it; removal sends another conversational turn. You can use
more than one reaction. The backend saves accepted marks, so they survive reopening and agree
between desktop and phone. A mark means the host accepted the action, not that the model read
or understood it. In a busy conversation ego takes the action into the running turn without
interrupting it. Removal cannot erase context that already reached the agent.

Comments use a separate field and do not replace the composer draft. **Cancel** sends nothing.
An unavailable/offline conversation shows an error and leaves the mark unchanged; reconnect
before retrying. If the host accepted the action but could not save its mark, the error says
**Do not resend**: the action already reached the conversation. Desktop and browser menus show
the error message. The action never starts a replacement conversation or falls back to a terminal.
Messages without a native ID have Copy and Quote reply but no reactions or comments. The current
streaming answer cannot receive reactions. Terminal Chat keeps its existing **Approve response**
and **Disapprove response** draft actions; these are not AI Chat reactions.

Use Up/Down, Home/End, Enter or Space
and Escape in the menu; focus returns to **⋯**. Answers have no separate code-block
Copy button. **Fork** stays in the row below its answer
and does not overlap the next message. Web links open in the
system browser; file links and plain source paths are resolved by the backend.
Files open in TUICommander's viewer or editor, while directories open in the
file browser, including when AI Chat is detached.
With focus in the transcript, `Cmd/Ctrl+A` selects that transcript,
`Cmd/Ctrl+F` opens its search, and `Cmd/Ctrl+K` clears the visible history of
the current tab. Search matches displayed prose with collapsed whitespace; code blocks retain literal whitespace. Clearing the view does not delete ego's saved conversation.

Paste a PNG, JPEG, GIF or WebP image into the composer to preview it before
sending. Remove a preview with its close button if you change your mind. An
image can be sent without text. The composer refuses images when the connected
agent did not advertise image prompts, or when the pasted images exceed 10 MiB
in total. Text paste works as usual. A sent message shows its images above its
text in your bubble. After a reload, the images stay only if the agent echoes
them back in the message; an agent that echoes only text shows the text, or
**Image** for an image-only message.
Pastes longer than 200 words appear as a numbered `[Pasted text #… +N words]`
marker while you compose; the full text is sent when you press Send. The
composer grows with shorter text up to its height limit, then scrolls.
Press `Ctrl+S` in the composer, or tap the **Park draft** archive icon on a phone, to set aside the
current text and image previews. The **Parked draft** control on desktop, or the
**Restore parked draft** icon on mobile, shows that a
draft is waiting. Press `Ctrl+S` or tap it again while the composer is empty to
restore the draft; when the composer contains another draft, the two swap.
On mobile, a dot on **More composer actions (+)** shows that a turn is running. Open the menu
and tap **Stop**, the first entry. **Steer** is in the same menu. Messages that wait in the
queue are listed above the message row.
On desktop and mobile, the transcript shows **Stopping…** once the host sends the stop request, until the agent settles the turn.
Sending the intervening prompt also restores the parked draft automatically.
Parking survives closing and reopening the panel or reloading its window, and
stays with its chat tab. If browser storage is unavailable, the composer warns
that a reload may lose the parked draft.
Claude Code's [documented `Ctrl+S` behavior](https://code.claude.com/docs/en/interactive-mode)
is the reference for stashing and
restoring an empty prompt; automatic restoration after Send and swapping two
nonempty drafts are TUICommander behaviors requested for this composer.
The transcript follows new output while you are at the bottom and keeps your
position when you scroll up. A touch pauses automatic scrolling until you release
or cancel it. If you did not scroll up, the transcript then catches up to the latest
output, even when the answer finished during the touch. Tool activity rows show names; expand a call to
read its full command and output.

- **Streamed answer.** Text arrives a chunk at a time. Reasoning is folded into
  a *Thinking* disclosure, kept apart from the answer. When a saved
  conversation is loaded, its earliest replayed chunks remain in order even
  if ego sends them before the load request finishes.
- **Turn markers.** AI Chat hides ego's TUICommander connection acknowledgement,
  shows `intent:` as a labelled status, and turns a `suggest: [ A | B | C ]`
  line or trailing token at the end of an answer into reply buttons. Choosing
  one sends that text as the next prompt.
  Mentions in ordinary prose and code examples remain in the answer.
  Sent messages appear once, including when ego streams an echo after a reply
  button is chosen.
- **Failed or empty turn.** An ACP prompt error appears in the conversation with
  the agent's diagnostic. A turn that finishes without an answer says so; the
  composer becomes available for another prompt.
- **Provider retries.** When the provider or the network fails before the
  agent shows anything, ego retries up to six times and waits longer each time.
  The conversation shows one orange line with the cause, the wait and the
  attempt, for example `… — connection problem, retrying in 2s (attempt 2/6)`.
  The line goes away when an attempt succeeds. After the sixth failure, the
  turn error replaces the line and the next prompt can be sent.
- **Tool activity** appears as one collapsed line per turn, with a count,
  observed duration, status and the first two call titles. Expand it to see
  each call's title, kind and status; expand a call to see its output. The
  duration measures only time observed while this panel is open. A replayed
  conversation has no recorded timing data.
- **The plan** ego publishes is shown as a list and replaced whole each time it
  changes.
- **Stop** (the square icon) shows only while a turn runs and cancels it. **Pause** and **Resume** hold it where ego supports
  them; **Compact** shortens the conversation. Each button is drawn only when ego
  advertised that extension, so a build without it shows no button rather than a
  button that fails. Resume remains available when a paused turn ends at its
  boundary; select it to continue the conversation.
- **Enter and the main button wait their turn** on desktop and phone. During a
  running turn, the main button says **Queue**. It keeps the message in the
  **Queued inputs** list and sends it once after the turn ends, without stopping
  the agent. Delivery follows the conversation's session, using its current
  connection even when another tab is selected. Each queued row has **Cancel**
  and, when supported, **Steer**.
  Queued payloads stay with their delivery receipts across history refreshes,
  session rotation and reconnect; they are not saved across an app restart.
  Closing a tab removes its queued inputs before stopping its turn.
- **Steer** (the bent arrow icon on desktop) is a separate button during a running turn. It stops the displayed
  turn, waits for cancellation, then submits the correction once as a replacement
  turn. It never redirects a stale Steer action to a newer turn. Steering a queued
  row consumes that row rather than sending a second copy later.
  **Delivered in this turn** refers to admission in the replacement turn, not
  proof that the model acted on the correction. An explicit rejection shows
  **Not delivered** and **Resend**, which retries the same submission without
  cancelling the old turn again. If TUIC loses the receipt, it shows
  **Delivery not confirmed** rather than offering a potentially duplicate resend.
  While **Stopping…** shows and the agent has not confirmed the stop, **Reconnect**
  reopens the same conversation on a fresh agent process without sending anything;
  it also ends turns running in other windows on that connection. **Stop** affects
  the active turn on all devices and leaves your unsent draft in the composer.
  When Steer is unavailable, you can still queue a message. Agent questions keep
  their own answer controls; answering one does not queue a new message.
- The activity indicator stays on **Working…** while a turn runs. Tool names appear in their transcript entries, not in the activity indicator. If delegated agents are still active after the turn ends, the indicator shows their count. A message sent during a turn addresses the current chat turn, not a delegated agent directly.
- **Session settings** are published by the current conversation. On desktop, click the model,
  reasoning and mode summary below the input, or use **⋯ → Session settings**.
  On the phone, tap the same summary below the input. All open the same dialog. Before the conversation publishes its options, the
  settings action stays visible but disabled, with a tooltip that explains why.
  The dialog has
  labeled choices and descriptions for every select option ego offers, including
  reasoning effort and sandbox when available. Changes apply to this conversation
  and the displayed values follow ego's reply. The summary uses the published
  choice labels, including **Choose a value** when a model change leaves reasoning
  effort unselected. A confirmed model or speed change closes the dialog; a rejected change leaves it open and shows the error. TUICommander keeps no separate model list.
  The model every *new* run starts from is ego's own default, editable in
  Settings → **AI Chat** (see [Settings](settings.md#ai-chat)).

## Questions ego asks back

- **Permission.** The buttons are the options ego published, answered with one of
  its own option ids. TUICommander never invents an Allow/Deny pair of its own.
  With ACP v2 the card shows the request title, an optional description
  (Markdown, sanitized) and what the permission is for: the tool call, or the
  command with its working directory. When a program asks to run an MCP tool, the
  card also shows the arguments of the call, one `name: value` line each, so you see
  what you allow. A line **MCP server** names the server when the request text does not.
  If the program sends none of this, the card shows its title only. Long arguments
  scroll and the buttons stay in view. **Needs you**, the
  Inbox, a bot conversation and the phone show the same card. If ego withdraws the question, the card
  closes without an answer from you.
- **A form.** An elicitation is drawn as a form built from the schema ego sent.
  A single choice field with one to three values appears as direct answer
  buttons plus **Cancel**; larger or more complex forms keep their fields.
  Only `form` mode is ever drawn; any other mode is declined before it reaches
  the panel.

A question raised while this window was not listening is still shown: the panel
fetches what is open when it attaches, rather than waiting for an announcement
that already happened.

When AI Chat is hidden, its status-bar button shows the number of unanswered
permissions and forms. The desktop sends one notification for each new question;
answering it removes the badge and closes its notification.

AI Chat requests in **Needs you** and phone notifications open and highlight the specific question. On a phone, shared conversation updates do not switch away from that question or interrupt its initial connection; you can still choose another conversation. If the connection still holds its receipt, the same link shows the result instead; older links say the request is no longer available. A receipt can name a fixed option from the form; free-text answers remain private.

Choosing an AI Chat suggested reply sends a normal message, not a permission approval. Once accepted, the offer shows the chosen text, source and time across clients viewing the connection.

For a hands-on request, choose **Open terminal** or **Open preview**. Opening the view does not answer the request. Return to the card for **Done**, or use **Skip** if you cannot intervene.

On a phone, the AI Chat title and conversation picker share one header row.
Use the **+** button (**New conversation**) to start a chat.
The composer uses one focus frame around the editor and microphone.
The model, reasoning and mode summary wraps when needed. The conversation picker
keeps the current conversation available even while the optional saved-conversation
list is empty or still loading.

## When it misses something

- **"Missed part of this conversation"** means the journal no longer holds the
  point the panel had read up to — a gap, not a dropped connection. **Recover**
  starts a fresh ego process and replays the conversation into it.
- **"Not receiving updates"** means the connection is up but nothing is reading
  its journal any more. The conversation on screen is intact; it has stopped
  moving.

## From a terminal

Right-click a terminal: **Explain with AI** and **Fix this error** put a question
about the selection — or about the last 50 lines when nothing is selected — into
the panel's composer and open it. They write the question; you send it.

## The session knowledge store

The write-only command knowledge store was removed in #2115-1333. TUICommander no longer records or periodically saves command outcomes for AI context. Existing `<config_dir>/ai-sessions/<session_id>.json` files remain untouched. Shell activity and command blocks still use OSC 133 markers.

## Not here

| Feature | Where it went |
|---------|---------------|
| Providers, models, slots, API keys, Ollama detection | Settings → **AI Chat** shows what ego is configured with and sets its default model (#786-4a6d). Slots, API keys and Ollama detection did not come back: no key is stored by TUICommander and no provider call is made from it |
| Agent mode (ReAct loop), the safety checker, the file sandbox | nothing. ego runs its own tool loop and reaches terminals through TUICommander's MCP server |
| Terminal watchers (autonomous rules) | not scheduled |
| PR AI review, changelog generation, improvement scan | 795-320b |
| Smart Prompts `api` execution mode | One unattended ego turn (#787-ee50), with no interactive tools and the final text routed to the prompt's configured output |

If several ego accounts match the catalogue, AI Chat setup asks you to select
an account in ego. TUICommander does not select or refresh an account on your behalf.

## See also

- [`docs/backend/acp.md`](../backend/acp.md) — the ACP client, its journal and
  the authority a session is given.
- [`docs/backend/mcp-http.md`](../backend/mcp-http.md) — how an external agent
  drives TUICommander terminals, which is the path ego uses.
- [`docs/backend/pty.md`](../backend/pty.md) — PTY lifecycle, OSC 133, TUI
  detection, silence-based idle.

Pending permissions and ego notice cards can alert your phone when the desktop is away. Both share a 30-second limit per conversation; ordinary activity does not send a push.

AI Chat offers **Fork** beside a reply when ego advertises message-point forks. The new tab keeps history through that reply’s successful completed turn; the parent remains open and can keep running. An unfinished or failed turn is not a valid cutoff, and ego reports a refusal without creating a child.

While a turn runs, **Fork conversation** and `/fork` use the last successful completed turn observed on the current connection, never partial output. If no verified cutoff is available (including after a fresh load), select an earlier reply or wait for completion. Agents without message-point fork support still require an idle conversation. Cancellation and failure do not advance the saved cutoff.

Forked AI Chat tabs label inherited history. A separator marks where the child’s own conversation begins, including after loading saved history.

The AI Chat conversation picker groups fork and compaction descendants beneath their ancestors. Deleted immediate parents remain visible as disabled “Deleted conversation” rows.

Closed refusal turns show one plain-text card with the agent’s existing ACP refusal text. A refusal without text shows a generic refusal message.

### Conversation launch options

Use **New conversation with options** beside the `+` button to override the ego profile, workspace or executable for one conversation. Empty fields use Settings defaults. The header shows the resolved values. The conversation keeps these values and its peer identity after a restart; other chats keep their existing launch configuration. The plain `+` action creates a chat with the global defaults.

A custom conversation runs its own ego ACP process. Its mail identity is separate from daily chats, even when both use the same workspace.

When you scroll up and more conversation content arrives, **New text below** appears as a compact badge floating at the bottom-right of the transcript, above the composer, without reserving a row. Select it to return to the bottom and resume following. Reaching the bottom by hand clears it too. Search jumps do not show the badge until later content arrives. Disable **New text indicator** in **Settings → Appearance → Chat**, or mobile Settings. This preference is saved on the current client and applies to terminal Chat too.

AI Chat replies use plain chat prose without the Terminal Chat answer rail. Chat hides `💬` answer markers in assistant prose, even in the middle of a line, and omits them from copied assistant messages. Markers in user text, code, and Markdown blockquotes stay visible.

Use **Pin repository** beside the composer to keep that conversation's repository context while you navigate elsewhere. **Pinned repository** identifies the frozen context. Unpin to follow the repository on screen again. The name uses the repository or group color, with the normal light-theme text adjustment. This does not move or filter conversation tabs. The existing pin icon still parks your draft; it is a separate action.

Middle-click a conversation tab to close it through the same path as its close button. The last conversation tab stays open. Press Escape from the composer or transcript to stop a running turn without clearing your draft. When Find is open, Escape closes Find first, including when focus has moved back to the composer. Desktop Stop and Send stay at the bottom of the input without growing with it. Park remains in the card header.

Repository names in linked worktree contexts use the registered parent repository color, including its inherited group color. Pinning a worktree keeps that color while you browse another repository.

## Telegram replies

After Telegram is configured in Settings, allowlisted phone text reaches the
latest-connected live AI Chat agent when no agent has explicitly registered.
With several live chats, connection order determines the fallback, not the
selected tab. An agent can call `telegram register` to take over the channel;
that registration has priority until it ends or another agent replaces it.
With no registered agent and no live AI Chat, your message goes to the last agent
that wrote to you. If that agent is closed, TUIC keeps the message and delivers it
when the agent returns or another agent registers.
Registration lasts only while its MCP identity remains live. No PTY is needed.
Incoming phone text arrives through the normal peer inbox and TUIC wakes an idle
conversation. The no-agent reply appears only when neither a registered agent
nor a live AI Chat agent is available.

The phone shows a receipt reaction, then a working reaction once the mail is
read and a new turn starts. Assistant message chunks stream into the ephemeral
Telegram preview; thought chunks and tool arguments do not. Permissions show a
waiting reaction and ask you to respond in TUICommander. The preview is never
approval to publish anything.

`telegram begin` is optional. `telegram finish` supplies the exact final phone
answer and remains valid after the preview ends. If a turn started by TUIC's
peer-mail wake settles without finish, TUIC sends that turn's assistant text
once. Turns started from an unrelated conversation prompt do not auto-publish.
A failed turn sends one safe stopped notice. Stop on the phone targets only the
captured turn; a queued Stop does not interrupt unrelated work.

## Settings MCP startup boundary

The Settings owner can read and edit the configured Ego model/perimeter and base provider-auth configuration, with owner revisions and next-session effects. The AI Chat Settings button still opens the human login workflow. A schema-only assistant can also request typed `begin_login` and `login_status` from the configured Ego owner; you complete the exchange in its terminal. Terminal exit is not success: the owner reads credential presence, then the assistant refreshes provider state. Missing binary/capability is not permission to use a different executable or PTY fallback for ACP. See [startup workflows](../backend/settings-startup.md#ego).

### Discuss a Markdown selection

With a conversation open in AI Chat, select text in a Markdown file and choose **Send to AI Chat** beside the comment action. TUIC appends the file path, original source line range and quoted selected text to that conversation’s draft, then focuses the composer. It preserves your existing draft and attachments and does not send a message. This action is also available in the mobile Files Markdown view after you open a chat conversation.

Selections can include inline links and adjacent punctuation. Link destinations and reference identifiers do not count as visible occurrences when locating the source lines.

### Development backend mismatch

When a development frontend calls a command missing from the running backend,
AI Chat explains the **Backend/frontend version mismatch** instead of offering
Retry. Restart `make dev` (or `pnpm tauri dev`) when you are ready to end the
current backend session. Reloading the frontend does not rebuild the backend.
Release and remote-owner errors keep their existing recovery controls.

## Dictation in a detached chat

The detached AI Chat window owns its dictation input. Focus that window and hold
its configured push-to-talk key. On macOS, Fn starts in the focused chat window;
releasing it still stops that recording if focus moves away. The transcript goes
to the input and selection captured at recording start, not to the main window.
If the chat transcript has focus, dictation targets that window's composer.

AI Chat dictation inserts a draft for review. It does not submit the draft. If
the captured input is removed or edited before transcription completes, the
transcript is retained in Messages instead of overwriting the new draft. If the
model is missing, the setup action opens Voice settings in the main window.

## Confirm a detected ego executable

If no ego executable is configured, opening AI Chat checks the host's agent detection.
When it finds ego, the panel shows its path and **Use this**. Select **Use this** to
save that path through the normal settings writer and activate AI Chat. Detection
never saves a path automatically and never replaces a configured executable.
**Configure ego** still opens manual setup. If detection finds nothing or fails,
the existing inactive message and manual setup action remain available.

## Hands-free voice

Settings → Voice → Hands-free conversation lists attached AI Chat sessions in the Target picker, including sessions in detached panels. Select a chat and start the conversation to submit speech as normal ACP prompts and allow replies through the voice tool. Closing or leaving the selected chat releases its voice binding.

## Master prompt

Settings → AI → AI Chat → Chat behavior has a multiline **Master prompt** field.
It adds instructions to new conversations, including those started with **New chat tab**, without replacing TUIC launch rules. Empty
means no extra user instructions. The limit is 8192 UTF-8 bytes. Existing conversations
keep their saved instructions, also after reopening. Smart Prompts, PR reviews,
changelog generation and story drafting do not use this field. Do not use it to store secrets.

The built-in instructions ask AI Chat to answer and plan in the conversation. For repository changes, they prefer a visible TUICommander agent and ask the chat to identify the actual delegate. Parallel work can have a named lead; the prompt does not grant a host role or create a link where no session exists. Expand **Built-in instructions** in Settings to read the exact text.

The host also tells attended AI Chat sessions that fenced `mermaid` code blocks render as diagrams. When a diagram helps explain architecture, flows or relationships, the agent is asked to prefer Mermaid over ASCII. Diagrams are not required. This guidance applies with an empty or custom master prompt and when a saved conversation starts a new process. It does not consume the user prompt limit or reach unattended tasks.

The same defaults ask the agent to put numbers that compare three or more values in a fenced `chart` block: a title, then one `label  bar  number` row per item, or a header row and number columns for several series or a `chart line` trend. The bot engagement contracts carry the same rule. Chat, the Markdown tab and mobile draw a `chart` block as a chart once its fence closes, from the numbers, not the bars. A block that does not fit the format stays a code block.

### Result files

Selected workspace files appear beneath a reply. **Open** uses the app’s file viewer. In the web app, PDFs use the browser’s PDF viewer when supported. **Save as…** opens the desktop picker or downloads through your browser. Browser downloads and PDF previews are limited to 64 MiB. If the file is removed, its name remains in the reply and the card says **No longer available**. To select a result, the agent can put its absolute workspace path alone inside a fenced `chat-file` block.

### Images in replies

Ask the agent to show a screenshot next to its explanation. Selected images appear where the answer refers to them; other captures stay with their tool calls. Click, tap or press Enter on the image to enlarge it. Use **Open original** for a separate view, or **Back** or Escape to return. **Open source** appears only for an available image with a source link.

If an image is unavailable, the caption and known source remain in the reply. A standalone image marker without retained image data displays an unavailable message instead of opening a file. A **Review screenshot** request lets you record **Reviewed** or **Needs changes**, even if a missing image prevents approval. The outcome stays with that request when you reopen the same conversation on this device. It is not sent to the agent.

For agents: place a fenced `chat-image` block containing one JSON object at the desired position. Supply a `caption` and an absolute raster `path` in a registered workspace. `source` and HTTP(S) `sourceUrl` are optional; add a unique `reviewId` within the reply only when asking for a review. External image URLs are not loaded by this block.

### Path-based image previews

Messages with `[image: /absolute/path.png]` attachments show framed previews above the text in Pending bubbles, session Chat, AI Chat and queue lists. One image uses one frame. Two images sit side by side. Three or more use a two-column grid. The marker is hidden from the displayed text. If the image cannot be read, its frame shows **Image unavailable**. Copy and reply actions keep the original attachment paths. Native image placeholders without a file path keep their attachment labels.

Native choice answers on desktop and phone are bound to the opened dialog, even when the next dialog has the same title and choices. Cursor movement and repaint of an open dialog keep its identity. If the question changes before a write reaches the host, the answer is refused with “The question changed. Answer the new one.” On the phone, text that you began to type before the open question appeared is not sent; the text stays and the message is “This text was not typed for the open question. Edit it or choose an option.” The existing session update shows the current choice.
