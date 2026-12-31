# Automations

The backend automation runtime starts on desktop and headless hosts. It records
precheck decisions before launching the saved agent profile with the literal
prompt. Precheck output is saved in history. It is not added to the prompt unless
the definition opts in with `precheck.inject_output: true`.
Recurring cron definitions dispatch once per due occurrence and Run Now works for
them. Overlap `skip` still refuses an occurrence while the previous run is open.

Open the command palette and select **Automations**. This dialog manages runs
on this machine. It does not dispatch onto a different saved remote connection.

Select **New automation**, enter a name, repository path, select a saved run config
and enter a literal prompt. Choose an existing checkout or a new worktree
per run with a base branch. The agent uses its run config's permissions.

Saved run configurations are validated against the same named-profile lookup used
by the runner. Names are case-insensitive; a bare agent type such as `claude`
is not a saved profile unless a profile has that name. Create, definition
updates and re-enabling reject an unresolved name with a repair hint listing
valid saved profiles. Existing list rows retain invalid definitions, but expose
`run_config_error` and return `next_run_ms: null` until repaired. A profile can
be removed after saving; launch checks it again and records a failed run.

On desktop startup, backend validation reports unresolved definitions in the
Messages bell without opening Runs. Renaming or deleting a profile triggers the
same check as soon as its settings save completes. **Fix** opens the current
definition and focuses the profile picker. Select a saved profile and **Save**;
TUIC never substitutes an agent default or starts a replacement run automatically.

Choose Hourly, Daily, Weekdays or Weekly, set the time controls and select
**Apply cadence**. The backend converts the cadence to cron. You can also edit a
five-field cron expression directly. For a one-time run, choose **Once** and
enter **Once local time** in the named timezone. The backend resolves the
instant; the browser does not convert it through your browser timezone.
A completed one-time occurrence stays visible without another next run. Enter an IANA timezone such as
`Europe/Madrid` and select **Preview schedule**. An empty creation zone resolves
to the backend's local zone. Preview shows backend occurrences in that named
zone. The backend validates schedules and handles daylight-saving transitions.

Set a maximum duration and catch-up grace in seconds. Overlap always skips an
occurrence while a previous run remains open. An optional precheck runs before
scheduled launches: exit 0 allows the agent to run; other exits skip quietly.
Save the definition before running it.

To pass what the precheck found to the agent, enable **Include precheck stdout in
the agent prompt** in the Precheck section and save. The checkbox starts off and
can be changed for each definition. Turning the precheck off and on resets consent.
The same setting is `inject_output: true` in the precheck object through the
definition API or MCP, for example:

```json
{"command":"git status --short","timeout_secs":30,"inject_output":true}
```

The flag defaults to false. A successful scheduled precheck adds stdout before
the unchanged prompt in a `<precheck-output untrusted="true">` block, labeled as
data rather than instructions. XML delimiters are escaped. The escaped stdout
payload is capped at 16 KiB on character boundaries; `[output truncated]` marks
omitted data. Framing and this marker are outside the payload budget. stderr is
never included. Empty stdout, refused checks, absent checks and Run Now bypasses
do not add context. Run history includes `precheck_context.injected` and `bytes`
for the prepared launch prompt; bytes counts escaped stdout only, not framing
or the marker. A failed launch can retain this preparation receipt.

