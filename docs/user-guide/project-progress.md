# Project Progress

Progress answers one question: **what happened in this terminal while I was not
watching?**

It is a journal. Entries are appended, never edited. You read it, and you delete
what you do not want to keep. There is nothing else to operate.

## What lands in the journal

Seven kinds of entry. The list shows `done`, `blocked`, `question` and
`answer` by default; the **Activity** toggle adds the host trace (`intent`,
`delegated`, `message`), which the Flow view always draws.

| Kind | Written by | Meaning |
|---|---|---|
| `done` | the agent | The work an `intent:` announced is finished. |
| `blocked` | the agent | The agent stops and waits for you, because it cannot continue without you. |
| `intent` | TUICommander | The agent said what it was starting. Recorded from its `intent:` marker. |
| `delegated` | TUICommander | The agent started another agent with `agent action=spawn`. The text is the task it handed over. |
| `message` | TUICommander | The agent sent another agent a message with `agent action=send`. |
| `question` | TUICommander | You asked the agent: a side question from the journal (step `side`), or a direct question captured from the terminal (step `direct`). |
| `answer` | TUICommander | The answer, its step the classification (`answer`, `action`, `unknown`) or `failed`/`cancelled`. **Thread** opens the full texts inline. |

The **Inbox** in the sidebar shows completed work, answers, messages for you and the results of answered yes/no questions. It excludes messages between agents and your outgoing discussion prompts. Opening the Progress dialog does not clear Inbox dots.

In **To read**, focus a report row and use **Arrow Up/Down** to move between rows, or **Home/End** to reach the first or last row.

## Side questions

With a terminal selected, the box above the list asks the agent a question
without interrupting it (`Cmd+Alt+Q` opens Progress there with the box
focused). TUIC answers it in a read-only fork of the agent's session that
reuses the session's prompt cache; follow-ups in the thread continue the same
fork. A question you type to a Claude agent directly in its terminal, ending
with `?`, is filed with its final answer when the turn ends. **All projects**
lists every project's entries under Today, Yesterday and date headings, with
kind tabs (All, Blocked, Questions, Done, Answers) and an **Unread only** filter
in the toolbar; each row names the project and agent, shows two lines of text
and marks unread entries with a dot. A click opens the project and its terminal.

A `delegated` or `message` entry keeps its text redacted and cut to 500
characters. Status mail that TUICommander sends on an agent's behalf is not
recorded.

`intent` is the reliability floor. An agent's obligation to report sits in the
`initialize` blob it read hours ago, but its `intent:` marker fires at the start
of every task — so even an agent that never calls the tool leaves a trail of
what it set out to do. An agent cannot write an `intent` entry itself; the
reporting tool refuses that kind.

TUI agents can redraw an intent one word at a time. Progress waits for the
completed line or turn boundary before saving it, so a growing preview appears
as one entry rather than a series of partial entries.
The journal redacts secrets from intents and agent reports before writing them.
Long intents keep their full terminal event, while the stored note is shortened
to 500 characters after redaction.

## How an agent reports

The MCP `progress` tool is for root agents that report to you. Managed child
agents send their final `RESULT` or `BLOCKED` report to the parent agent with
`agent action=send`. A child that calls `progress` receives an error with its
parent's address; it does not create a journal outcome, notification, or waiting
badge. Host-observed intents and agent mail can still appear in the journal.

The MCP `progress` tool uses these fields:

| Field | Required | Limit | Meaning |
|---|---|---|---|
| `type` | yes | `done` or `blocked` | A finished outcome, or a question the agent must stop and wait for |
| `text` | yes | 500 characters | The outcome, or the exact question and what is needed next |
| `step` | no | 80 characters | A free-text display label |
| `question` | no | `{"kind":"yes_no"}` | On `blocked` only; shows Yes/No buttons if the report can be routed back to its author. Omit for free text. |

```json
{"type": "done", "text": "OpenRouter applications can now be identified.", "step": "Shadow AI Detection"}
```

