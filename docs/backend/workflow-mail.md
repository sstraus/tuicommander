# Initiating-session workflow mail

Split from [workflows.md](workflows.md).


An accepted agent start retains the verified initiating session privately. A
new pending native operator question or transition from running to a terminal
state records one mail intent in the same transaction as the event. The intent
references the event by `(run_id, event_sequence)` and uses the session on the
run; it does not copy the question body or accept a recipient from the request.
Starts with no associated agent, exact command retries, and replay do not create
additional intents. Existing events are not backfilled.

The daemon's workflow owner scans unsettled intents on acquisition and on
new intent commits. A single worker handles bounded batches off the async
executor. It renders from retained events and rechecks that the same question
is still pending and unexpired before attempting mail acceptance. A storage
failure gets two delayed retries per pass; if those fail, the intent stays
pending for the next new intent or owner acquisition. This does not poll an idle
mail journal or change workflow status or the existing mobile push path.

The journal-only port `MailSubscriptions::accept_workflow_event` takes the
persisted `(run_id, event_sequence)`, the exact verified initiating session
from the run, and stable rendered content. It returns `Accepted` after the
journal row and receipt commit together; an exact retry returns `Duplicate`
without appending, even after the body has been pruned. Reusing the key with
another recipient or content returns `Conflict`; storage errors are returned
separately and may be retried with the same inputs. This port does not route,
buffer in the live inbox, wake, or mark consumption.

The internal `accept_and_wake_workflow_event` adapter signals durable
subscription waits only after fresh acceptance. It may also submit one
payload-free pointer to the exact registered identity's ready managed PTY.
The pointer names `agent action=inbox subscription_id=workflow` (subscribe
first if needed). For a recipient without a live PTY, acceptance also inserts
that same message with the same ID into the transient inbox, without appending
a second journal row. Normal inbox reads, active waits, and ACP inbox resources
therefore see the same copy. Identity repair drops workflow transient copies;
it never hands them to the replacement. Ordinary mail still moves as before.
The durable row and receipt stay pinned to the exact initiating session.
Existing actionable subscriptions on that exact identity can read the journal
row independently. An ordinary managed agent
with a verified live session binding can subscribe with `filter=workflow` and
read, acknowledge, or remove that reader by ID. Only journal rows written by
the workflow mail adapter for runs initiated by that exact session match. An
ordinary reader named `workflow` does not acquire those permissions.

`python3 -B scripts/workflow-e2e/mail_headless.py src-tauri/target/debug/tuic-remote`
checks the root orchestrator path through public MCP and a real managed PTY;
use a `--no-default-features` build of `tuic-remote`. Add `--managed-child`
to require the scoped child to receive and acknowledge both wake events. The smoke runs an isolated daemon and a local
fixture, with no model or desktop session.

The adapter reports `InboxOnly` when no terminal write started, `WakeRouted`
when the terminal submission was written, or `WakeUnknown` when the write was
ambiguous or acceptance was a duplicate. None proves an agent turn started or
that the message was read. Duplicate acceptance never routes again, including
after a crash between durable acceptance and the wake.

The dispatcher settles an intent after acceptance (including a duplicate),
suppression of a stale question, or a non-retryable receipt conflict. Settlement
is bookkeeping, not an inbox acknowledgment. If a crash delays settlement,
replay uses the retained event key and the mail receipt prevents a second direct
PTY submission. The replay restores a missing transient copy only while the row is
after the saved read position. A managed PTY that is busy, unavailable, or not ready at
acceptance gets durable mail only; retrying the same acceptance does not wake
it later. ACP recipients use the transient copy and watcher described below.

At ACP watcher startup, only `kind=workflow` rows after the recipient's saved
position in `workflow_reads` are restored, skipping IDs already in the transient
inbox. The position is a separate table row, not a column of `mail_heads`, so
older builds can keep their positional mail-head inserts. With no saved
position, recovery starts at the present journal end: upgrading does not
replay historical mail. Fresh acceptance initializes that position before
append, so a new completion accepted before startup is not skipped. Snapshot
reads, complete byte pages, active waits, and matching named-reader ACKs advance
the position by the workflow IDs they observe. An unrelated filtered ACK does
not consume a workflow message. Waking does not advance this position; an
accepted wake with unread mail may repeat after restart. Within a connection,
the existing inbox wake debounce suppresses repeats and retries refused busy
wakes after turn settlement. No hidden reader or second cursor is used.