**Pause** stops scheduled launches; **Resume** enables them. **Run now** works
while paused, bypasses precheck, obeys capacity and overlap, and leaves the
scheduled cursor unchanged. A skip receipt is shown as a skip, not as a launch.
The list groups automations by health: **Needs attention**, **Overdue**, **Healthy**,
and **Paused**, with counts and a strip of up to seven recorded outcomes, newest first.
Select an automation to see its recent runs. The latest failed run appears in a
highlighted panel above the compact history table. Each history row retains its
automation name and cause-targeted **Fix** action; the opened row is highlighted. Repair actions wrap to fit a
phone screen. **Edit** opens its settings.
Each run shows the automation name, readable outcome and a plain explanation.
On mobile, tapping an automation in **Needs you** opens the same saved run detail
from any screen.
One **Fix** action opens the relevant run configuration, maximum duration, precheck
repository, or schedule control. When the cause needs investigation, Fix opens the owning
live session or the saved output and technical error instead. Deleted automations
never offer Fix, Retry, or a settings editor. On a phone, choose an automation from
the list to open its detail, and use **Back to automations** to return. Fix does not retry or save changes automatically. **Delete** asks for confirmation and keeps saved history.

Errors stay visible and failed saves retain the draft. **Refresh** retries a
failed list load. Escape closes the dialog and Tab stays inside it.

## Needs-you and failure notices

When the agent reports that its login is unavailable, the run stops and fails
before its maximum duration. The notice names the saved profile, for example
`Login unavailable for saved profile 'Work'. Sign in with that profile, then retry`.
TUICommander does not sign in, retry the run or change a credential. This works for
Claude, Codex and ego. An ego login that expires during a run can still wait. Claude needs its native status signals. A run without the
signal, or with another agent, ends as before, at the latest at its maximum duration.

When a provider error ends the turn of a Claude or Grok agent, the run also stops and
fails, with the error kind of the agent as its reason, for example
`The agent ended its turn with an error: rate_limit`. Grok gives no kind, so its reason
is `unknown`. While TUICommander has a retry due for the error, the run stays open.

Desktop and phone **Needs you** notices have the compact actions **Retry** and
**Dismiss**. A small × marks a notice that you can dismiss. On the desktop it becomes
the **Dismiss** button when the pointer or the keyboard focus is on the row; on the
phone, tap the ×. The desktop also shows the last successful run. Retry uses Run Now.
Dismiss hides only the displayed run's current attention state; it does not delete
the run or its history, pause the automation, or hide later failures. A newer run
supersedes it. Other open clients refresh after a successful dismissal.
**Trigger error** means that the automation could not launch its agent, bot or
workflow. **Run failed** and **Run timed out** mean that the launch succeeded and the
run then failed or reached its maximum duration. A run that waits for your answer has
no notice of its own: the question of its agent, bot or workflow is the one item.
The time on a notice is the saved time when the run failed or timed out. A reload or another device shows the same time.
Dismissed, replaced and deleted-definition failures leave the Inbox too. Run history is unchanged.

An agent-created run that ends `unknown` (for example the agent went idle after a provider error) sends the creator one `automation_run_unknown` message with `run_id`, `session_id` (the session to resume) and `last_error` (the last output line mentioning an error).

A failed agent-created run also sends one `automation_run_failed` inbox message
to its recorded creator, including the run id, definition id and failure reason.
This includes failures before a session or task exists and does not depend on
sound preferences. Mail uses the normal payload-free peer wake route. The
recipient must still be registered; acceptance means queued, not read. The
durable owner-channel claim prevents duplicate or restart replay. Definitions
created by HTTP/IPC without a creator still use the bell and configured alerts.

Open a live workflow question from **Agents → Needs you** in the sidebar. For
history, open the toolbar bell and select **Workflows** to find run events,
including outcomes after the creator session closes. Select the event to open
the saved run, including its status, output and owning session. Editing uses the current saved definition, not the historical run snapshot.
Opening a run automatically shows its saved detail, name and repository above the history. The complete history loads in newest-first order, with the opened run highlighted in its original chronological position. Refresh reloads the opened run status and full saved output while keeping its detail visible.
The run stays available after its definition is deleted, with a read-only history notice and no definition editor. **Open owning
session** is disabled when the session no longer has a terminal tab.