The agent should also reply in chat so you can act without opening the journal.
A `blocked` report marks the agent's tab as waiting for your answer. The mark
clears when you reply in the terminal, by voice or by mail, or when the same terminal
later reports `done` or starts another agent. Work that TUICommander or another agent
starts in that terminal does not clear it, and neither does your answer to an approval
dialog. A progress report never clears a question that the agent shows on its screen.

TUICommander adds the project, the time, the agent's name and the source PTY
when it can identify one. The agent does not supply them.

For a repository on a connected remote machine, Progress commands run on that
machine. Its new entries appear in the local desktop and browser views through
the mirrored `progress-recorded` event.

The receipt is `{"id": <n>}` and nothing more. Each call appends one entry: the
journal does not deduplicate agent reports, because an agent that reported the
same step twice did the work twice, and only you can decide what that means.
Intents are the exception. TUICommander reads them off the screen, and a repaint
of the same `intent:` line is not a new intent, so a repeat of the PTY's
newest intent — same text, same agent — returns that entry instead of adding one.

`step` is a free-text label, not a registered object. Nothing has to be created
in advance, and two agents writing the same label are simply two entries with
the same label.

## Reading it

Open the Progress dialog from the command palette (`progress`), with
`Cmd/Ctrl+Shift+P`, or from **Terminal Progress** in the toolbar bell. The bell
entry remains available when there are no unread updates; its badge counts
entries that arrived since you last opened the dialog.
An outcome toast offers one navigation action. **Go to terminal** opens the
reporting terminal in its workspace whenever that terminal is still open in the
main window and is not the active terminal, including within the current repository.
A terminal detached into a floating window uses the repository fallback instead. A toast
from the active terminal has no navigation action. Without an open reporting
terminal, **Go to repo** appears only for another registered repository; it
selects a surviving terminal in that repository's active workspace, preferring
the last active terminal. If none remains, it shows the empty terminal area.
It never selects an unregistered repository or keeps another repository's
Session Chat or composer active. The close button and a click on the toast body
close it without changing the current repository or terminal. Use the navigation action to jump.

The dialog opens on the active PTY, newest first. The selector switches to
another PTY in the project or **All repo**, which combines their histories.
List opens with the newest 100 entries or fewer. Scroll to **Load older** to
append the next page. Changing the project, terminal or **Blocked only** filter
starts again at the newest page. A live update or deletion also refreshes the
newest page. Older-page failures keep the entries already loaded and can be
retried. The same paging applies on desktop and mobile.
The mobile header identifies the project in its project selector, without a
second project-name subtitle. If the project selector is unavailable, the
subtitle identifies the selected project instead. In the mobile Progress tab,
a long entry initially shows about four lines;
tap **More** to read it all and **Less** to collapse it again.
Closed PTYs with saved entries remain selectable. A PTY with no entries has an
empty view; it does not inherit another PTY's work. Entries recorded before
terminal identity was stored, and direct local reports with no PTY binding,
appear in **All repo** as **Terminal unknown**. They are never assigned by guess.

Each PTY and **All repo** has its own last-visit divider. The divider stays
fixed while you read a view; switching views loads that view's mark. Closing
the dialog marks every view you visited during that opening.

On desktop, the dialog header holds the title, the project and the
**List | Flow | All projects** switch; the terminal selector and the filters sit
on a second toolbar row. Blocked entries carry a red edge and questions a yellow
one, every kind icon sits in a tinted square, and `intent` entries are muted,
because they describe what an agent started rather than a result. Mobile keeps
summary text in the primary foreground, with status colour in the icon and
label. A checkbox narrows the list to blocked entries only. A row can be deleted, and deletion is permanent.

On a phone, Progress defaults to Started (intent), Done, and Blocked entries. The backend filters before paging, so messages do not leave short pages. Open **Filters** to select a terminal, show only blocked entries, or include **Messages and delegations**. **Flow** keeps all hand-offs regardless of the list filter. Each card shows the status, time, regular-weight summary and one agent identity. **Entry actions** opens the step, terminal, recipient and Delete action. Long summaries retain **More/Less**, and **Load older** reads the next page.

### The Flow view

**List | Flow** in the dialog header switches to a sequence diagram of the same
journal. Each terminal is a column, and so is each Claude subagent of an open
terminal. A Codex or ego terminal adds a Running column for each native child
it reports live; that column has no arrows and goes away when the child stops
or the lead's turn is cleared. Rows run from oldest at the top to newest at the bottom; there is no
time scale.

- A delegation is an arrow from the parent to the child, labelled with the task.
- A child's `done` (green) or `blocked` (red) is an arrow back to its parent.
- A message is an arrow from sender to recipient.
- An interrupted subagent has no final report arrow.
- A subagent's task (dashed) and its final report are arrows between it and its
  terminal.
- An `intent` is a muted note on its own column, and the newest one is also
  shown under the column's name.

Click a label to read all of it. A journal text opens in place; a subagent's
full prompt or report is fetched when you click, with secrets redacted. **All
repo** shows every terminal. One terminal shows itself, the terminal that
started it, and the terminals it started. A closed terminal keeps its column,
but its subagents disappear with it, because TUICommander can only find their
transcripts while the agent runs.

There is no export, no pause, no clear and no correction. An entry is appended
once, and it is either there or deleted.

## Muting popups

Select **Mute** on a completion popup to hide completion popups for the current
app session, across all repositories and terminals. Existing and queued completion
cards close too. Entries are still collected, counted in Terminal Progress, and
shown in the journal. Open **Terminal Progress** to see the muted state and select
**Unmute**. The next completion report can show a popup again; old reports are not
replayed. Restarting the app also restores popups. In a browser, the mute belongs
to that page and resets on reload; it is not saved or shared with other clients.

**Blocked reports keep their warning popup**, because the agent is waiting for
your answer. Muting completion cards does not change collection settings or
native OS notification preferences.

## Turning it off

**Settings → Agents → Collect project progress** turns collection off for every
agent. The `progress` tool then disappears from every agent's tool list, and no
`intent:` marker is recorded.

Each agent also has its own **Collect progress** toggle in its expanded settings
card. Off there keeps that one agent out of the journal while the rest keep
reporting. The global switch wins: off globally means off everywhere.

## Where it is stored

One SQLite database, `progress.sqlite3`, in TUICommander's configuration
directory, with the project and nullable PTY ID as columns. **Nothing is written inside your
repositories** — no `.tuic` directory, nothing for Git to ignore, nothing for a
file watcher to react to.

A worktree's entries are filed under its parent project, so switching between a
repository and its worktrees shows one history rather than several. A linked
checkout registered as a separate repository still shares that history when its
workspace has no explicit parent project. A registered submodule keeps its own
checkout's history; its Git administration directory is not a project owner.

An agent running in a directory that belongs to no registered repository writes
nothing. There is no project to file the entry under, and the repository you
happen to be looking at is not the answer.

Flow refreshes cache subagent metadata by modification time and file size.
Unchanged metadata is not reopened; transcript byte cursors continue to read
appended complete rows. Metadata and transcript caches expire after ten minutes
without use.

Claude Discussion forks and Flow subagent reads use the running process's exact
PID-to-session registry binding. A newer transcript from another terminal is never
a substitute. If the binding or its transcript is missing, Discussion and Flow
report a missing exact Claude transcript binding instead of showing sibling work
or an unexplained empty result.

### Partial Flow reads

If an open terminal has no exact transcript binding, Flow names that terminal and the reason above the diagram. Only that terminal’s transcript lanes are omitted; journal events and other terminals remain available. A later read failure shows an error above the last loaded diagram. The sidebar keeps its last worker lines and shows the reason in a notification when its flow read fails.

### Ask a side question

Select a live Claude, Codex or ego terminal in Progress to ask about its work. The editor is available on desktop and in the phone Progress tab. Send a question to get an answer from a fork without interrupting the terminal. Closed terminals, unsupported agents and remote terminals show why a side question is unavailable.