Native alerts use **Notifications** → **Enabled** and the existing **Question**
or **Error** preference. Web Push also requires its existing service opt-in and
a subscribed device. Push opens the owning mobile session when one exists;
the message names the saved run. Telegram uses only the owning agent's existing
registration and allowlisted destination. Automations never register an agent
or select another conversation on its behalf. Without a matching registration,
Telegram remains quiet.

Each run/status/channel is claimed in SQLite before delivery. Repeated awaiting
signals, reconnects and restarts do not replay notices. `needs_you` is announced
at most once per run per channel, even if that run resumes and blocks again.
Precheck skips, success, unknown, interrupted and timeout outcomes stay in history
without these alerts. A failed or ambiguous send never changes execution status
or saved output. Delivery acceptance does not prove a notification appeared on
a device. Reconnecting does not replay alerts, but you can still inspect the
bell's retained timeline or open **Runs** for the saved output. On non-macOS
desktop platforms native alerts do not support click navigation; use the bell.

## Run history and saved output

The dialog addresses the daemon that owns the active repository when you open it (or this machine for a local repository). Switch repository and reopen to view another owner. Select **Runs** to view all persisted runs, including runs of deleted automations. The 24h and 7d counts come from the backend and use elapsed UTC windows, not local calendar days. Identical failures (same definition, repository, profile and reason) share one row
with an occurrence count and the newest run as representative. **Fix** opens the
saved definition's profile picker, not an editable copy of historical settings.
Deleted definitions retain read-only history. **Previous runs** and **Next runs**
page through grouped rows; summaries still count individual runs. Each row retains its original automation name, repository and status. `needs_you`, `unknown` and `interrupted` are distinct; none implies success.

**View run** focuses the owning live terminal when it is present in this client. If the terminal is absent, suspended, exited or belongs to another daemon, the dialog shows saved stdout/stderr, truncation warnings, the recorded workspace and run configuration. A missing or removed workspace is not recreated. Viewing a run never starts another run. History and output retention remain backend-controlled. New PTY run snapshots save plain text from the session’s existing rendered terminal grid, including retained scrollback and the current screen. Cursor repaints replace earlier spinner frames instead of saving them as output. The newest 256 KiB of UTF-8 text is kept, so a long log does not discard the final report. Plain-command stdout capture is unchanged. Older saved output is not rewritten.

Agents and scripts can use MCP `automations` or `tuic automations '<action JSON>'`
for the same operations. List returns definition rows with next-run/last-status
metadata; create/update return the saved definition. Agent-created definitions
record the bound session. See the CLI guide for examples and the HTTP API
Automations table for fields.

In **Runs**, select **Inspect worktree cleanup** for a run that created a worktree. Review its recorded path and safety result, then select **Remove safe worktree and branch**. Cleanup retains the saved report and run provenance. Open runs, existing repositories, dirty or unmerged work, missing required archives, locked worktrees and live sessions are preserved. A stale preview cannot authorize unsafe removal.
### Built-in automation templates

New automation drafts offer weekday repository audit, release readiness, daily
change review and hourly maintenance review templates. Enter the repository and
run config, then select **Apply template**. Rust supplies the literal prompt,
cadence, limits and zone (the backend host's local IANA zone unless selected).
Review and edit the draft, then select **Save**. Templates start paused; applying
one never persists a definition or starts a run. **Resume** is a separate action.
Templates use the existing checkout with no precheck and do not change agent
permissions. Recurring cadence previews retain the existing runtime limitations.

### Reading the Automations dialog

Search for **Automations**, **scheduler** or **schedule** in the command palette to open the dialog.

Definition cards show a short repository name; hover it for the full path. Daily, weekly, hourly and every-N-minute schedules have plain-language labels. Other expressions retain their cron text. Next-run times come from the backend and use the definition's timezone.

Use Left/Right or Home/End on the Definitions and Runs tabs. New automation, Refresh and search share a toolbar. The dialog opens the first automation unless a specific definition, run or new draft is already requested. Refresh does not replace unsaved edits.

### Ask an agent to schedule a one-time check

A bound agent can call `automations` once with
`{"action":"create","definition":{"name":"Recheck","prompt":"Check again","in_secs":3600,"run_config":"Your saved profile"}}`.
The host uses its own clock and this caller's repository. Specify the actual
saved agent profile in `run_config`; the host does not infer an account/model
profile from agent type. It returns the saved schedule and next-run timestamp;
no clock or list lookup is needed. Retrying the identical request from the same
caller returns the original reminder without resetting its delay. Supply a new
explicit id to schedule a separate identical reminder. Elapsed delays remain
exact across daylight-saving changes.

### Manual configuration edits

You can edit the selected instance's `automations.json` with an external editor.
Reads and edits reject incomplete or invalid documents without renaming or
replacing them. If a read overlaps an in-place save, it can report an error;
after the save finishes, Refresh or the next runtime tick reads the completed
file. A genuinely invalid document continues to report an error until you repair
it. TUIC does not replace it with an empty configuration.

## Returned issues and requirements changes

Intake polls fetch each issue's body and keep only a digest of its title and body.
A triage verdict is published only if the issue still has that digest; an edit after
admission retires the verdict without writing anything. An issue returned by triage
(rejected or needs input) is admitted once more, as the next generation, when it
still carries the intake label and its digest differs from the returned one.
Removing and re-adding the label alone changes nothing. A triage policy with
`needs_input_comment: true` posts one question comment for a needs-input verdict;
without it, needs-input still writes nothing.

### Close completed run tabs

Set `close_on_finish: true` on an automation definition, or select **Close the run
tab after confirmed completion** in the Automations editor. The optional boolean
defaults to `false`. Create and update accept the same field over MCP, HTTP and
desktop IPC, and store it in `automations.json` and the immutable run snapshot.

A run of an agent is `completed` when the agent reports `done`, its process ends with
exit code 0, or it ends its turn without a report. A turn counts as ended after 15
seconds without a new turn; the run changes at the next check, at most 30 seconds later.
The run stays open while the agent asks a question, runs background work (for Claude also
a background subagent), has queued input or unread agent mail, or still has a live child
agent. A refused turn is not an end. A question that the agent reported as blocked stays
open after its turn ends, until your answer reaches the agent. Mail from other agents still
wakes it meanwhile and does not close the question. Your answer to a permission dialog does
not close it either.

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

The close also waits while you have an unsent draft in the terminal of the run. The run
itself is already completed.

## Timezone selection

The Timezone dropdown filters zone names while open. It includes the names accepted
by the backend, including aliases and fixed-offset zones. New automations select
the host-local zone returned by schedule preview, not the browser zone. A saved
zone outside the list remains selected until you choose another zone.

In the definitions list, upcoming times use the schedule’s time zone. The last run distinguishes skipped and failed runs from successful runs that do not send a completion notification. Output is saved with the run; channels are shown only when notification delivery is confirmed. **Open run** opens the saved run without executing it again.

## Bot and Workflow targets

To change the workflow itself, ask a project agent to [propose draft edits](../guides/workflow-engagement.md#conversational-drafts). Review the routes and warnings before saving. Saving a draft does not publish it, change the selected revision or start a run.

The target picker reuses this panel for Agent, Bot and published Workflow runs.
Old definitions without a target remain Agent definitions. Bot targets use the
bot's saved session configuration; Workflow targets use the selected publication
revision, JSON inputs and optional JSON subject. These targets require an existing
workspace and cannot close a terminal on completion. Workflow prechecks cannot
inject text into structured inputs. All targets use the same admission, precheck,
schedule, duration limit and run history. The Bot menu opens a filtered view of
this panel. Opening a definition keeps the bot filter.

The editor checks workflow inputs and the optional subject separately. Fix each JSON error in its own field. If TUIC temporarily cannot read the bot turn or workflow run, the automation stays open until TUIC can confirm the outcome.

The local webhook `POST /agent/webhook/automation:<id>` starts an enabled saved
definition. The body does not replace its saved inputs.

Saved Workflow start and cancellation retain Owner backend provenance, as
existing local workflow triggers do. The saved definition still owns the
publication and structured inputs; webhook data cannot choose a caller. Failures appear in the shared Needs-you queue; Retry uses Run Now.

### Remote HTTPS webhooks (2.1.6)

Remote ingress is off for every definition until explicitly enabled. It reuses
an existing HTTPS-enabled remote-access listener; it opens no port and does not
enable Remote Access. The local `/agent/webhook/automation:<id>` is unchanged.
There is no new UI setting: use the existing Automations API, IPC, MCP or CLI.

- `{"action":"webhook","id":"my-hook"}` inspects `enabled` and `last_sequence`.
- `{"action":"webhook","id":"my-hook","enabled":true}` enables the hook and
  returns its generated `secret` once. Repeating this action rotates the secret
  and resets the sequence. Keep the secret in the sender's secret configuration.
- `{"action":"webhook","id":"my-hook","enabled":false}` disables the hook.
  Deleting the Automation also removes its webhook credential and sequence.

Deliver UTF-8 bytes to `POST /automations/webhooks/{id}` over direct HTTPS.
This one endpoint uses its webhook signature instead of the app password; it
cannot change the saved definition or select another target. The regular
configuration API still requires the app's normal access. A paused Automation
refuses deliveries even when its webhook is enabled.

Send `X-TUIC-Sequence`, a positive signed-64-bit integer that strictly increases
for this hook, and `X-TUIC-Signature`, standard Base64 of HMAC-SHA256 using the
returned secret's UTF-8 bytes. Sign these exact UTF-8 bytes, without a final newline:

```text
<decoded automation id>\n<sequence header>\n<request body>
```

For example, the sender can calculate the header with Python's standard library
(`body` is the exact byte string it will send, and `sequence` is a string):

```python
import base64, hashlib, hmac
message = automation_id.encode() + b"\n" + sequence.encode() + b"\n" + body
signature = base64.b64encode(hmac.digest(secret.encode(), message, hashlib.sha256)).decode()
```

The persisted high-water sequence rejects equal or older deliveries, including
across restarts. Serialize deliveries from one sender: an out-of-order lower
sequence is rejected, not queued. A valid signature consumes its sequence before
dispatch, including an overlap skip, launch failure or unavailable executor;
retrying the same request never starts it again. Decide whether to send a new
sequence from the saved run history, rather than automatically retrying uncertain
outcomes. No event queue, retry worker or time-window cache is added.

The returned run is the ordinary Automation run snapshot. HTTP refusals are
`426` for non-HTTPS (forwarded headers are not trusted), `404` for an unknown or
disabled hook, `403` for a paused Automation, `401` for an invalid signature or
sequence, `409` for a consumed sequence, and `503` for unavailable dispatch.
Existing request body and response-time limits apply.

Agent and Bot prompts append the escaped payload inside an explicitly untrusted
data block, after the saved task. Control characters except LF and TAB become
U+FFFD replacement characters, preventing terminal escapes or CR from breaking
the managed agent's bracketed paste. The payload is retained in the run's trigger
snapshot under the existing history policy. It never replaces the saved prompt,
run configuration, repository or target. As with the local webhook, Workflow
saved structured inputs remain unchanged: the remote body is not mapped to
Workflow inputs.

The checks prevent concrete failures only: signatures prevent unauthorized
starts/body substitution; the high-water sequence prevents repeated starts from
captured deliveries; HTTPS prevents credential/data disclosure in transit;
escaping and data framing keep payload text out of the instruction channel.
Framing is not a guarantee of model obedience.

Deleting an automation removes its failure from **Needs you**, including Retry. Its saved runs remain readable in run history.
