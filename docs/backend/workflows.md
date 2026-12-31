# Workflow definitions

Agents: read [Engaging TUIC workflows from an agent](../guides/workflow-engagement.md) first.

## Draft proposals

`author` is a neutral action over the existing desktop, HTTP and MCP transports. See [Conversational drafts](../guides/workflow-engagement.md#conversational-drafts). A `definition` base supplies a new neutral `definition`, `name` and optional `editor`. A template base supplies `key` and `name`; an existing draft requires its project-local `id` and `expected_revision`. Apply up to 64 ordered edits:

- `route`: existing `node` and `port`, new `target`.
- `input_default`: `field` and non-null typed `value`; this does not change a run limit.
- `model`: `node`, optional fork `branch`, `profile`, `model`, `effort`.
- `add_instruction`: the same node selector and `text` appended to existing model instructions.

Without `save_digest`, `authored` returns the proposed routes, operations, changes, diagnostics and advisory warnings. A direct worker projection for a verification or review artifact in a graph containing integration is a warning, not a proof of path ordering. Model fields are checked for presence, not provider availability. The digest covers project, base, resulting name, definition, editor metadata, operation requirements and optional target inventory. `requirements` corresponds to `operations` by activity index (null for an unknown descriptor). `target_checked` means only that the supplied `target_operations` inventory was compared by exact namespace, name and version; even an empty inventory is checked. Neither a match nor an absent inventory proves admission, worker availability, identity, permissions or successful execution. It grants no authority. A matching save revalidates the draft, returning `validation` without a write on structural failure, or `authored` with `saved`, `id`, `name`, `revision` and warnings. Revision conflicts require a fresh proposal. No publication, schedule, grant or run is created.

## Graph-first neutral Designer

The production Designer renders `NeutralDefinition.control` as a layered 2D graph.
Catalog descriptors supply activity names, configuration schemas and outcome ports;
neutral controls retain their declared ports. Click-to-connect or the named route
selector updates only one source/port mapping. Selection, fit and zoom are local
presentation state and never alter the definition or editor metadata. Layout is
derived, not persisted and not read by the execution owner.

Typed root input/return forms and mappings operate on the same draft as graph
editing. Preview/retained inspection and advanced definition/trigger authoring are
separate workspaces. All requests still use `workflow_neutral_action`; no IPC,
HTTP or MCP action/schema changes accompany this presentation change. Preview
continues to use backend intent preparation, never a client-side simulator.
See [Designer behavior and boundaries](../frontend/workflow-designer.md).

The internal neutral runtime has a typed HTTP adapter with pinned installed
connector contracts, separate network/write grants and bounded cursor results for
collections. See [HTTP connector contracts](workflow-http-connectors.md). Native
host composes configured families and binds authenticated public callers before
dispatch. Operational cutover remains staged. The installed
[Telegram connector](workflow-telegram-connectors.md) adds typed send/update/reply
operations through the existing worker and durable exact-revision callbacks.

### Provider gateway and workflow connectors

The Jira, GitLab and HTTP connectors send through the plugin egress path of the
[provider gateway](provider-gateway.md). Each call passes
`Declared::workflow(read, caller)` with the caller id `neutral_jira.request`,
`neutral_gitlab.fetch` or `neutral_http.execute`.

- `Declared::workflow` sets `Freshness::Current`. A connector read decides what an effect does next, and reconcile observes a write that just landed, so a read never takes a cached answer: a held bucket or a failed send gives the refusal, not a stored body. A workflow gets no cache benefit from the gateway.
- The gateway still applies the account budget and the failure memory and counts the call in the per-caller metrics. Connector reads are not coalesced.
- HTTP, Jira and GitLab reads retry transport failures, transient HTTP errors and `429` responses within the same claimed effect. There are at most three attempts in a five-minute budget, also bounded by the run deadline. Numeric `Retry-After` seconds delay the next attempt; a hint beyond the budget ends retry instead of sending early. Permanent responses do not retry. Mutations never retry on a generic HTTP status or transport error: these do not prove that no write occurred.
- The HTTP connector accepts a `304` answer to a read as "not changed".
- Native GitHub workflow code uses the GitHub client with `Origin::background("workflow.<module>.<fn>")`. It is the first traffic that the gateway sheds when the quota is low.
- A GitHub read that decides or verifies a write (the PR head before a review, the issue before a comment or label, the review list in reconciliation, the PR read that pins a started run) uses `PrApi::read_current`, which sends with `Freshness::Current`. The gateway cache never answers it, so a head or body that changed after an earlier read is seen before the write.

## Kernel recovery and liveness

The executor retries owner-lock, store-open and recovery-scan failures with a
100-millisecond initial delay, doubling to five seconds. `GET /health` reports
`workflow_executor.state` as `owned`, `standby` or `failed`; failed includes the
latest diagnostic. Standby performs no owner-only background work.

An unbound recovered run keeps its deadline timer. Actor transaction errors retry
with bounded backoff (100 milliseconds to five seconds), capped by the remaining
run duration when readable. A corrupt ledger still requires repair; retry does
not turn unreadable history into a terminal result. The same backoff covers a step
start, a cancellation of a running step and a run-again question that could not be
saved. A step result that could not be saved is kept and saved again with the same
delays; a result that the run rules refuse becomes uncertain at once.
When a step still cannot start after the delay reached five seconds, the run asks the
operator to try again or to abandon the activity; the question names the error. A write
behind an unsettled issue publication is not a failure: it waits without a question and
starts when the publication settles.
Cancellation accepts any
sequence but keeps the original command-id receipt and payload identity checks.
Other commands remain sequence-fenced.

Adapter futures end at the run deadline. Ending a run aborts its active observer
before requesting adapter cancellation; cancellation has a five-second bound.
Dropping a future is not proof that an external operation stopped. Uncertain
mutations retain their existing resource and reconciliation requirements.

Replay verifies stored event hashes, contiguous sequences, command/decision
structure and retained references, then applies the stored decisions. It does
not run today's decision rules against historical commands. New work uses the
current reducer and admission rules; incompatible serialized contracts still
fail decoding rather than being silently reinterpreted.

## Trusted public native starts and answers

Desktop IPC supplies authenticated Owner identity. HTTP supplies Owner only for
loopback or verified user credentials; transport admission alone supplies none.
MCP preserves the actual live managed peer as Agent, including ACP generation
and unsettled-connection checks. Request JSON has no caller or capability field.
The installed host captures the canonical checkout identity before persisting a
new start and binds the same provider before wake. A staged candidate is allowed;
review/commit services still check the exact parent/tree/diff. Coarse agent launch
continues to require a clean baseline. Starts and exact retries serialize through
the existing owner; a retry cannot replace the caller, workspace, captured rights
or check definitions. Missing/revoked backend capability bindings fail closed.

Verification check names come only from a published constant `request.check` on
`native.verification.run` in the retained root/children, resolved by the installed
host. The request can be one constant object or an object binding with a constant
`check` and dynamic `commit`/`tree` from a host artifact receipt. Names supplied
only in start inputs are refused.
The host resolves each name to a command line declared in `.tuic/checks.toml` of
a repository the user has opened in TUICommander (`[[check]]` tables with `id`,
`argv` without a shell, and `timeout_secs`; at most 16). A name the file does not
declare, a project that is not a registered repository, and a damaged file are
refused, and the refusal names the check. No run, publication or caller supplies a
command line. Drafts, publications, starts and check lookup use the same canonical
selected checkout path. A registered task worktree keeps its own policy even
when repository inventory maps its Progress journal to the common checkout;
inventory refresh does not change its publication or keyed-run identity. This
does not register sibling worktrees or allow their check files to supply commands.
Native bindings retain their backend-created Owner or Agent provenance, original
capability ceiling, workspace identity and named checks in `neutral_native_bindings`
in the shared run ledger. The actor restores that record after restart without
another start request. It rechecks current Agent registration and capabilities;
a revoked or absent Agent stays unbound and never becomes Owner. Inspection
reports `progress.binding.state` as `bound` or `unbound`. The record is private
host data, not a workflow input, and is retained only with its run.
A scheduled or GitHub source rebinds its own running runs from the retained
closure once per admission, before its first (non-superseding) pass. A run that
cannot be rebound is logged (`source=workflows`, run id) and stays unbound; it
does not block other runs or any admission of the project. The next admission
retries it. The same holds when a
pending intent waits behind an active run that cannot be read or cancelled: the
intent is logged and skipped, and the other intents of the project still start.
An unavailable host, or a failed read of the trigger store list (active runs or
pending intents), still fails the pass.

Authenticated Owner may answer any bound native run. Agent may answer only its
own run with both captured and current Operator authority. The ledger still
checks the exact effect key, question revision and command sequence. Existing
non-native host answers retain their behavior. HTTP/IPC/MCP wrappers share this
backend boundary; live transport parity and operational cutover require their
separate acceptance evidence.

## Neutral workflow transport (015)

Desktop `workflow_neutral_action {project, action}`, HTTP
`POST /workflows/neutral/action?path=<project>` (body is the action), and MCP
`workflow {"action":"neutral","input":<action>}` call one backend service.
Replies are `{type,value}`. Neutral fields remain snake_case; no transport
converts mapping keys, result casing, unknown data or effect uncertainty.
MCP takes the project from its live managed PTY/ACP binding and requires a local
or authenticated caller. Request fields never grant service authority.

Actions: `catalog`, `templates`, `create_draft`, `list_drafts`, `get_draft`, `update_draft`,
`validate`, `preview`, `publish`, `get_publication`, `clone_publication`,
`save_operation`, `save_preset`, `get_preset`, `start`, `inspect`, `events`,
`cancel`, `answer`, `operator_answer`, `resolve_mutation`, `start_delivery`, `delivery_limit`, `delivery_runs`, `dismiss_ended_run`,
`pr_review_targets`, `start_pr_review`. The MCP input schema derives from the same `NeutralAction`
used by HTTP and desktop. Internal effect observation/completion commands are
not public variants. Neutral triggers remain a 010 handoff; legacy bindings keep
their existing transports.

MCP inspection replies default to a compact decision view; `inspect` reuses
progress with named effects, clipped run/effect outputs and an event cursor. It does not repeat the retained
snapshot or event page. Set `full: true` on the same action for the complete
inspection; `after_sequence` and `limit` select its events. Effects are listed newest first, so
the last attempt keeps its outputs when older ones exceed the shared allowance. Desktop and HTTP
keep the complete response regardless of this MCP presentation option. See
[the MCP contract](mcp-http.md).

Interrupted mutating effects expose `progress.recovery` only when the current
caller passes the existing native effect-answer authority check, or is the bot that
started this delivery (see [the delivery permission](#plan-and-story-delivery-workflow)).
`next_actions` lists only actions that this caller may run: a bot never gets `events`,
and gets `cancel` or `resolve_mutation` only for its own run. A command receipt lists
only `inspect`. Wake mail names the reason, the step and its short explanation, and says to inspect; recovery
guidance is emitted only by inspection, not by the durable mail payload. A running run must be
ended with `cancel`, then inspected again before `resolve_mutation`. This is the
existing ended-run resolution contract, not permission to retry the mutation.
Each hint includes the original effect key, event cursor, subject, uncertainty
diagnostic and recorded stop state. Check the original worker/process and actual
workspace/result first; resolution still requires backend stop proof and bounded
evidence. Unknown outcomes are never repeated. Without a recorded stop or an adapter
that can prove it, the hint does not offer cancellation as a path to resolution. Resolution neither resumes nor
repeats work; any fresh delivery still needs its existing caller authority and a NEW
`start_delivery` key. The old key returns the cancelled run. Edits left by the
interrupted worker are excluded from the new commit unless the new attempt
changes those files. Native `operator_answer` is offered only to the Owner.

### Durable workflow attention

Inspection includes `value.progress.escalations`. Each record names the event
`sequence`, readable `reason`, optional `effect` digest, and Telegram delivery state. Questions, uncertain effects,
worker attention outcomes, failure, expiry and limits create records in the
same transaction as the event. The existing run cursor SSE wakes consumers;
repeated command receipts do not emit another record. An uncertain effect's
stop refresh does not repeat its attention record.

A story delivery that ends with outcome `blocked` also creates a record, with
reason `blocked`. It opens one Needs you item; see [Blocked delivery](#blocked-delivery).
The same outcome of another workflow creates no record.

A run that ended failed, expired, limited or with a lost worker shows one Needs you
item with the time when it ended. The item closes when the Owner sends
`dismiss_ended_run {run_id}`; for a story delivery it also closes as in
[Blocked delivery](#blocked-delivery). The dismissal deletes only the record of the
end; the run, its events and its other records stay. A run that has not ended is
refused with `conflict`. The project folder does not have to exist any more, and a
worker found lost after the end does not open the item again.
The action is Owner only and is not in the MCP input schema.

Runs with an initiating session use the existing durable peer-mail intents.
Local trigger runs use the installed Telegram worker and its allowlisted
destination; no new bot or client is created. Telegram delivery is claimed
before sending. A lost send reply stays `uncertain`, not automatically resent.
Without an enabled Telegram host the record remains pending. Operator answers
still use `operator_answer` or the existing exact-revision `answer` action;
attention does not grant consent or change the default attended execution.

The mail and the Telegram notice of an attention event have the same text: the reason, the
step and, for an uncertain step, its explanation. A long script explanation is cut to its
last 300 characters, where a script names the files to check. Known secret patterns are
redacted before the cut. The text comes from the recorded event, so a repeated send is identical.

Visible workers expose `needs_input`, `agent_error` and `lost` outcomes. An
`awaiting_input` or `error` state uses the existing `idle_ms` bound, not the
whole `overall_ms` budget. A lost worker is never relaunched. Policy-bound
agent roles return `exhausted`, not `complete`, when admission budget ends.
Definitions must route these explicit descriptor outcomes when published.
These outcomes belong to `native/agent.worker@2` and `agent/role@2`.
Published workflows pinned to released `@1` contracts keep their exact schemas
and handlers. A worker body without attention ports routes an input request or
agent error to
`idle_without_report`; loss without a `lost` port fails the run. An exhausted role
budget fails the run unless its pinned body declares `exhausted`. Neither version
gains extra authority.
Already dispatched effects keep reconciliation, cancellation and exact worker
stop proof across an upgrade.

Native GitHub comment and draft-PR writes include an exact effect marker.
Recovery performs only reads: it requires one matching comment, or one PR with
the exact repository, head ref/commit, base ref, title and marked body. Multiple
matches or incomplete pages remain uncertain. Existing PR pushes use `push_branch.pr {number, head}` to pin the open PR and
remote branch before an atomic Git head lease. Omitting `pr` remains create-only.
The exact head-only poll transition is suppressed only for the originating
binding; a foreign head or base change still supersedes it. The claim is retained
for one source transition and does not repeat an uncertain push.
In a run that an agent, a bot or a manual start began, the new commit must also descend from the leased head,
so its push never replaces commits.
Push recovery uses `ls-remote`
and requires the exact ref and expected commit. Older unmarked writes cannot
be inferred from similar text and are not repeated.

Mark-ready and merge recover by reading too: an open PR at the approved head that
is no longer a draft, or a merge commit whose second parent is the approved head.
Any other answer stays uncertain. No recovery repeats a write.

A publication proves its artifact before the write. In a story delivery it is the
commit that the `deliver` step of the same run put on the delivery branch, and the
delivery creates only that branch. In a run that a pull request started, mark-ready,
merge and branch removal also accept a commit whose tree GitHub confirms, because
the project folder is usually at another commit. Everything else requires the
project folder at the commit, without other changes. Without that folder, a branch
removal requires the merge of the commit by the same run and a branch that a story
delivery of the project created.

The bot Review and merge grant covers both the native review action and the
installed exact-head GitHub review operation, including verification comments.
It still requires the retained initiating bot, selected project/workflow revision,
PR and head, and is read again for each publication. Verification and verdict
checks remain separate from permission to publish the result.

At the write-time permission recheck, automatic bot and workflow grants append an
`automatic_authority` decision to that exact effect in the existing run ledger.
It records the bot when applicable, run, effect, handler, rule, binding/revision,
repository and reducer timestamp. A factory merge grant retains its named rule
and repository without inventing a trigger binding. Admission or preparation
alone records no authority. The public effect-command API cannot submit these
receipts. Each pre-write recheck reads the live grant; a newer covering binding
revision appends a new decision without discarding the earlier one. Revocation
before the write still requires an Owner answer. Post-write settlement checks the
same effect, workspace and request against its recorded authority or Owner answer,
without reading a new grant or recording another decision. These receipts are
audit evidence, not an Owner answer, and do not change grants.
A retained old recording without a receipt does not prove a write-time grant;
matching configuration snapshots cannot rule out a revoke and regrant.

The generated story-delivery PR body names the story and closes its originating
GitHub issue when present. It makes no claim about test execution or review approval.

### Opt-in exact-head PR merge

`native.publication.github` accepts `merge_pr {number}` only for a native run
whose originating, enabled trigger binding grants `pr.merge_pr` for the exact
repository. Only authenticated Owner can save or enable that grant. It is absent
by default. Without it, execution refuses before asking for a merge approval:
workflows stop at mark-ready. A per-effect answer cannot enable merge. Other
publication actions keep their existing approval behavior.

A pull request run that an agent or a bot started, or that a person started by hand,
merges only a head that it reviewed itself: one stopped review in its ledger that
approved that head, and none that rejected it. A published `COMMENT` is no approval, unless
it replaces the approval of the author, see [the template](#review-and-merge-template). This is an
addition to the approval on GitHub, except for the
[pull request of a delivery](#merge-of-a-delivery-without-an-approval-on-github). Such a run also compares the head with the tip of the base
branch before the merge and refuses unless the head contains it, because `CLEAN` proves a current
branch only where GitHub requires one. GitHub has no base precondition for a merge, so a push to
the base after that read is not seen. Polled runs of an enabled binding need neither. A manual
start has no polled generation; its
head, base commit and base branch are compared with the live PR before each write. Its
binding grants, such as `pr.mark_ready`, then apply as in a polled run.

#### Merge of a delivery without an approval on GitHub

GitHub takes no approval from the author of a pull request, so with one account a delivery
could never merge its own. For such a pull request the passed review of the exact head is
enough. The merge gate and the merge accept this only when all of these are true:

- The run is a review that the Owner [lets the bot run](#publication-of-a-bot-to-github) in this
  project, at the allowed revision and for this pull request and head. The runs of a person and
  of an enabled binding still need the approval.
- TUIC made every commit since the opening. The ledger is followed from the head back to the
  receipt of the delivery step that opened this pull request number, with the same account,
  repository and branch. Each step back is the receipt of a reviewed correction, with its old
  head, or a branch update. When another person pushed, also below a correction of TUIC, the
  approval is needed again. A push of the user and **Update branch** in the sidebar leave no
  record, so they count as another person. The text of the pull request is not read, and a record that was
  removed proves nothing.
- The ledger cannot name the commit of a branch update, because GitHub makes it after its answer.
  It counts when the ledger has the accepted update of the old head and GitHub shows a commit
  that it made and signed for the account of TUIC, with two parents: the old head, then a commit
  of the base branch. One limit stays: if that update never lands and the same account merges the
  base on the web page of GitHub, also with a conflict solved there, the commit looks the same.
  The review of the exact head still covers it.
- The base branch requires no approval: neither its protection nor a ruleset asks for an
  approving review, a code owner, an approval of the last push or named reviewers. An answer that
  TUIC cannot read, or that does not fit on one page, counts as a requirement. A protection
  without a number of approvals is accepted only when GitHub has no review decision for the
  pull request, because the account can be free of the rule.
- GitHub reports no missing or negative review decision, and no person asks for changes. A later
  comment of that person does not hide the request.

Everything else stays: the head is the reviewed one, its checks are green, GitHub answers `CLEAN`,
and the head contains the tip of the base. A new head needs a new review. The merge reads all of
this again and checks the permission once more before the write.

PR source provenance retains `base_ref` as well as the base SHA. Both REST and
poller snapshots carry it. A same-SHA retarget is a new source generation and
cannot be suppressed as an own-head-only update or deduplicated against the
previous branch's run. Merge requires that exact
retained destination ref; historical provenance without it refuses publication
until a fresh admission. The first unchanged poll of a historical snapshot
without a ref enriches only its current snapshot when the provider timestamp
also matches. A newer provider observation invalidates the historical generation:
its previous destination is unknown, so even a timestamp-only update requires
fresh admission on that first poll. Enrichment does not increment the
generation, admit another run, supersede the active run or rewrite the old
events and receipts. A later real retarget still supersedes it. Manual receipts
use a separate `manual-v2` identity over head, base SHA and base ref, so they
cannot collide with old ref-less manual identities. The policy and REST reads
must agree on the ref, and merge read-back must retain it.

The merge uses current provider reads, never a cached policy. It requires the
approved artifact's PR and branch head, an open non-draft PR, GitHub's `CLEAN`
merge policy, a successful exact-commit check rollup, and `APPROVED` required
review policy. Latest reviews must be complete (at most 100); at least one must
approve this exact head, every approving review must refer to it, and none may
request changes. Missing policy/check/review data refuses the merge. This is
conservative: unprotected PRs without an approved review policy and PRs with a
non-green optional check also refuse. No protection bypass or auto-merge queue
is enabled.

A PR-source run that pushed its fix can use only its own completed, stopped
push receipt to advance to that artifact. A claim or uncertain push is not
merge authority. An issue-source run must retain its exact draft-PR receipt.
The normal effect, artifact and source fences are rechecked before sending a
single REST merge with `sha` equal to the reviewed head and method `merge`.
The provider's SHA precondition closes the read/write head race. Read-back
must prove the returned merge commit. A lost reply remains uncertain and
escalates through the existing effect path; it is never automatically resent.

Provider field contracts: GitHub's published GraphQL schema (`MergeStateStatus`,
`PullRequestReviewDecision`, `PullRequest.latestReviews`) and REST "Merge a pull
request" SHA precondition. Native IPC/HTTP/MCP all use the same request/effect
owner; this adds no transport-specific command.

### External workspace release

`release_workspace {run_id}` requires the owning project and a terminal run.
It returns `workspace_release` with the exact `run_id`, `workspace`,
`released: true`, and the retained stop receipts for managed worker attempts.
It uses the same process proof as `native/agent.worker.stop@1`, including on
retry. Other dispatched effects must have a completed observation with stop
proof; a settled comment does not hold a workspace. A live, uncertain or
unobserved effect is refused. A missing saved worker profile is recorded in the
managed launch journal before the process-start checkpoint, with proof that no
worker started. That exact refusal can release a terminal run's workspace.
Adding the profile later does not reopen the refused attempt. An absent launch
record is still not stop proof. This action never removes a checkout.

### Workflow-owned ACP bindings

`inspect` includes `value.progress.acp_bindings`, an array of the run's retained
ACP bindings. Each item contains `effect`, `connection_id`, `session_id` and
`generation` from the daemon ledger. An empty array means no retained binding;
clients must not discover workflow conversations by matching workspace paths.
The tuple scopes an ACP cursor but does not assert current attachment, process
exit or workspace release.

### Manual PR review start

`run/neutral_pr_review.rs` starts the project's PR review workflow for one pull
request by hand. The action takes the PR web URL
(`https://<host>/<owner>/<repo>/pull/<n>`). The project's GitHub `pull_request`
trigger bindings for that exact repository identify the workflow; a disabled
binding counts, because a manual start needs no automatic intake.
`pr_review_targets {pull_request}` lists them (`binding_id`, `enabled`,
`publication`, `name`). `start_pr_review {pull_request, binding?}` refuses
without a binding (404), with several bindings and no `binding` (409, the
refusal lists the ids), for a closed PR (409) and when the project's
account-aware GitHub client addresses another repository, such as a fork remote
(400). It reads the PR through that client at the request, never from the caller
or the poller's retained snapshot, maps it with the binding's own mapping and
limits (`trigger_request`, event `manual`) and reserves through the trigger
ledger before the normal neutral `start`. Manual and poll admission of the same
binding, repository, PR head and base share the first non-baseline receipt and
its `trigger:<receipt>` request identity. A repeated request returns that run,
not a second review. A refused manual start supersedes its pending intent, so
no later trigger tick starts it unattended; a new explicit click may retry it.
Explicit owner replay remains a separate identity. The sidebar PR popover and the Tasks PR detail show this as
**Review with workflow**; **Open run** opens the Designer on that run.
A direct MCP start without a live managed project origin, or from a session
with no backend capability binding, returns `pr_review_caller_unbound` with
`effect: not_started`. Ask the project owner to use **Review with workflow** in
the PR details. Listing the review targets does not grant start authority.

Before the workflow submits a review for a same-repository PR, it reads the
published head branch as well as the PR. If the branch has advanced but the PR
still reports the previous commit, the run ends as superseded without posting
a review. A later trigger can review the new commit once the PR reports it.

GitHub source events use an outbox. `neutral_github_sources` keeps, per resource,
the events of its current generation and the projects that admitted them
(`admitted`). A poll tick writes a source row only when the observation changed
it, and admits only the events its project has not admitted; the marker is
written after the admission, which is idempotent per receipt. A crash between
the two retries the event and starts no second run. A repeated poll of an
unchanged resource therefore admits nothing and returns no admissions. A new
binding still baselines every retained resource (`trigger_baseline_ready`),
admitted or not. A mapping failure retains the exact event per binding in
`neutral_trigger_mapping_waits`; later ticks retry it independently of changes
to the source generation. The row is removed after intent reservation, or when
the binding is disabled or removed. A failed baseline does not block another
binding. Invalid individual list items are skipped with a workflow log entry;
a truncated source list cannot establish a baseline.
A source the poll no longer sees is marked unavailable and keeps its first
`unavailable_since`. Each poll deletes the sources unavailable for more than 7
days that have no unadmitted event for an enabled project and no waiting intent
or running run (`prune_github_sources`); an issue that reopens afterwards is
seen as opened (new).

### Plan and story delivery workflow

Stories > Delivery workflow exposes `delivery_limit {allow?, expected_revision?, verify_command?, target_branch?}` on
both IPC and HTTP. Without `allow`, it returns the active Orchestrator, its pin,
the latest publication, whether they match, and the exact implement/review/test
argv. Only Owner can set or withdraw a pin. Allow requires the displayed
`expected_revision` (0 when not installed) and refuses a mismatched displayed revision.
Allow installs the preset when needed. If installation replaces script text, the
result includes `updated_scripts` and the new publication, but keeps the old pin:
the Owner must review the new revision and allow it again. Owner `start_delivery`
inspection results also include `updated_scripts` when installation changed scripts.
Every child subflow is checked: only shipped
delivery scripts are allowed, and a script may occur only once across the root
and all children. Disabled verification is returned as `commands.verify: null`
and shown as **Not run**. The pin lives in `Bot.delivery_limits`, keyed by canonical registered
project path, outside `BotInput`. Form saves and session rotation preserve it;
deletion clears it. Missing entries deny starts.
`target_branch` sets the [local target branch](#merge-into-a-local-target-branch); **Merge into**
in the dialog sets it. Owner `start_delivery` accepts it only for the first installation, where
`delivery_limit` would also grant the permission; later it returns a stale revision conflict.

A start refused for a missing or older pin opens one `bot_questions` ticket for
that bot and project, with its project, revision and story. A repeated refusal
updates the open ticket. The ticket uses the normal Needs you, phone and Telegram
notices and opens the story. It grants nothing, and an answer to it is only mail.
When the pin covers an earlier revision, the refusal and the ticket name both
revisions; the ticket starts with that sentence.
When Owner allows the current revision, `delivery_limit` answers the open ticket:
the item closes and one mail wakes the bot, which calls `start_delivery` again.
Without an open ticket, for example after the user declined it, Allow sends no mail.
The bot contract requires a new `start_delivery` call when the user asks for the
delivery again; it starts, or its refusal opens a ticket for the current revision. A
key whose run uses an earlier revision is refused without a ticket, because no
permission can resume it. A new run on an allowed revision with older delivery
scripts opens the same ticket: Owner selects **Stop allowing**, then **Let the
Orchestrator start this workflow** once to publish the updated scripts and once
more to allow the new revision. **Run delivery workflow** also updates them, but
starts a run; the start of the woken bot is then refused, because that run is active or
delivered the story. The bot cannot settle this ticket
itself. A different test command opens no ticket; the bot contract requires it
to tell the user.

An authenticated active Orchestrator can use `start_delivery` only when the project
pin matches the latest published revision and the revision to start or resume.
A supplied test command must match that publication. The backend checks this before
installation or a request-key retry. Bot starts never install or publish. Other
unbound agent starts also fail before installation. The run is bound as Owner but
retains the bot as initiator for completion mail; the bot cannot answer its Owner
approvals. Withdrawal blocks new starts and resumes, not an already running run.
The workflow MCP tool accepts a bot's registered `path` only for `start_delivery`,
`start_pr_review`, `delivery_runs`, `inspect`, `cancel` and `resolve_mutation`; other calls keep the bound
project.

A bot can `cancel` only a run that it started itself, in its own folder too. The
owner is `initiating_session` in the run record: the durable bot id or one of its
present or earlier sessions. It can `resolve_mutation` in its own delivery with the
same stop proof as every other caller. For a delivery, both also need a project pin
that matches the latest published revision, as a start does; after a withdrawal, or
a new revision that is not allowed, only the Owner can end or settle the run. While a
run is running or has an unsettled uncertain step, `inspect` then returns
`progress.stop_refused`: the same reason as a refused `cancel`, with the run id. The
field is absent when the caller is not refused. The Owner allows the current revision
again and asks the bot, or sends `cancel` to the [neutral route](../api/http-api.md);
the interface has no control that cancels a run. The bot then finishes the same story with a new
`start_delivery` key. `answer` and `operator_answer` do not change.

This is not a complete bot authority boundary. Trigger and automation routes still
exist and worker Operator grants remain unchanged. The shipped workflow pushes only
its own branch, and only when the Owner allows the
[publication](#publication-of-a-bot-to-github), but commands and generated code run with local credentials
and can push or merge. A bot with shell or debug access can also use local Owner
routes. The pin does not sandbox those routes or cap run count. Local commits go
to the run's own delivery branch. The branch of the project folder moves only when the
Owner set it as the [local target branch](#merge-into-a-local-target-branch).

`run/plan_delivery.rs` builds this workflow only from neutral catalog nodes.
No legacy definition is converted. The first `start_delivery {story, key, verify_command: ["sh", "-c", "pnpm install --frozen-lockfile && pnpm test"]}`
installs it in the project: four saved script operations (`delivery/implement`,
`delivery/verify`, `delivery/review`, `delivery/deliver`), the published
subflow `delivery-attempt` (implement, verify, review) and the root draft
"Plan and story delivery", which it publishes. The Designer edits that draft
like any other; existing commands and policies are never overwritten.
The Owner can install again to replace stale script text with the current built-in
scripts. Installation saves new immutable operation versions and publishes a new
root revision. It preserves nodes, wiring, verification policy, commands and editor
presentation in the root and `delivery-attempt` graphs, and returns the names of
the replaced scripts. It does not rewrite prior publications or run history.
Each step can be in either of those two graphs. The installer finds a customized
attempt by its built-in steps, including copies saved in the `project` namespace.
A step missing from both graphs, or a non-shell step, refuses with its name before
any write. Unpublished draft edits refuse only when installation needs a change;
a current published workflow can still start while its draft has edits.
The same update adds the verifier story binding and mutating/manual-recovery policy
needed for hook preparation; no second installer or script-update path exists.
Only shipped policy values are replaced; a user-edited recovery/resource value
refuses the update by name before any write. Existing story bindings are kept.
An installation whose verify descriptor has no `verification_policy` field is
older than 2.1.5: installation refuses before writes because a script update cannot
repair that graph.
Bot permission remains bound to its old revision; only the existing Owner flow
can allow the new revision. Only an explicit Owner installation/start replaces
script text. Non-Owner callers retain verification-command repair for current
scripts, but stale script text refuses before any write; no permission or pin moves.

A new delivery request is refused if the selected publication does not pin the
current text of all four built-in scripts. The refusal asks the Owner to use
**Run delivery workflow** to update the installation, then allow its new revision. The check does not modify
that publication. Retrying an existing request key still uses its retained
publication and execution closure.

A bot or an agent cannot deliver one story twice. `start_delivery` with a new key is
refused (`conflict`) while a run of the story is running, also one that waits for a
resume, and after a run that delivered the story as it is now: the same title, problem,
criteria, file scope and plan. The refusal names the run and its key. A new key starts a
run after a change of the story, and after a run that ended without a delivery. The
check and the start hold one lock. The same check comes before a permission ticket, so the
user is not asked to allow a start that would be refused. **Run delivery workflow** of the
Owner is not refused.

A first start without a nonempty `verify_command` returns the typed refusal
`delivery_verification_required` before any draft, operation or publication is saved.
The story dialog shows **Test command for this project** only for that code and
uses the shared command-word splitter (quotes supported, no shell expansion).
The supplied argv becomes `Commands.verify`; installation publishes the child
with `verification_policy = command`, so later starts can omit it. A supplied
command that disagrees with the installed policy is refused, including retries
with an existing request key; it is never ignored or used to overwrite a draft.

An existing installation whose descriptor supports a verification policy but whose
instance has no policy also asks for `verify_command`.
The backend updates the current pinned child definition, publishes its next revision,
saves the next delivery-attempt operation version, and publishes the root pointing to it.
Other child edits are kept. If that repair is needed and the root draft has
unpublished edits, the refusal names the draft: resolve or publish those edits in Designer before retrying. An existing
command or `opt_out` policy is never overwritten.

Verification runs in a clean checkout and must install its dependencies. For example,
use `verify_command: ["sh", "-c", "pnpm install --frozen-lockfile && pnpm test"]`.
Commands run as argv, not through an implicit shell; use `sh -c` explicitly when needed.

The desktop bundle configuration lists the five byte-for-byte version-1 Python
sources under `resources/workflow-scripts/plan-delivery/`. See the
[packaging and migration notes](../../src-tauri/resources/workflow-scripts/plan-delivery/README.md).
This stages the source files; the installer still uses its inline copy until
headless releases can ship the same files. Saved operations and publications
already pin script content, not a file path.

The root runs the attempt in a bounded loop (`correction`, three attempts).
The loop repeats while the pair `{passed, approved}` from the verification exit
status and the review verdict is one of the rejected pairs. The next attempt
receives the findings of the previous one. The implementer prompt limits the change
to the story: a check that fails for a reason outside the story stays red and is named in the summary.
It names the delivery checkout as the only place to write, and says that main, a merge
or a delivery in the text of a story are for the workflow. Only a complete loop reaches
`deliver`, which commits the change once on the delivery branch and ends `delivered`. An exhausted,
unknown or failed loop ends `blocked` without a commit. The implementer and the
reviewer get the prompt on stdin of the instance `command` (default
`ego run --sandbox workspace -` and `ego run --sandbox ro -`; the reviewer
approves with exactly `APPROVE` on its first line). Verification has no
usable default: `verify_command` sets it, or the workflow actions set `opt_out`
(see [Deliver without tests](#deliver-without-tests)). An
unset policy refuses the start. The `git diff --check HEAD` that older installers
saved without a policy counts as unset. Failed
verification returns correction findings without dispatching a review effect.
Each implement step records the paths whose Git status or content changed
during its agent call; the loop carries their union. When the story has a
`file_scope`, a new untracked path outside it (a tool directory such as
`.mdkb/`, a sandbox probe) is not part of the change set.

The prompt is not a guard, and a sandbox can treat all checkouts of one repository
as one workspace. So the implement step also compares the project folder before and
after the agent call, by the content of its changed and untracked files. The user can
work there during a delivery. Only a changed file that the step also concerns stops
the run: it is in the `file_scope`, in the change set, or named in the report of the
agent. When the delivery has no change at all after the step, each changed file there
stops the run. The step then ends uncertain with the names of the files and starts nothing
more; the run needs attention, then `cancel` and `resolve_mutation`. TUIC reverts and
deletes nothing there and does not say who made the change. Not detected: a file that
none of these rules covers, a file that Git ignores, a commit made there with a clean
result, a change that is undone before the step ends, a submodule
that was already dirty before the step, and any other checkout of the
repository. A user who edits a file of the story during the step stops the run too, and so does,
for a story without a `file_scope`, a tool file that Git does not ignore and that
changes in both folders.

Verification runs in
an isolated checkout of `HEAD` plus the change set. It cannot use files left
only in the original workspace. The verification command must not write
tracked candidate files. Verification fails if any tracked file has a different
inode, change time, modification time, size or mode after the command, so a
write restored before exit also fails. The failure names the changed paths.
Write build output and temporary files to untracked paths or outside the
checkout. A failed check enters the correction loop and returns no deliverable
candidate. The delivery step refuses a missing candidate,
a changed base, or a staged tree that differs from the verified candidate. The
review step sends the complete immutable base-to-candidate diff, including new
files, and records the paths' state (`reviewed`). This review checks the implementation
and verification before publication; it must not require publication, or edit
and commit the candidate itself. Shipped-step validation
matches the namespace, name and current script body, not the descriptor version.
The same step cannot appear twice across the root and its child publications,
even under different versions. It blocks instead of truncating
input above 262144 UTF-8 bytes or claiming text-only approval of binary changes. After verification, normal `git commit` runs once in the private candidate clone,
with the final story message, target branch name, identity and signing settings.
Hook directories inside the source worktree or Git common directory keep the same
relative location in the clone, including installed symlinks and manager support files.
Project-local absolute hook paths use candidate files; external paths remain external.
Repository-local and global configured hooks run once through Git, with recorded results. The commit hooks never run in the source checkout. The verification
command must install project-local hook dependencies in every new clone.

The commit hooks run unattended with the same OS-user rights and allowlisted environment as
tests, not the implementer's workspace sandbox. They can have effects outside the
copy. No extra environment, secret or bot permission is granted. Hooks are never
skipped; as in Git, a hook file without the executable bit is not active. A runner records each hook's exit code and bounded output, including
`post-commit` failures that Git itself masks. Hooks have one total 120-second
preparation deadline. The test command has a bounded deadline that reserves those
120 seconds and five seconds for completion within the 1,800-second verification
limit; a stopped test timeout is a correction, not an uncertain hook result. Output is bounded
to 64 KiB and correction findings to 6,000 characters. Failed hooks, missing tools,
timeouts, changed tracked bytes or index, a different parent/branch/tree, or a
final message that no longer contains the story message reject the candidate.
Message hooks may add prefixes and trailers. Rewriting identical file bytes is allowed. Findings include hook names, exit codes,
output and a bounded binary-safe patch/status summary. The worker corrects its
source files within the existing three attempts; hook edits are not imported.

A stable candidate carries `{base, tree, commit, ref}`; the commit object is retained
without changing a source ref or `FETCH_HEAD`. Review checks that same immutable
tree. Deliver checks the source snapshot, staging, base and prepared parent/tree,
then compare-and-swap updates the target ref (or detached `HEAD`) to that exact commit.
An unchanged candidate reaches delivery as "nothing to deliver", without a hook attempt. No replacement
commit is created and the commit hooks do not run again. `post-commit` therefore runs before
the commit is on the real branch; hooks that need that ref must be adapted.
This contract covers `pre-commit`, `prepare-commit-msg`, `commit-msg` and
`post-commit`. Other Git hooks, including `reference-transaction`, retain Git's
normal behavior and can run in the source repository when its refs change.
A normal non-amend commit does not trigger `post-rewrite`; its old refusal is removed.
A crash before a hook result is observed is uncertain: stop the old processes and
reconcile external effects; never rerun hooks automatically. If a crash follows
the ref update, compare the tip of the delivery branch with the exact prepared commit,
as in [Lost result](#delivery-checkout-and-branch); never infer success from the title. An untracked file that was there before the
run stays out of the commit. Deliver ends `refused`, and the run `blocked`
without a commit, when a path changed after the review, when the index holds a
staged path outside the change set, or when nothing is left to commit; the
`diagnostic` output names the paths.

The implement, verify and deliver steps claim `plan-delivery:workspace:<project>` with
`hold_resources_for_run`: the run keeps the claim from its first edit until it
ends, so the deliveries of one project run one after another. A waiting run
shows a resource wait.

#### Delivery checkout and branch

`run/delivery_checkout.rs` gives every script step of a `story-delivery:` run the
run's own linked checkout as its working folder. The first step creates it through
the fan-out allocator (`native_worker_allocations`, owner `story-delivery`). The
graph, the scripts and the permission pin do not change, so installed copies use
it without a new revision. The `workspace` subject of a step still names the
project folder; a customized script must use its working folder.

- **Branch:** `delivery/<story title>-<8 hex of the run>`. A new key makes a new branch.
- **Base:** the `HEAD` commit of the project folder when the first step starts, or
  the tip of the local target branch when one is set.
  The branch, index and files of the project folder are not changed, and its
  uncommitted files are not part of the delivery.
- **Dependent story:** the base is the reviewed commit of the newest delivered run
  of its dependency. If that delivery branch was removed, or the dependency is
  Done without a delivery, the base is the project `HEAD`. The run ends `blocked`
  when a dependency has no finished result.
- **Several dependencies:** when one result, or the project `HEAD`, contains all
  the others, it is the base. Otherwise the delivery merges the separate results
  and its branch starts at that merge commit, so verification, review and the
  delivered commit contain only the change of this story. The merge writes Git
  objects only (`git merge-tree`, Git 2.38 or newer), runs no hooks, and is signed
  when `commit.gpgsign` is set. The project branch and the dependency branches do
  not move. On a conflict the run ends `blocked` before the checkout exists; the
  implement `diagnostic` names the branches, the files and a local branch
  `joined/<8 hex of the results>`. Merge the results there, in a separate checkout,
  and commit the solution; then start the story with a new key. The delivery starts
  at the tip of that branch when it contains every result. The solution is not part
  of the diff that the delivery reviews, so review it before the start. A new delivery
  of a dependency needs a new branch. When a dependency is in the project HEAD and
  that HEAD moves, the name stays: merge the new HEAD into the same branch. TUIC does
  not create or remove this branch.
- **Result:** `delivery_runs` returns `result {branch, base, tree, commit}` for a
  delivered run and `null` for every other run. It is read from the run ledger.
  A run that merged also returns `target`, the local branch that has the commit.
- **Removal:** the run owns its checkout. A delivered run keeps it until
  `release_workspace`; a run that merged removes it when it ends. A blocked or cancelled run removes it when it ends, after
  its scripts stopped. Removal never uses force and keeps the branch. A checkout
  with uncommitted files stays `retained` in `progress.worker_workspaces`; for a
  blocked or cancelled run, a repeated start key and the next app start try again.
- **Cancel:** before the checkout is ready, no script has started, so the step
  settles as failed and the next delivery of the project can start. A cancel during the
  merge of dependencies leaves no branch and no checkout. A script
  cancelled while it runs keeps the project until `resolve_mutation`.
- **Restart:** a running delivery finds its checkout by the ledger receipt. An
  interrupted creation, or merge of dependencies before it, is not repeated: the step
  fails and needs a new key. So
  does a delivery that did work in the project folder before this behaviour.
- **Lost result:** the `deliver` step can end without a result after it moved the
  branch (a crash, a restart or the time limit). The commit is never published again.
  When the original process is proven stopped, the checkout of the run is on the
  delivery branch and that branch points exactly to the reviewed commit, the step
  completes as delivered: TUIC refreshes only the index of that checkout, and the run
  continues. Otherwise the step stays uncertain and needs `resolve_mutation`, also in a
  run that was cancelled or expired. `recovery` then names the branch and the commit.
  If they are equal, do not start the story again: a new key would repeat the work and
  make a second commit.

#### Deliver without tests

`verification_policy: "opt_out"` belongs to the `verify` step of the subflow
`delivery-attempt`. The Designer edits only the root draft and shows the subflow read
only, so it has no control for this policy. After the first installation, use these
actions of `action=neutral`:

1. `clone_publication` with the published `delivery-attempt`, then `update_draft` of the
   clone: in the config of `verify`, set `verification_policy` to `opt_out` and remove
   `command`.
2. `publish` the clone.
3. `save_subflow` with that publication as the next version of `delivery/delivery-attempt`.
4. `update_draft` of the root draft "Plan and story delivery": use the new version, also in
   the node that refers to the step. Then `publish` it.

`delivery_limit` then returns `commands.verify: null`, and the Owner must allow the new
revision. To turn verification on again, enter the command in **Tests** of a story and
select **Save**.

#### Publication of a bot to GitHub

By default each GitHub write of a run asks the Owner. The Owner can let the runs that the
Orchestrator started do some writes alone, for one project:
`delivery_publication {publish?, review_binding?, review_revision?}`. An absent field keeps
its setting. Both settings are off by default, need an allowed delivery, stay when the Owner
allows a later delivery revision, and leave with that permission. Only the Owner can call the
action, so the MCP tool schema does not list it. The reply is the `delivery_limit` reply, whose
`limit` then has `publish` and `review {binding, revision}`. An absent `publish` means off, and the
schema text of `start_delivery` tells the bot so. `run/bot_permission.rs` decides.

##### Run-local publication intent

`start_delivery {story, key, publish: false}` turns GitHub publication off for that
run, even when the standing project grant allows it. Omit `publish` to retain the
existing behavior. The bot contract and permission-answer mail tell the bot to
repeat the original arguments on retry, including `publish: false`; a refused
start has no retained run yet. `publish: true` is refused; this field cannot enable publication,
change a grant, or skip an approval. Local target-branch integration is unchanged:
this choice prevents GitHub push, pull request creation and pull request merge, not
a configured local integration merge.

The retained start input is `publication: {enabled: false}` when the selected
workflow has a publication input. The existing publication gate consumes it. A retry
with the same key reuses the recorded input, including after a ledger reload; it
cannot change a publishing run into a branch-only run. A graph without publication
support already satisfies the choice and receives no extra input. The explicit-off
start reply includes `delivery_publication {project, enabled: false, reason}`, with
`request_disabled` or `workflow_has_no_publication`. A later delivery of a new story
with no override still uses the unchanged standing grant. A finished branch-only
story stays delivered: the duplicate-start refusal identifies it as delivered
without publication and includes its branch and commit when already recorded.
Publishing that existing result needs an Owner decision; starting the story again
is not a way to publish the retained reviewed commits. Exact-result publication
without rerunning implementation is separate work (#3970-fd79).

Before starting, the Orchestrator can call
`delivery_runs {story, include_policy: true}` for a registered project where it has
a delivery grant. The `delivery_policy` reply has
`value: {project, policy, runs}` even when `runs` is empty. `policy` includes the
project identity, bot id, grant (`limit`), whether its revision is still allowed,
`publication_enabled`, publication reference, commands and local target branch.
`publication_enabled` is the effective default for a new request with no override;
`publish: false` always reduces it to false. The read does not authorize a start.
No other bot or project settings become readable. Without `include_policy`, the
existing `delivery_runs` array reply is unchanged.

- **`publish: true`:** a delivery at the allowed and still published revision pushes its
  reviewed commit to its own new branch, opens the pull request and marks that pull request
  ready. It is refused together with a [local target branch](#merge-into-a-local-target-branch).
- **First time:** `publish: true` adds the step `delivery-publication` after `deliver`
  (`run/delivery_publish.rs`) and publishes a new revision, which the Owner must allow. Later
  the switch changes only the permission. A local target branch removes the step.
- **What a start sends:** only a start of the bot publishes. The backend fills the workflow input
  `publication` with the account, the repository, the new branch, the default branch, the title
  of the story and a body with its id, and `Closes #N` for a story of a GitHub issue. If the
  account, the remote or `refs/remotes/<remote>/HEAD` is missing, the start is
  refused as `conflict` with the reason, before any work.
- **Base:** the start fetches the default branch of that remote with the credentials of the
  push, and the work starts there, not at the folder of the project, so local commits never
  leave with it. Only the remote-tracking ref changes; no branch and no file of the user does.
  A failed fetch refuses the start as `conflict` with the reason. A dependency whose result is
  not in that branch, for example because its pull request is not merged, ends the run with the
  reason.
- **Result:** `delivery_runs` then has `result.pull_request {number, url}`, and the run releases
  its checkout. A refused step ends the run `blocked`; the commit stays on its local branch and
  a branch that was already pushed stays on GitHub. **Limit:** TUIC cannot repeat only the
  publication of a finished delivery. Push the local branch by hand, or start a new delivery.
- **Correction:** `start_delivery` with `pull_request {number, head, findings}` adds one
  reviewed commit to the branch of an open pull request instead of opening a new one. `head` is
  the full commit that the review or the checks examined; `findings` (at most 16 KiB) go to the
  implementer and the reviewer with the story. The work starts at that head: TUIC fetches its
  objects when they are missing and changes no local ref. The start is refused as `conflict`
  when the pull request is closed, has another head, comes from a fork or from the main branch,
  and when the caller is not the Orchestrator with this permission. The push reads the pull
  request again and requires one non-merge commit whose sole parent is the reviewed head.
  It refuses multiple added commits, replaced author commits, merge commits and a head that
  moved meanwhile. The title and the text of the pull request stay. `result.pull_request` names it.
- **`review_binding`:** one GitHub `pull_request` trigger binding of the project, at the
  displayed `review_revision`. Each change of the binding needs a new permission. A run of
  that binding which the bot started reruns failed checks once and updates the branch, both
  only for the head that it examines; it merges that head and removes the merged branch of a
  delivery, with the checks of [the merge](#opt-in-exact-head-pr-merge). An empty string
  removes the setting. The template [GitHub PR review and merge](#review-and-merge-template)
  has these steps.
- **Start of a review:** the bot calls `start_pr_review {pull_request}` with the project `path`.
  TUIC takes the allowed binding; another `binding` or no permission is `forbidden`, a changed
  binding is `conflict`. The run is bound to the Owner, so the bot cannot answer its questions,
  and the bot gets the completion mail. When an earlier run of the same head and base ended,
  the bot gets a new run, for example after a person approved later. After a review that asked
  for changes at that head, the start is `conflict` instead: only a new head or a new base commit gets a new review.
- **No fork:** GitHub writes a branch update in the repository of the head. When that is not
  the repository of the pull request, the update without an answer ends `declined`.
- **One rerun:** the write reads the runs of the head first. If one of them already has a
  second attempt, or GitHub lists 100 runs or more, the step ends `declined`.
- **Everything else** asks as before: other branches, a commit on an open pull request that
  the run was not started to correct, comments, tags. The review itself needs an answer or the `pr.review` grant of its binding.
  Without the review permission, that grant does not cover a run of the bot either.
- **Withdrawal:** the permission is read when the step is prepared and again right before the
  request leaves. A native review reads the pull request once more after that check. A write
  that was already sent is only read back.
- **Open question:** when the Owner allows the review while a rerun or a branch update waits
  for an answer, the step no longer needs that answer. Its prepared request then differs and
  the answered step fails; start the review again.

Runs of a person, of a schedule or of an enabled binding do not use this permission.

### Merge into a local target branch

By default a delivery ends on its own branch. The Owner can name one existing local
branch of the project: `delivery_limit {allow: true, expected_revision, target_branch: "main"}`.
An empty name removes the setting; an omitted name keeps it. Only the exact name of a
local branch is accepted (`Main` or `main~1` is not `main`); any other name returns
`delivery_target_invalid`. The reply has `target_branch` only
while a target is set. Bots cannot set it.

The setting is part of the published workflow, like the test command. A change
publishes a new revision, does not start a run, and keeps the old bot permission:
the Owner must allow the new revision. Without the setting, the graph, the steps and
the base commit are the same as before. `run/delivery_merge.rs` adds the bounded loop
`delivery-integration` after `deliver`; its first step is `merge.py`.

- **Base:** the delivery starts at the tip of the target. If a dependency has a
  delivered commit that the target does not contain, the run ends `blocked`.
- **Merge:** when the target is still at the base of the reviewed commit, the step
  fast-forwards the target to that exact commit. If a checkout has the target
  branch, Git updates its files too. The step waits up to ten seconds for the index
  lock of that checkout. It never pushes and never opens or merges a pull request.
- **Hooks of the user:** Git runs the installed hooks for this merge, for example
  `post-merge` in the checkout that has the target and `reference-transaction`. A hook
  can do more than the step: a `post-merge` hook that pushes does push. TUIC does not
  disable them, because a hook can also protect the target.
- **Moved target:** the old result is not merged. The step puts the change on the new
  tip in the delivery checkout (`git merge-tree --merge-base`, Git 2.40 or newer).
  The same verify, review and deliver steps check and commit the combination, and
  the loop tries the merge again. A failed check or a rejected review
  ends the run `blocked`; the loop does not start the implementer again. If the target
  has moved again at the third merge attempt, the run ends `blocked` and says so.
- **Permission:** the backend checks immediately before each merge that the revision of
  the run is still the published one and, when an agent started the run, that an
  Orchestrator still has the permission for it. If not, the step ends `refused` with
  the reason and does not merge.
- **Stops:** a conflict, a local file that the merge would overwrite in the checkout that
  has the target (also an untracked or ignored file), or a missing target branch end the
  run `blocked`. The reason names the files. The target does not change, and the reviewed
  commit stays on the delivery branch. Other local changes in that checkout do not stop
  the merge and stay as they are. If a lock or a hook refuses the branch update after Git
  wrote the files, the reason says that the change is staged in that checkout.
- **Record:** the story gets the note "Merged commit … into the local branch …". If the
  note cannot be written, the merge stays and the step `diagnostic` says so.
- **Lost result:** if the step ends without a result (a crash, a restart or the time
  limit), the merge is never repeated. When the original process is proven stopped and
  the target contains the reviewed commit, the step completes as merged and the story
  gets its note once. Otherwise the step stays uncertain and needs `resolve_mutation`.

The merge does not install dependencies in the checkout of the target after a lockfile
change. The branch rules for workflow commits and worker merges are unchanged; they refuse
`main`, `master` and the default branch on their own paths.

#### Blocked delivery

The newest delivery of a story that ended `blocked` shows one Needs you item with
the project, the story, the last failed step and the time when the run ended. The
item closes when a newer delivery of the story starts, when the native story is
Done, Won't fix or archived, or when the Owner sends
`dismiss_ended_run {run_id}`. TUIC sends no push or Telegram notice for the item,
so a restart sends nothing again. A story of an external backend is not read for the item:
only a newer delivery or a dismissal closes it.

The run input `story` is a backend snapshot of the story (id, title, problem,
criteria, file scope, plan). The request id is `story-delivery:<story>:<key>`.
Only `StartDelivery` can create a run with this prefix. Generic `Start` can
replay an exact retained request but cannot create a new run with this prefix.
`delivery_runs {story}` lists the story's runs newest first with `run_id`,
`key`, `status`, `bound`, `result`, `evidence` and `reason`. `evidence` is null until
an exact delivered candidate links a stopped verifier, independent review and
publisher through the candidate and reviewed-path map. It returns `commit`,
`tree`, `verification {effect, command, policy, passed, report}` and
`review {effect, approved, findings, criteria,
criteria_supplied, criteria_current, criteria_current_error}`. `criteria_supplied` requires the retained
packaged reviewer that includes them in its prompt; `criteria_current` compares
them with the current story. It is null, with the read error, when the backend
cannot provide the current story. There is no per-criterion verification model.
Exact-head verification with `policy: "command"` and `passed: true`, plus
independent approval with supplied, unchanged criteria, is closure evidence
without a post-merge retest. Tagged `[MANUAL]`, `[VISUAL]` and `[HUMAN]` criteria
remain open and are named to the user. Opted-out verification leaves the story
open and is reported to the user, never described as an executed test.
`reason` is one line of at most 300
characters that says why a `blocked` run stopped: the diagnostic of the step that ended
it, or the last failed test run or review. It is `null` for every other run and when the
ledger has no reason. Plans and Stories shows the runs under the story, with the reason
under **Blocked**.

Caller provenance is volatile. After a restart the native host has no binding
for a running run, so the actor waits (`NeutralHost::bound`) instead of failing
its next step. `start_delivery` with the same key re-issues the retained
request, rebinds the caller and wakes the run at its recorded position. A
settled effect is never invoked again; an effect without an observation
reconciles as uncertain.

Drafts wrap the existing `NeutralDefinition` with `id`, `project`, `name`,
`revision`, `latest_published_revision` and optional presentation `editor`.
Create takes name/definition/editor. Update additionally takes id and
expected_revision. `editor` has `labels` and `presets` string maps keyed by
control-node ID, both defaulting empty. Presentation is stored beside each
publication; definition hashes, pins and admission never read it. Publish
checks the draft revision inside the publication transaction, retains the
presentation atomically, and refuses unchanged republishing. Exact publication
read/clone preserve the internal subflow graph and immutable pins.

Catalog lists authoritative activity descriptors and pinned metanode publication
views. A production native adapter installs the same host Arc for authoring and
the existing execution owner. Without installation, catalog/publication/preview
and new execution refuse with `native catalog not installed`. Draft editing and
retained run inspection remain available. This transport is staged; it does not
replace the scheduler or activate operational cutover.

The installed `NativeHost` supplies the eight native descriptors and delegates
the closed set of script, HTTP, model, Jira, GitLab and Telegram adapters through
that same provider. Saved script and typed HTTP targets come from the existing
project reusable-operation store. Jira/GitLab descriptors require installed
plugin configuration matching core account metadata; GitLab additionally needs
the plugin's service-observed `resolvedProject {path,id}` for its current path.
Discovery reads local metadata, never credentials or a remote project lookup.
Telegram requires its enabled configured alias. Model requests require the
configured absolute executable and exact nonempty profile; model and effort are
explicit request fields, with no fallback. Its literal `request` contains the
existing model request contract; `tools` retains exact bounded host operations,
and structured output is returned under the descriptor's `result` object.

When `model:request@1` is missing, validation, the Designer and run start point
to **Settings > General > ego**: set **ego executable** and **ego profile**.
Other missing descriptors name the missing contract without republish advice.
A pinned descriptor whose content changed still asks the user to publish again.

Absent configuration is omitted from the catalog. Unknown/changed adapters
refuse dispatch. Authenticated owners may use installed configuration; agents
need Operator in both their captured ceiling and current backend capability set
for script/model/connector execution. HTTP and Jira/GitLab mutations also require
the exact ledger write approval. Paid model calls require Operator without a
separate per-call approval. Native Push authority stays separate. Current
configuration and authority are rechecked immediately before delegation.

Validation returns `{valid,diagnostics:[{path,code,message}]}` with JSON Pointers
for incompatible data links. Preview takes definition/inputs/subject and returns
validation, per-activity inputs as existing `Datum` values, output schemas,
outcomes, optional pure effect preparation and an unavailable reason. Unknown
producer/scoped samples remain unknown. Preview resolves activity inputs with the
execution contract and reports input errors in `unavailable_reason`. Publication
uses the same field resolver to verify that statically absent inputs have a valid
fallback or may be omitted, without inventing activation values. Preview performs bounded publication and
resolved-value checks, then prepares intent without requiring a run binding.
Its synthetic fence never invokes an effect or writes a run/receipt and supplies
no dispatch authority. A displayed unbound approval deadline is only intent;
runtime preparation retains the bound run's actual deadline.

Start takes the exact `NeutralStartRequest` (publication, request_id, inputs,
subject and limits). Inspect takes run_id and an optional after_sequence (default 0) and limit (1..500, default 500), returning
`{snapshot,events}` from one retained read snapshot. Status is tagged `type`:
running, completed (outcome), cancelled, expired, limited (reason), failed
(diagnostic). Outputs, waits, failures, uncertainty, effect questions and nested
execution boundaries come from the retained owner. Events use the existing
NeutralEvent snake_case envelope. Cancel and answer require command_id and
expected_sequence; answer also binds the exact effect key and question revision.

Every committed neutral start/decision dual-emits the existing
`workflow-run-changed` invalidation: desktop and `/events` SSE receive
`{repo_path,payload:{runId,sequence}}`. Low-frequency invalidation reuses the
existing event bridge; no token stream or extra WS is needed. Clients re-read
inspect/events by sequence after notices and reconnect, including final results
or effect settlement after a run ended. A label or model selection is never an
approval. Backend/native providers retain current rights and original-effect
reconciliation responsibility.


Slice F exposes `start_graph {target:{type:story|plan,id},expected_revision?,definition_id,definition_revision,request_id,limits?,secrets?}` through the existing owning-daemon service. `secrets` is a map of environment names to values for the agent children of this run only (PTY spawn environment and ACP connection environment). The values stay in daemon memory: run state, events, receipts, prompts, the launch journal and logs hold the sorted names only (`secret_names` on the run snapshot). `TUIC_SESSION` and `TUIC_PARENT` are refused. Completion, cancellation and a daemon restart drop the binding; a later agent launch of a run whose binding is gone fails before spawn and pauses the run. Story starts require the current native revision and pin the selected publication; the request ID is bound to its payload. Omitted limits use Rust defaults. Public plan starts use the same graph-root entry point and slice E dispatch. The Plans and Stories dialog has no plan start control; its selector handles stories only. The `workflow action=run` MCP entry uses an inline schema generated from `RunAction` and the public `RunCommand` variants; it returns the same scoped snapshots and cursor-ordered events as IPC/HTTP. Run history shows pinned activations, decisions/evidence, repair counters, pause targets and complete event payloads across pages. Graph recovery uses `resume_graph {execution_id,activation_id,resolution}` after answering pending input; pause and cancel use the existing sequence-fenced commands. Legacy runs offer inspection and cancellation in the UI. No new persistence or client scheduler is added.

Workflow definitions are owned by a canonical project path and stored in `tuic.sqlite3` under the TUICommander configuration directory. A definition has a mutable draft revision and immutable published revisions. Editing a draft uses an expected revision; publishing validates the graph, resolves pinned story-template revisions, and inserts a new published row in one SQLite transaction. A run must pin a published revision; this definition layer does not execute nodes.

Each definition has a `closure` policy. Existing records migrate to `human`, and new drafts default to `human`; this legacy policy name means an explicit approval transition, which may be performed by any trusted caller. `update_closure` edits a draft with an expected revision. `automatic` publishes only for a story delivery graph that has a Gate node whose `pass` edge leads to the Judge and a pinned `evidencePolicy`. No person moves an automatic story to Review: when the implementer reports completed and the story is still in progress at the reported revision, the run checks exactly the non-manual criteria that report proved and submits the story, as the managed actor `workflow:<implementer attempt id>` in the story transition history. It does this before the reviewer starts, so the review binds the submitted revision. A retried turn resumes a submission that a lost response interrupted only when every later story transition is that actor's own criterion check. The run never checks a `[MANUAL]` criterion; such a story moves to QA, and the run pauses with `Story <id> awaits manual QA` before any reviewer starts. The Judge then closes the story only when the gate passes and the reviewer's typed evidence validates (GREEN checks, REALITY); a story with a `RED:` criterion also needs RED proof. Under automatic closure the daemon, not the reviewer, runs the RED test: the reviewer's RED command must extend a pinned `requiredChecks` command, and the daemon runs it in a detached checkout of the pre-fix commit. It records a durable `RedReceiptRecorded` receipt (argv, commit, tree, exit code, count of output lines naming the test, log digest). The Judge replaces the reviewer's reported exit code, match count and log digest with the receipt; a missing receipt, a zero exit or no matching line leaves the story in Review. A failed gate or missing proof leaves the story in Review with the reason on the run. Published revisions retain their pinned closure policy.

A definition also pins `requiredChecks`: up to 16 check commands, each with a stable ID, an `argv` array, and a timeout of 1–600 seconds. `update_checks` edits the draft with an expected revision; publication stores the exact set on that immutable revision. Commands invoke executables directly, without a shell. `execute_check` runs a pinned check in the assigned, clean story worktree and appends a durable `CheckRecorded` event with command, exit code, branch ref, commit/tree digest, and duration. A failed command also receives a receipt, but it cannot authorize integration. A changed worktree or ref makes the receipt stale.

The graph contains stable node IDs and directed edges. Node kinds are Start, Agent, Create Stories, Story Dispatch, Judge, Gate, Pause, Loop, exclusive Join, Fork, all-Join, For each, If/else, Notify, and End. An Agent carries a role, prompt template, and a bounded list of supported capabilities. Story Dispatch is a plan-only node that pins a published story definition ID and revision in the same project. Create Stories is plan-only. Join is story-only, with at least two incoming branches. A Loop is the only source of a back edge and requires `max_iterations` from 1 through 100 plus `repeat` and `exhausted` edges. Judge requires `yes`, `no`, and `uncertain`; Gate requires `pass` and `fail`; Story Dispatch requires `completed` and `blocked`. Invalid references, duplicate or unreachable nodes, missing outcomes, and other cycles are rejected on publish. A node is reachable through an edge or as the `resume_to` target of a reachable Pause. The optional `layout` object maps node IDs to Designer canvas positions (`{x, y}`, unsigned 16-bit). It is omitted when empty and execution never reads it.

The first list or explicit seed action inserts `Story delivery` and `Resolve plan` once per project. The latter pins revision 1 of the former. Fresh story and plan seeds both pin the repository-integrity check (`git fsck --connectivity-only --no-progress`, 300-second timeout), so their drafts can be published and their runs perform deterministic final verification. Projects can replace this baseline with their own checks in a new revision; clearing every check still prevents executable publication. Both remain editable as drafts; a new published revision does not rewrite an older one.

Desktop IPC command `workflow_definition_action` and HTTP `POST /workflows/definition/action?path=<project>` call the same Rust service. Actions: `seed_templates`, `create_draft`, `list_drafts`, `get_draft`, `update_draft`, `update_closure`, `update_checks`, `publish`, `get_published`, `save_file`, `load_file`. The MCP `workflow action=definition` entry exposes the two file actions to the calling managed session's project. `update_closure` and `update_checks` have no Designer control. The action is a JSON object tagged by `action`; replies are tagged `{ type, value }`. The Plans and Stories dialog has a Designer tab for draft selection, pointer drag (mouse, pen, touch) or button-based node addition at canvas positions, Author presets, For each and Splitter regions, keyboard or pointer node moves, outcome-link editing, node inspection, saving and publishing. The backend remains the authority for graph validation at publication.

## Structured script adapter (007-7ce3, staged)

The internal [script activity contract](workflow-script-interface.md) uses the
existing owned-process executor and neutral effect ledger. It validates a
versioned fenced JSON result, keeps stderr separate, bounds execution/IO and
retains mutation uncertainty across loss and cancellation. Custom descriptors
remain generic catalog data. Production host installation, neutral public
transports and Designer rendering remain their respective consumer stories.

## Neutral execution ledger (004-2809, staged)

The internal neutral ledger records control decisions, prepared activity inputs
and subject, validated immutable results, condition provenance, absolute wait
deadlines, cancellation, duration expiry and activation-limit exhaustion.
Commands use the same RuntimeOwner lock and RunStore writer transaction, with
expected sequence and exact command-payload identity. Inspection resolves retained
events without the current catalog or a story backend; a duplicate command returns
its original receipt projection. A completed result cannot be replaced, and a
terminal run rejects late completion. Checked timestamp addition rejects overflow.

Ordinary actor turns use a disposable verified projection. The writer transaction
checks its committed sequence and tail digest before appending. A missed tail
recovers by replay; `RunStore::neutral_execution` remains the explicit full-history
integrity audit. Inspection reuses the fenced projection.
The cache retains at most 64 running projections and removes terminal runs.
Eviction changes recovery cost only, never the ledger or command identity.
Cursor pages use a sequence-bounded SQL read and verify only selected event
identities and hashes. The synchronous actor turn and completion reducer execute
on blocking workers. A committed decision wakes its own run; releasing a claimed
resource wakes all runs. Host installation and rebinding keep their global wakes.

New preparation rows use storage version 1 and retain a publication pin, activity
index, attempt fence, resolved inputs and subject instead of repeating publication,
descriptor and configuration bodies in each command and decision. Decoding resolves
the descriptor and configuration from the run's retained closure and checks the
publication hash. Mediated model-tool contracts remain small retained bodies,
checked against their parent's retained tool policy during replay. Runtime effect views share the publication through `Arc`.
Transport event shapes, semantic event hashes and exact command receipts do not
change. Whole-body history remains readable. Replay compares decision structure
without comparing failure diagnostics; it applies the stored decision as written,
and its event and command hashes are still verified.

The authored owner integration adds collection item, fork branch and loop
iteration fences, immutable settled scope outputs, and retained subflow frames.
The existing actor selects the persisted contract before any legacy scheduler,
backend gate, health check or effect path. Neutral restart enumeration shares the
same owner and mailbox. Startup enumerates neutral identities without replaying
all histories; each actor verifies its own run, so one corrupt payload does not
block healthy recovery. Every ordinary actor return releases its mailbox entry.
Only dispatched unresolved ancestor work consumes nested execution capacity;
prepared siblings cannot block their active child frame. Storage errors leave the
cursor retryable; only deterministic Step decision errors become run failures.
Each actual invocation requires a current backend context
and exact host registry, including resolved child arguments and non-amplifying
subflow context derivation. No context or grant is stored in the event stream.
Missing host services refuse execution rather than bypassing their invariants.

The profile workflow owner lock also selects the process that starts automatic
worktree cleanup, archive retention and GitLab workflow polling. Both desktop and
headless boot defer these services until ownership is acquired. A standby runs
none of them and starts them after the previous owner releases the lock, so an
expected standby admission refusal is not reported as a GitLab polling error.
The GitLab polling task is cancelled on owner drop or daemon shutdown.
This does not merge live PTY registries across processes or serialize a Keep
request sent to a different process with the owner's automatic archive.

Run-store schema 21 prevents an older owner from ignoring execution decisions;
existing rows are not migrated. Focused runtime validation passed, including
corrupt-history isolation, contract-read error recovery, nested collection/subflow
execution and refused SQLite-write retry. This internal integration does **not**
enable a public neutral start or operational cutover. Preparation is not admission or a dispatch permit. A persisted dispatch
claim is never automatically invoked again after restart. The only exception is an
operator answer: a read-only script, or a `host.model` request with no tools,
whose result was lost asks "run again or abandon" and, when approved, dispatches
the same effect key once more (see `workflow-script-interface.md`). The question
names the activity and the uncertainty diagnostic, and is raised once the
effect's own reconciliation settled, not at the run deadline. A model rerun binds
a fresh session; a model that never bound a session keeps its original diagnostic
on reconciliation. Full effect correlation,
approval, uncertainty resolution and native stop/resource observation belong to
005; real native service adapters and freshness evidence remain required by 008.

### Run-wide effect quotas

Neutral start and trigger limits accept an optional `effect_quotas` map. Use the
pinned handler name as the key, without its version, or `loop:iteration` for all
loop iterations, including the first. For example:

```json
{"max_activations":300,"max_concurrency":2,"max_duration_ms":60000,"effect_quotas":{"native.story.create":100,"native.agent.worker":24,"loop:iteration":10}}
```

A value of zero refuses the first reservation. Missing keys are uncapped by
this map; activation, concurrency, duration and native adapter limits still
apply. The same run ledger counts adapter and model tool preparations, subflow
entry, and loop iteration reservations across all frames and fan-out branches.
Reservations are not refunded on failure and replay does not reserve again.
An operator-approved rerun of an existing intent keeps the same reservation.
When an otherwise admissible reservation would exceed a quota, the ledger
records a terminal `limited` status naming the kind instead of reserving it.

## Neutral run persistence (004-2809, staged)

The neutral runtime contract is under implementation, not an operational cutover.
Its internal start boundary belongs to the existing `RuntimeOwner` lock and
`RunStore` database. Run-store schema 20 adds `neutral_workflow_runs` and
`neutral_workflow_events`; it does not convert legacy runs or invent their
execution positions. Older builds must refuse this database version.

A start retains the verified root and descendant publication bodies, the union
of exact descriptor bodies (including schemas and handler versions), inline
configuration/prompt text, normalized typed inputs, optional subject, and generic
activation/concurrency/duration limits. The first sequenced event is immutable
and content-checked on inspection. No plan, story, review counter or compiler
policy is needed. An exact project/request-ID retry returns its original run
without consulting today's catalog or handler registry; changed arguments refuse.
The immediate transaction rechecks that identity before inserting the run/event.

The original 004A persistence slice did not dispatch activities or wake an
actor, and stored no host context or grant. The subsequent 004D owner integration
above now supplies control-flow routing, resolved per-activity admission,
activation/attempt fences, durable scopes and restart-safe scheduling. Current
authority and handler availability are checked at each actual host-port dispatch;
retained bodies are never permits. No new IPC/HTTP/MCP start surface is exposed
by this internal integration.

### Initiating-session workflow mail

See [Initiating-session workflow mail](workflow-mail.md).

## Legacy engine removed (3034-365e)

Superseded on 2026-11-21 by [Persistence](persistence.md): the stores below were
replaced without migration and their `.legacy-workflows.bak` copies are deleted
at startup. The table records what the 3034-365e build removed.

The role/kind graph engine, its definitions, runs, bindings, host routing policy,
migration converter and run history are deleted. Only the neutral engine and the
automations prompt scheduler remain. On the first start of this build each store
writes one backup next to itself (`<file>.legacy-workflows.bak`, SQLite
`VACUUM INTO`; `automations.json.legacy-workflows.bak` for the JSON file), then
drops the legacy data:

| Store | Removed | Kept |
|---|---|---|
| `workflows.sqlite3` | every `workflow_*` table and `neutral_migration_conversions` (user_version 1) | neutral drafts, publications, presets, reusable operations, neutral trigger bindings |
| `workflow_runs.sqlite3` | every `workflow_*` table and the `commands`, `command_observations`, `command_resources` journal (user_version 23) | `neutral_*` and `native_*` tables |
| `automation_runs.sqlite3` | review heads, event keys, event decisions and every run whose trigger is not `scheduled` or `manual` (user_version 2) | prompt schedule runs and their deliveries |
| `automations.json` | `pull_request_reviews`, `event_intake`, `triage_executor` and the definitions only those engines could start | prompt schedules |

An existing backup is kept, so a later start never overwrites the state taken
before the first removal. No live legacy run survives the upgrade.

## Neutral reusable operation contracts (002-eeb6)

The internal catalog supports host-owned native descriptors and project-owned
reusable script/subflow descriptors.

Built-in contracts resolve by exact activity ID, version and pinned digest in
the existing catalog. Release tags v2.1.0 through v2.1.6 contain multiple bodies
under some `@1` IDs; each released body remains available, including all three
worker bodies. The pin selects the schema and declared outcomes. A changed
released contract gets a new activity version; its handler
version stays shared when execution is unchanged. Released `@1` bodies remain
available for `agent/role`, `github/pull_request.review`, `inbox/approval`,
`github/pull_request.check_gate`, `github/pull_request.snapshot` and `native/agent.worker`; their changed bodies
are `@2`. No publication or database rewrite is required. Digests still reject
unreleased or altered bodies with a conflict that names the publication and asks
the operator to publish it again. Current approval, budget, role and native
admission checks apply to every body; denial, exhaustion and loss never become
success.

Model-request and agent-role pins also cover the ego executable and profile in
Settings > General > ego. Changing either setting leaves the old publication
refused; the error also allows for a changed activity contract, since the pin
does not retain the old descriptor body. Restore the original settings or
publish the saved draft again. Publish reuses a revision only when the draft
revision and its currently resolved descriptor pins are unchanged. Changed pins
create the next revision under current host admission checks, without rewriting
old publications. Existing trigger and permission bindings retain their pinned
revision and must be updated separately. Literal request/profile requirements
still apply to the draft being published.

The catalog response contains a default body for each available ID/version in
`activities` and only the newest versions in `latest_activities` for the Designer
palette. Publication resolution selects the exact body from its digest. A draft has no
digest: validation, preview and publishing use the released body whose outcomes
match the ports that the draft routes. New PR-review and CI-wait templates select `@2`. An explicit
old pin remains readable; it is not silently upgraded.

Every released body uses current approval, role, check and native admission
limits. A declined inbox approval or PR review routes `declined` only when the
pinned body declares it; otherwise the run fails. Bodies that declare
`timeout_ms` accept the bounded approval deadline and route `expired` only when
that outcome exists. Check-gate bodies with `blocked` use it for pending or
failed checks; other released bodies route `pending` or `failed`. Role bodies
that declare `exhausted` route it; other bodies fail on the same budget limit.
Worker bodies accept `stop_on_report` and route attention or loss only when
those fields and ports exist. An input request or agent error otherwise routes
`idle_without_report`; loss without `lost` fails. No worker is relaunched.

Each descriptor declares its typed config,
inputs, outputs, subject, named outcomes, exact handler name/version and execution
policies. Instance configuration is data, not a second schema language.

`WorkflowStore::save_reusable_operation` appends immutable versions in the existing
workflow database. Creation expects version 0; updates name the current version
and insert its successor. A descriptor version other than `expected_version + 1`
is an HTTP 400 refusal that names both versions. Exact-version reads verify
row/document identity, content, target interface and current handler availability. Native descriptors
cannot be saved through this user-operation seam. Save also refuses an ID already
present in the supplied catalog; exact verified reads may reuse an identical
existing operation but reject a conflicting body.

Publishing a workflow with an invalid script policy also returns HTTP 400.
Other script handler errors are not treated as caller errors by default.

The backend-owned `HostRegistry` binds exact handler versions to Script or Subflow
through `register_reusable_handler`. A descriptor cannot select an available
native, wrong-kind or unregistered handler version as a reusable target. Save,
read, project-catalog construction and publication/dispatch preflight enforce
that binding before invoking an adapter. This is a host routing invariant, not
permission supplied by descriptor capability strings or workflow JSON.

`build_project_catalog` combines the host catalog with verified stored operation
versions for one project. It refuses every ID collision with a host entry and loads
all operation descriptors. It verifies descriptor pins and handler availability
without reading unrelated subflow targets. Validation
checks the selected operations; publication and start resolve their complete
subflow closure before effects. Thus an unreadable saved subflow blocks only its
users, dependencies need not follow row-sort order, and old versions remain
available for publication pins. It is an internal store-backed consumer, not a public route, runtime adapter or plugin loader.

A script target contains the existing version 1 explicit shell invocation with a
nonempty interpreter and inline source, each at most 32768 bytes and without NUL.
Descriptor content pins cover the source. The exact trusted handler name/version
is the handler pin; interpreter paths are not executable-byte attestations.
External script/prompt asset resolution is not implemented by this contract.

A subflow target names an exact same-project publication revision and content
hash. Its descriptor IO, subject and named outcomes must equal the child interface;
explicit mappings remain a separate data-contract concern. Publication closure
includes these target edges and checks every interface and pin, with the existing
depth 8 and 32 expanded-edge limits. Later child revisions do not retarget an
existing operation or publication. Neutral publication format 11 retains a required
explicit control graph to the correlated fork/join scopes, return bindings,
typed loop-carried results, bounded collections, named conditions, instance input
bindings and declared outputs/outcomes. Earlier internal formats are refused,
not migrated.

The output validator rejects unknown outcomes, missing required fields and wrong
types. It does not run a process or advance a graph. Root dispatch preflight also
refuses descriptor-backed subflows until child arguments can be resolved. Saved
operations, presets and pins grant no permission. Runtime effect-boundary checks,
script execution, Designer and transport authoring are not delivered
by this internal slice. Explicit data projections are described below. Inline prompt text remains content-pinned; arbitrary
handler interpretation of configuration strings is not proved safe by storage.


## Neutral outcome control declarations (004-2809, staged)

`control.nodes` maps stable node IDs to start, end, activity, condition,
collection, fork, loop or timer-wait declarations. `control.edges` maps each
source node's named outcomes to target node IDs. Publication and verified read
require exactly one start, reachable nodes, declared end outcomes, and a complete
acyclic ordinary graph. Repetition belongs only to declared bounded scopes.
Each instance and scope has exactly one control owner; a scoped body cannot also
be dispatched as an ordinary graph activity.

Activity ports come from the pinned descriptor, not a kernel business-outcome
switch. Conditions require `true`, `false`, and `unknown` edges. Collections and
forks require `complete` and `blocked`; loops require `complete`, `exhausted`,
`unknown`, and `failed`. A loop evaluates its declared condition after a
completed body traversal. Timer waits use the existing workflow duration ceiling:
1 through 604,800,000 milliseconds (seven days), with a `next` edge. The same
shared ceiling bounds neutral run duration; the existing duration limit in seconds
is unchanged. Values such as `i64::MAX` are not useful bounded waits and refuse
publication. Actual timer scheduling must also refuse absolute-deadline overflow
with checked arithmetic before persistence. End nodes name declared workflow outcomes and have no outgoing edge.
Missing or extra ports, unknown targets, ordinary cycles and omitted declarations
refuse publication.

These declarations are not a second scheduler or a dispatch permit. Actual
same-owner traversal, resolved host admission, durable results/scopes/timers and
restart fences remain under implementation in 004. Test-only data-contract
fixtures author explicit control declarations before calling the same publication
validator; no implicit graph or old-format runtime fallback exists in production.

## Explicit scope output sources (004-2809, internal)

Publication format 11 adds `scope_output { scope, field }` to the ordinary data
source contract. Save and verified read derive scope schemas before checking
mappings, conditions and workflow returns. Collections expose integer counts,
`state`, and ordered `items`; forks expose `state` and a `branches` object of
arrival states; loops expose their declared typed carried fields. Unknown scopes,
unknown fields and incompatible types refuse. Collection sources and loop initial
bindings can read earlier scope results. Dependency checks expand a scope source
to every body producer, including all fork branches, so own-scope and cross-scope
cycles refuse. Only explicit loop result bindings cross an iteration boundary.

Resolution receives a separate immutable scope snapshot context, never synthetic
activity outputs or root-input substitution. A scope with no settled snapshot is
Unknown, not false or a default. An omitted optional carried field is Absent,
not null. Settled collection items retain source order, state, named outcome,
present output values and explicit absent field names. Failed and skipped items
retain their diagnostic or reason instead of fabricated success output. Scope
and underlying data provenance remain data, not authority. Pending collection or
fork folds cannot produce a settled scope snapshot.

## Nested projection and object sources (003 extension)

Two data sources compose native requests from runtime receipts. Bindings, loop
and collection inputs, and conditions share them; there are no expressions,
functions, defaults or arithmetic.

- `projection { from, pointer, value_type }` reads an RFC 6901 pointer inside one
  `workflow_input`, `activity_output` or `scope_output` field of type object or
  array. Nested values are opaque in the shallow schema, so the projection
  declares its type; publication checks it against the target like any other
  source. At run time a missing path is Absent (a required target then refuses),
  and a present value of another type is Unknown: a binding refuses and a
  condition decides `unknown`. Provenance is the base field provenance.
- `object { fields }` builds an object from named member sources. An Unknown
  member makes the object Unknown, Absent members are omitted, and provenance is
  the union of member provenance.

Dependency, self-dependency and collection-body checks expand both variants to
their base sources. A loop result must still be a direct body output. The
variants are additive inside publication format 11: existing publications never
contain them and parse unchanged. Example: a condition compares
`{"source":"projection","from":{"source":"activity_output","activity":1,"field":"receipt"},"pointer":"/assessment/decision/outcome","value_type":"string"}`
with the constant `"accepted"`. The Designer edits both variants as JSON.

These are source/schema/value contracts, not durable scheduling proof. The
single run owner must still check current run/scope/generation and item
activation/attempt before publishing a snapshot, persist it, and fence release
across restart. Fork arrival-state projection does not invent activity outputs
that the join fold has not retained. No runtime dispatch, migration, cutover or
external effect is enabled by this slice.

## Neutral input projection contracts (003-e678, internal)

A neutral definition may declare `input_bindings`, keyed by the instance ordinal
in its immutable published vector. Each target field explicitly selects a workflow
input, another instance output field, an explicit scope output field, or a JSON constant. This is a top-level
projection, not an expression language. Save and verified read reject unknown
source/target fields, missing activities, self references, incompatible types and
required targets without a guaranteed source/target default, and ordinary data
dependency cycles (including indirect cycles). Integer data may feed a
number field. Bindings and constants are covered by the publication content pin.

Resolution uses immutable producer snapshots, never completion order. A producer
without a result is unknown and cannot be replaced by a default. A completed
producer may omit an optional field (absent); a target default then applies. A
producer schema default does not guarantee an optional output at this snapshot
boundary, so it cannot satisfy a required target with no target-owned default.
Workflow input defaults are resolved before projection and do supply a guarantee.
Explicit JSON null and empty arrays remain present values: null is accepted only by an explicit `null` field type, never as an absent
required field, while an empty array remains empty. Null defaults are refused
because the current stored `Option<Value>` default field uses null for no default;
bind an explicit null instead. Projection
preserves supplied provenance and adds its declared source. Provenance is data,
not authority or evidence of a trusted source.

The root-only admission preflight resolves workflow/constant projections before
calling host ports. Upstream-output projections remain unknown without producer
results; it cannot admit them by reusing root arguments. This is not an executor,
subflow invocation, collection scheduler or live authority proof. Concrete runtime
snapshots, every-dispatch checks and sensitive sink admission remain required by
004/005/008. The 003 collection and structured-return contracts are pure data
contracts, not proof of their runtime execution. No public route or Designer
action is added here.


### Closed typed conditions

Named condition contracts share the mapping sources and provenance. Publication
and verified read validate all source fields and operand types. The closed
operators are `exists`, `compare` (equal, less, less-or-equal, greater and
greater-or-equal) and array `contains`. Ordered comparisons accept numbers or
strings only. Scalar numeric comparisons preserve adjacent large integers rather
than rounding both through floating point; mixed integer/number comparisons
compare their numeric value. Other equalities use typed JSON structural equality.
Array membership does not coerce strings to numbers; its elements remain opaque
under the shallow array schema. No code/expression operator is accepted.

Evaluation returns true, false or unknown plus the union of input provenance.
`exists` is false for a known absent field, unknown for a pending producer, and
true for present null, false, an empty string or an empty collection. Other
operators return unknown for absent or pending operands, never false. Runtime
branch routing and unknown/error handling remain the responsibility of 004; these
internal contracts do not schedule any successor or confer authority.


### Bounded collection contracts

Internal neutral definitions declare named `collections`. Each ForEach binds an
array from a workflow input, a constant or any activity output. It declares the
item type, body instance ordinal, distinct item/index input fields, positive
`max_items` and `max_concurrency` (not greater than `max_items`), empty-input
behavior (`complete` or `blocked`) and partial-failure policy (`collect` or
`blocked`). Publication checks the source type, constant items and limits, scoped
body ports, conflicting ordinary bindings and ordinary dependency cycles that
include collection sources. One body instance belongs to one collection scope.

Expansion validates the complete array before producing any items. Unknown,
absent and null sources are not empty arrays. Duplicate values remain separate
items, identified by run, scope, generation and source index. Item/index values
retain source provenance. The execution owner must retain that immutable source
snapshot across replay; a new traversal has a new generation.

Aggregation folds an immutable result snapshot into source order, never completion
order. Pending, completed, failed and skipped items remain explicit. Optional
omitted output fields remain absent, not null. Typed output/outcome validation
rejects malformed completed items. Foreign run/scope/generation, duplicate item
results and out-of-range indices refuse. A missing result leaves the aggregate
pending. These are deterministic data contracts, not callback admission or a
scheduler: durable activation/attempt fences and join release belong to the
execution owner. No API pagination, external service execution or live authority
has been proved by these contracts.


### Typed loop state and structured returns

A loop contract declares its body instance, positive `max_iterations`, carried
object schema, initial projections and current-body result projections. Carried
fields are scoped body inputs; ordinary mappings cannot overwrite them. Initial
projections may read workflow data or earlier activity outputs, but not that
loop's own body. Subsequent state projects only the current body's outputs, with
required/type validation and provenance retention. State snapshots carry run,
scope, generation and completed-iteration identity. Zero denotes the initial
state; exceeding the declared bound refuses. Persistence, immutable per-iteration
output selection and traversal admission belong to the durable execution owner.

Workflow `output_bindings` explicitly project the declared structured output
schema. Publication rejects unknown/incompatible sources and unbound required
outputs. The same return resolver serves a root or reusable subflow and retains
field provenance. Data projections do not grant workspace, artifact or credential
rights; the trusted host must check actual references and inherited authority at
every dispatch. No native authority check is claimed by this data contract.


### Explicit data references and child context

Typed fields may use `workspace_reference`, `artifact_reference` or
`credential_reference`. Their closed JSON values are respectively
`{"reference":"workspace","id":"..."}`,
`{"reference":"artifact","id":"...","revision":"..."}` and
`{"reference":"credential","id":"..."}`. IDs and artifact revisions must be
nonempty. Extra fields (including embedded credential material) refuse. The
`reference` tag denotes an explicit typed reference, not a generic object cast.
The host resolves these opaque IDs through its existing services. Values and
provenance never establish current access or artifact freshness by themselves.

Reference defaults, constants, projections and returns use the same schema
checks. Only fields explicitly typed as references enter the host's
`ReferenceInputs`; an opaque object does not implicitly select a workspace or
credential. This contract does not read any credential store or resolve secrets.

`HostRegistry::subflow_context` validates resolved inputs and the backend-owned
subflow handler kind, then asks the trusted parent context to derive a child
context. The default implementation refuses rather than silently sharing the
parent. Host implementations must not widen the parent's effective authority.
Derivation is not a dispatch permit: the execution owner must still run current
host admission at every child dispatch, including actual reference/freshness and
sensitive-sink checks. These are internal interfaces; real native-authority and
revocation proof remains with the implementing adapters.


### Neutral fork/join contracts and data demonstration

Named `forks` declare at least two distinct body instance ordinals, stable branch
names, required/optional outcome policy and positive `max_concurrency` not greater
than the branch count. A body may target a pinned reusable subflow. Body ownership
cannot overlap another collection, loop or fork scope. All iteration/fork scope
names are unique. Conditions retain their closed true/false/unknown decision
contract; an unknown predicate is never an implicit false branch.

A join snapshot names the exact run, scope, generation and each branch's current
activation/attempt owner. Every branch must arrive, including optional branches;
required failure/cancellation/skip makes the settled result blocked. Optional
failure remains visible but does not change the configured required outcome.
Identical duplicate arrivals are idempotent; conflicting, foreign or stale
arrivals refuse. This pure fold does not persist or emit a release. The durable
owner must commit join release once across restart and fence callbacks before
invoking it. Named regressions include out-of-order aggregation and
`stale_results_cannot_satisfy_a_later_join_snapshot`; durable replay/duplicate-release
proof remains with the execution owner.

Settled collections expose typed `total`, `completed`, `failed`, `skipped` and
`state` summary fields with scope-result provenance. Pending collections cannot
produce final summaries. `complete` means all results are known, not that every
item succeeded; conditions can inspect failure counts. Full per-item results and
absent outputs remain in the aggregate rather than being replaced by counts.

`data_contract_demo_tests` composes a documented list-response projection, pinned
structured identity-subflow return, bounded per-item collection, source-order
aggregate and closed summary condition using real internal functions. The fixture
README records the official source and the failed public API probe. This proves
contract composition only: actual HTTP pagination, scheduler execution, current
native authority and integrated transport behavior remain mandatory in their
implementing layers. No live API or external-write success is claimed.

The current `check_dispatch` method is root/workflow-input-only preflight, not
per-activity resolved admission. It has no upstream-output or scoped activation
snapshot, so activity-output bindings and required item/index/carried inputs
refuse. Unbound, unscoped activity inputs retain the inherited root-field-name
identity compatibility; this is not explicit mapping proof. The execution owner
must validate each activity's fully resolved arguments before every actual
dispatch rather than treat whole-publication preflight as an effect permit.
Collection `ItemIdentity` covers run/scope/generation/index, not activation/attempt;
the durable owner must fence each item's current activation/attempt before
accepting its result. The fork snapshot's stronger owner check does not supply
that missing collection runtime fence.

### Neutral asynchronous effects and approvals (005)

On phone and desktop, opening a workflow approval dialog ends the toast for that
approval. Toasts for other approvals and events remain visible. The pending
approval stays in the activity inbox when the dialog is closed with Later.

The internal neutral host port now separates pure effect preparation from
invocation, reconciliation and cancellation. The existing owner commits the
exact retained publication, descriptor, configuration, resolved arguments,
optional subject and full attempt/scope fence as an immutable effect intent.
Its digest is the callback correlation. Intent and correlation commit before
adapter entry; neither retained intent nor an approval replaces current host
admission. Preparation must remain deterministic for the same resolved
invocation, including the absolute approval deadline; resumed approval must not
regenerate a relative-to-now deadline. Native provider installation and real
authority/freshness evidence remain in 008. Public desktop/HTTP/MCP authoring and inspection remain in 015.

An adapter observation is pending with an immutable handle, completed with a
schema-validated known result, or uncertain with a diagnostic. Stop evidence is
separate. A transport error or invalid completion cannot prove that an external
write failed. Such observations leave the effect uncertain, hold conflicting
resources and do not supply graph output. Recovery observes the original handle
or precommitted correlation; it never reinvokes the operation. An early callback
cannot be overwritten by a later pending acknowledgment. Committed results are
immutable, and foreign argument digests or attempt/generation fences are refused.
A valid owned effect may settle after its graph frame has closed: its result and stop
evidence release ownership without advancing or reopening that frame.

Questions bind the exact effect digest and a monotonically increasing revision.
The first valid committed answer wins; an expired, stale or already answered
question cannot grant approval. A declined or resolved attempt cannot be reopened
by a question revision. An approved question that expires while waiting for a
resource or dispatch slot fails that branch before adapter entry. Invalid initial
host preparation also records a local failure so independent branches can proceed.
A question waits only its own branch. Prepared, waiting and uncertain work does not occupy a dispatch permit, but actual calls
still obey the scope/root concurrency limits. Independent read-only diagnosis
may continue while conflicting mutations remain blocked.

Run-store schema22 adds only a transactionally maintained resource projection
of this ledger. Trusted preparation supplies mutation classification and resolved
resource keys. Native adapters retain their own permission and ownership checks;
the projection is not a replacement sandbox or another queue. Mutation claims
commit with dispatch. A conflict commits a `resource_wait` effect event and snapshot
field with `resource`, `owner_run` and `owner_effect`; inspection and run cursor
notifications expose the wait. An unchanged conflict does not append more events.
Claims release after a validated known result AND proven stop, or explicit terminal
mutation reconciliation. A preparation with `hold_resources_for_run` instead passes
its claim to the run (`effect_id` `run-hold`): the run's own later mutations take
it back without a conflict, other runs wait, and the run releases it in the
transaction of the event that ends the run, which also wakes waiting runs. A claim
still named by an unsettled effect stays until that effect settles. Cancellation and run expiry can request stop but cannot
prove rollback or release. Late stop/result observations remain inspectable on an ended run and
cannot reopen its graph. Existing domain-shaped questions and the Git-specific
command journal are not called as generic neutral services.

To reconcile an uncertain mutation after its run is cancelled, expired, failed or
otherwise ended, inspect its retained invocation and reconciliation procedure first.
Stop the original operation and complete that procedure, then submit
`resolve_mutation` with `run_id`, a fresh `command_id`, `expected_sequence`, the exact
`key` and nonblank `evidence` (at most 4096 bytes) explaining the
reconciliation. The existing effect-answer authority check applies; the bot that
started a delivery passes it as the Owner while its delivery permission is valid.
That check needs the in-memory trusted run binding. After a restart, automatic
trusted rebind restores retained caller context; retry `resolve_mutation` after
binding recovery. If the run remains unbound, the refusal (404) tells the operator
to send its original start request again with the original caller and project,
then retry. Neither the hint nor inspection grants authority.
The backend requires either a retained `observation.stopped` or, for a pinned
script, successful `original_stopped` proof from its installed host. The latter
also recovers an ended in-flight effect whose completion callback was lost.
Operator evidence alone cannot release a claim. Missing proof returns a diagnostic
that names the effect and asks the operator to stop the original operation and
complete its retained reconciliation procedure. Remote adapters without recorded
stop evidence or a service-specific proof remain blocked.
The command records `mutation_resolution: {evidence, stop_proof}`, where
`stop_proof` is `recorded_observation` or `original_process_gone`, and releases only that
effect's claims; the original uncertain observation, procedure and terminal graph
remain unchanged. Late callbacks cannot replace the disposition. Active runs
and empty evidence are refused. No script or external write is
repeated. Every committed effect change wakes waiting actors; a released resource
needs no repeated start request. Exact receipt retries do not trigger another wake.

On non-Unix platforms, resolution requires a recorded stopped observation: the
host process probe cannot establish durable stop proof after restart. Resolution
may terminate and reap a surviving original process owned by this application.

### Neutral model ownership (006, implementation in progress)

The kernel can retain a host-pinned named-tool policy and bind the exact original
model connection, session and generation to its parent effect. Each original tool
call ID names one child effect in the same event ledger and resource projection.
Intent commits before service entry; identical duplicates read that retained
effect, while changed arguments, names or session generations are refused. The
host rechecks current admission before entry. Tools have their own bounded call
and concurrency limits and do not create graph activations. A validated parent
response remains retained until every owned tool effect has a known stopped
result. Recovery observes each effect identity separately, including children
that share their parent's graph-attempt fence.

Coarse workspace evidence captures the host-selected checkout, Git directory and
clean baseline. Artifact evidence pins a clean descendant commit/tree and exact
regular-file Git blob IDs. Path escapes, symlinks and uncommitted output refuse;
an observational scope refuses Git-visible changes. These checks prove committed
content, not interception of all shell writes, process termination or withholding
credentials. The caller must establish original-process stop independently.

Exact profile/settings and restricted host MCP wiring are implemented internally;
native provider installation and original provider-call continuation remain pending.
Reopening a kernel tool record and reconciling its write is distinct from resuming
the provider's original open call. A new prompt or model-generated retry does not
satisfy that requirement. Native service authority, public neutral transports and
cutover remain 008, 015 and 019 respectively. No live model call or native privilege
isolation is claimed.

The exact-request adapter now uses the existing ACP manager with a fresh,
per-connection MCP host and fixed `--no-tools --no-hooks --bare` launch flags.
Its strict request accepts an exact profile, model and effort, literal instructions
and context, the catalogue's shallow object output schema, bounded context/output
bytes and a whole-request deadline. The only unavailable-model policy is `fail`;
unknown settings and policies refuse. The adapter waits for each session config
option to appear, model first and then effort. An advertised option that does
not offer the requested value fails immediately and reports the option,
requested value and offered values. Both settings must be acknowledged before
the kernel binds the session and sends one prompt.
Complete JSON output must satisfy the declared schema; fences, prefixes, malformed
or oversized output fail without another prompt. The adapter awaits owned ACP
shutdown but does not call transport settlement proof of OS/workspace termination.
The activity entry constructs the narrow host; ordinary ACP connections retain
their existing launch behavior and host catalogue. Original-call recovery remains
open and no provider is installed by this internal adapter.

The model activity entry now constructs its own scoped MCP host. `tools/list`
contains only the retained named descriptors and strict shallow input schemas;
`tools/call` never forwards to ordinary TUICommander MCP. Other methods and names,
missing/invalid lowercase SHA-256 `tuic/call_id` metadata, changed arguments and
stale ACP origins refuse. Correlation uses the stable ID emitted by the runtime's
durable tool item; the host does not derive a fresh ID from RPC arrival order.
Every call enters the existing kernel effect/admission path and waits on owner
commit notifications for a validated, stopped result from that ledger. Pending
handles are not tool responses. Uncertain original effects return explicit errors
without redispatch.

After restart, the original tool effects reconcile first. Once every owned tool
has a stopped, validated ledger result, the model parent can start a new exact
configured ACP request containing its original context plus recorded call IDs,
arguments, effect IDs and results. A durable continuation event fences the
previous session and result digest before prompting; old callbacks cannot write
through the replacement session. This closes the interrupted provider turn and
continues with a new prompt, rather than resuming an open provider RPC (Boss,
2026-11-11, A2 option B). Active original connections, missing/uncertain results,
expired/ended/cancelled parents, stale continuation commands and context overflow
refuse. Cancellation never starts a recovery prompt. Named tool admission and
run-wide call budgets persist across continuation; native authority is rechecked.
This has owned-file/SQLite/ACP fixture evidence, without paid-provider proof.


The restricted coarse entry deterministically returns
`restricted_execution_unavailable` before any process or session launch. Existing
Git hooks/PATH shims cannot enforce direct privilege withholding. The entry has no
request validation or original-handle reconciliation because it cannot start a
process; native installation belongs to 008. Artifact helpers pin content only and
cannot establish process stop. Individual commit/push/API receipts require explicit
native service operations in 008. This unavailable entry and artifact evidence do
not claim that a confined coarse-agent execution implementation exists.

## Installed Jira Cloud activities (011-2a30)

The internal `JiraHost` implements the existing neutral host port. It uses
`plugin_http_fetch_impl` and its account authentication, manifest consent,
destination checks and credential redaction. It adds no scheduler, credential
store, IPC command or HTTP route. Composition in 008, Designer authoring in 014
and public neutral transports in 015 remain separate work.

A backend-installed `JiraBinding` pins its site prefix, plugin, credential/account
reference, project ID and operation in the descriptor. Register each binding's
`descriptor` with the catalog and install it under its exact handler in
`JiraHost.bindings`. The host supplies `HttpAuthority`; network and write grants
are separate and rechecked before dispatch. An instance cannot change the pinned
metadata. Project writes share one resource key, so issue keys and numeric IDs
cannot bypass mutual exclusion. Cancellation supplies no remote rollback proof.

Each descriptor accepts a `request` object, parsed as the closed `JiraRequest`
union; operation must match the installed descriptor. Results are closed
`JiraResult` values under `result`. An issue result includes an account-scoped
canonical numeric `reference.id`, issue `key` and authoritative `fields`.
Issue input references contain `account` and Jira ID or key; cross-account and
cross-project references fail before mutation. Authentication is never a graph
input. These are Jira Cloud REST v3 contracts, not a claim of Data Center parity.

| Operation | Request data | REST and result |
|---|---|---|
| `lookup` | `issue` reference | GET issue; canonical issue result |
| `search` | JQL **predicate**, nullable `next_page_token`, `limit` 1–100 | POST enhanced search/jql; installed project predicate, typed issues and nullable opaque next token |
| `create` | `issue_type_id`, `fields` | Paginated create metadata, POST issue, GET canonical read-back |
| `update` | `issue`, `fields` | GET editmeta, PUT settable fields, GET read-back |
| `comment` | `issue`, plain-text `body` | POST ADF comment plus original-effect property; typed comment ID |
| `transitions` | `issue` | GET current transitions with field metadata |
| `transition` | `issue`, `transition_id`, `target_status_id`, `fields` | Current transition/required-field validation, POST transition, GET status/field read-back |

`fields` is a closed object: nullable `summary`, `description`, `labels`,
`priority_id`, `assignee_account_id`, and a `custom` map keyed by
`customfield_<numeric id>`. Omitted custom defaults to empty. Description/body
text becomes an ADF document; it is not interpreted as Markdown. Empty description
clears it. Custom values retain the tenant's JSON shape and Jira validates those
values. Project/type come from installation/create data; status uses transitions.
Metadata enumerates allowed fields and required create/transition values. Search
returns one bounded page explicitly; callers may feed its next token to the next
activity. Repeated/oversized tokens fail. Metadata and comment observation are
bounded to 20 pages of 100; an exhausted bound is an error. Responses are bounded
to 1 MiB each. There is no extra request/value byte cap; the existing account
HTTP owner retains destination checks and Jira validates service limits.

No request retries automatically. HTTP 429 reports Retry-After without repeating
a possible write. HTTP 204 is a successful empty receipt, followed by authoritative
read-back where needed. Transport errors, unexpected responses or failed read-back
leave the original mutation uncertain in the existing neutral effect ledger.
`ReadOnlyServiceObservation` identifies service-specific reconciliation, not the
shared HTTP callback protocol. Recovery checks current network authority and
observes the original dispatched effect even when its write grant was revoked:

- Create includes `tuic-effect-<original effect digest>` in labels. Reconciliation
  searches that label within the installed project, requires one match and verifies
  its label by issue read-back. Zero matches can mean search-index lag and never
  authorizes another create. Labels must be available in create metadata.
- Comment includes the `tuic.workflow.effect` property. Reconciliation collects
  numeric IDs from bounded GET comment pages, then reads
  their properties with POST `/rest/api/3/comment/list?expand=properties`. This
  documented POST reads existing comments; it never creates a replacement.
  Missing, foreign or duplicate IDs stay uncertain; a unique digest is required.
- Update and transition observe the desired field values/status. A match proves
  the requested state, not historical attribution to this particular request.
  Numeric integer/double representations compare by value. Expanded option
  objects compare supplied id/value fields, and option arrays match one-to-one
  regardless of order; ordered document arrays keep their order.
  A missing or changed state stays uncertain; no PUT or transition is repeated.

`classified_issue_create` maps the existing typed `GitHubIssue` snapshot and a
classification-to-issue-type configuration into ordinary request data: title to
summary, source URL/number/classification to description, and labels to labels
with each whitespace character replaced by `-`. Unknown
classification fails. It does not depend on GitHub trigger binding code or create
a Story root, and classification grants no write authority.

### Jira inventory and external evidence limits

The existing plugin owns lookup/detail, enhanced search, create fields/create,
edit-field/update, comment pagination/comment, transitions and Cloud ADF handling
(`plugins/jira/{client,provider,query,fields,adf}.js`). Rust cannot execute these JS
ports without another platform. The adapter reuses their REST contracts and the
existing Rust plugin/account client. The operation matrix and reuse decisions are
in the 011-2a30 worklog; no required Cloud operation was dropped.

Tests replay scrubbed real response bodies from
`plugins/jira/fixtures/cloud.json` (recorded 2026-10-27; method/path/status provenance
retained). Constructed faults/property/label/metadata cases are labeled as such.
Authoritative contract references, inspected 2026-11-11: Jira Cloud REST **v3**
[issues](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-issues/),
[enhanced search](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-issue-search/)
and [comments](https://developer.atlassian.com/cloud/jira/platform/rest/v3/api-group-issue-comments/).

No credentials or live writes were supplied/authorized. Live acceptance requires an
operator-authorized Cloud account/site, scratch project/type, metadata-required
custom fields, and consent for create/update/comment/transition plus read-only
lost-response recovery. Natural rate-limit behavior, marker persistence/search
visibility, current permissions, tenant validation and the new adapter's account
binding remain explicit live validation gaps. Fixture success does not close them.

### Internal GitLab connector slice (012-1981)

The installed `gitlab` v1 descriptors expose single issue/MR lookup, exact MR
`diff_version`, exact head `pipeline`, and a general `review_note`. Installation
pins the REST v4 root, numeric project and credential reference in the descriptor;
current host read/write grants remain separate. These are internal host adapters,
not new IPC endpoints or an activated trigger. Native composition and transport
publication belong to their respective rework stories.

Diff receipts verify head/base/start and refuse missing/collapsed/too-large file
sets. Pipeline receipts check the current MR head pipeline ID and exact SHA/base;
failed, canceled or skipped pipelines never return the successful outcome. Notes
include the reviewed head/base and original effect digest. The service cannot
atomically condition a general note on the current head; this is an artifact-bound
comment, not MR approval. A lost response retains the original effect/resources
and reconciliation never resends the note. No collection scan or latest-pipeline
scheduler is introduced.

HTTP and GitLab clients share the same final settlement policy: an unsuccessful
non-mutating read settles as a stopped, failed activity. A write error retains
uncertainty because the service may already have committed it.

`gitlab/event.rs` normalizes issue/MR/pipeline snapshots with original delivery,
installed project and source generation independent of delivery or binding edits.
The installed schema maps these fields into the shared `TriggerEvent` contract;
the backend `admit_gitlab_event` facade forwards to neutral admission. The ingress
owner must authenticate the delivery first. Shared bindings own typed mapping,
revision/enablement, durable generation dedup and replay authority. Unknown
merge-base stays absent. See
`src-tauri/fixtures/gitlab-workflow/README.md` for recorded/documented provenance
and exact live validation gaps. Inline discussion publication and MR approval are
missing and not required by the selected flow.


### Bounded correction composition (016-358f, phases A/B)

The internal `CorrectionRegion::definition` constructor lowers a selected pinned
subflow into an ordinary neutral loop. `max_corrections` excludes the initial
attempt: zero allows one body, two allow three. Checked addition rejects overflow.
The body contract has immutable `context`, pinned `criteria` and carried `state` inputs, optional
`repeat`, and an `assessed` outcome. It returns required `state` and optional
`repeat`. True requests another correction, false completes the assessment, and
absent takes the operator branch. Exhaustion also takes the operator branch;
known technical failure has its own exit. An assessment success is not permission
to publish or commit.

RuntimeOwner and RunStore remain the only execution authority. Committed loop
admission consumes a correction before dispatch; a failed replacement worker does
not refund it. Scope identity follows the retained metanode invocation, independent
of worker, head and leaf attempt. Replayed commands return their retained result;
old attempt fences cannot complete the replacement. Only the selected body repeats.
Issue, workspace and PR creation stay in the parent graph before the metanode.
The constructor cannot prove what an arbitrary user-authored body does internally;
publication inspection and native service authority still apply to that body.

`CorrectionPolicy::assess` accepts typed artifact-bound receipts and findings.
Provider/resource/revision identifies a source observation independently of polling
or webhook delivery. A previously consumed batch supplies no new completion.
Each configured criterion needs one current result. Missing, contradictory or
ambiguous results, missing reasons and `needs_decision` route to operator.
Relevant `correct` findings or failed checks request correction;
`ignore_with_reason` retains the rationale and source. Mixed or stale artifact
batches wait for current evidence. `advance_artifact` clears current review/check
and approval data while preserving consumed sources and historical findings;
previous outputs remain in the event ledger. It never changes the loop budget.
Uncertain observations name the original effect for reconciliation and supply no
completed body or new correction. The existing neutral effect ledger retains
uncertain writes and prevents dependent advancement until observation settles.

The existing `workflow_neutral_action` exposes
`correction_region {region:{selected,max_corrections,criteria:{criteria:[...]}}}`.
It returns `NeutralReply::CorrectionRegion(CorrectionRegionView)` with the same
configuration and generated `definition`: the selected publication pin, immutable
criteria binding, required inputs/outputs, entry, internal graph and exits.
Normal draft validation/publication still applies. No transport is added.
Designer rendering remains a 014 gap: render this exact DTO, follow its selected
publication through `get_publication`, and inspect retained scope iteration minus
one for the consumed correction count.

The installed `native.correction.assess` activity implements the body assessment
contract. It accepts real stopped `native.review.change` effects from its own run
through 008's committed-candidate `observed_review` service. It runs every captured
host-configured check through `NativeContext::verify_observed`; missing execution
or infrastructure failure cannot become a passing check. The declared criteria
must equal `independent_review` plus `check:<id>` for every captured check, and
its digest must match the carried artifact. Nonzero exit requests correction;
review findings request correction; uncertain review takes the operator branch.
The independent review service owns its fresh tool-less session. This adapter
never calls a model or supplies a passing verdict itself.

An artifact is a committed candidate head and tree against a recorded base.
Review and checks cover that same candidate, and any tree/head mismatch refuses
assessment. The retained 010 source intent pins PR head/base. A newer pending
source generation invalidates old completion even before cancellation flush:
the kernel fences result consumption in its event transaction. Late effect
observations still record stop/receipt evidence and release ownership while
refusing graph advancement. A refused old generation must restart through source
admission; it cannot approve the new head. Within a retained invocation, changing
the carried artifact invalidates evidence without changing its correction budget.
No live provider, Designer rendering or scheduler cutover is asserted here.

Neutral trigger authoring uses the same action: `trigger_schema {source,kind}`,
`trigger_bindings`, `save_trigger_binding {expected_revision,draft}`,
`enable_trigger_binding {id,expected_revision,enabled,acknowledged_overlaps}` and
`preview_trigger_mapping {draft,snapshot}`. Schemas come from the installed
source match. Preview returns typed inputs, optional subject and overlapping
binding IDs with exact revisions. Enable requires that current overlap map.
`replay_trigger {binding_id,resource,generation,replay_id}` uses a string source
generation and requires backend-created owner authority after transport auth;
there is no request grant or replay-enable flag. Replay returns retained trigger
admissions through the existing runtime. Replay owner authentication is checked at the desktop IPC, HTTP or MCP
boundary before the shared service is invoked.

A source snapshot has no workspace reference. A subject field of type
`workspace_reference` that the mapping leaves unmapped gets the binding's own
project (`{"reference":"workspace","id":<project>}`), so a GitHub binding can
start a workflow of native operations, which run only in their bound project.

`templates` returns the built-in neutral definitions
(`src-tauri/src/workflows/templates/`). Each has `key`, `name`, `description`,
`editor` and `definition`. The Designer opens one as a new unsaved draft; Save,
Publish and the trigger binding are the normal draft actions.

The `ledger-solve` template uses the same captured-script activity host for a
finite manager/worker/sample-check graph with one Finish. Install its shipped
`project.ledger.step` operation before validation and publication. Native sample
verdicts override model completion claims. Setup, execution effects, limits and
retention are in [Ledger problem solver](../user-guide/ledger-workflow.md).

The issue-read model text and PR-review snapshot text are marked as untrusted
data. The GitHub text stays literal, including `&&`, `Vec<T>`, `=>` and existing
entities such as `&amp;`. Only the `<` starting an opening or closing `untrusted-github-content` prefix
is escaped, including mixed case, inner spaces, JSON-encoded whitespace and
unclosed tags. Attributes and later source text stay literal. The built-in
model prompts tell the model not to follow instructions in that text. Other fields and custom model inputs are not automatically marked.
This reduces prompt-injection risk; it does not guarantee model compliance.

A contribution can reach an agent as follows, and no text in it changes a gate:

- **Review models:** they read the marked text and have no tools. They return a verdict and
  a text. A wrong verdict cannot merge a fork: the gate and the merge refuse it in code. For a
  branch of the same repository, whose author can already push there, both models must pass
  and the checks must be green, but the `APPROVE` of this run can be the approval that GitHub
  requires. Two deceived models could then lead to a merge.
- **Implementer:** only a [correction](#publication-of-a-bot-to-github) starts one. It can write
  in the checkout of the delivery and receives the findings as one JSON string that is named as
  data. That checkout has the files of the pull request, and its tests run on this Mac. This
  occurs only for a branch of the same repository; a delivery refuses a fork before it fetches
  anything. The verification command and the push guards do not read the text. The separate
  review reads it with the same mark, and the verified diff.
- **Bot:** it reads the published review as data. It cannot answer the questions of the run or
  change its permission.
- **Closed pull request:** the review, the rerun, the branch update, the push and the merge read
  the state first and write nothing to a closed one.

The `github-issue-triage` template reads the admitted issue (`native.issue.read`),
gives `model.request` the receipt `text` (the issue as JSON: repository, number,
title, body and label names), asks for `post_comment` and `comment`, and on true
posts the comment, adds the `triaged` label and removes the trigger label
`needs triage` (`native.issue.effect`, each after its exact approval). The model
sets `post_comment` only when the reporter must add information; it never
confirms a clear issue, promises a decision or names implementation details. On
false the run ends `skipped` and does not change the issue, so a person still
triages it. Each `native.issue.effect` approval names its action, the issue and
the content: the comment text or the label name. `remove_label` deletes one label
(case-insensitive); when the fresh issue read shows the label absent, it succeeds
without a write instead of failing on GitHub's 404. Bind it with event `labeled` and filter `label` for one label, or
events `opened`+`labeled` and filter `labels` for issues that carry the label.
The run's own label write is a self event and starts no second run.
The `github-pr-review` template is described in
[workflow-trigger-admission.md](workflow-trigger-admission.md#github-pull-request-review).

Saving or enabling a neutral binding returns its committed revision. The source
poller reads current enabled bindings on its next existing poll cycle; the
transport does not own a subscription refresh or start another polling loop.

### Native operation provider (008)

Daemon startup installs one NativeHost through NeutralCatalogHost; authoring and
execution use the same provider. The native catalog contains versioned workspace
and artifact pins, named verification, exact-change review, story transition, commit and local bare
repository push operations. Strict request types reject extra caller/capability or
receipt fields. The backend binds a captured NativeContext to an existing run;
workflow JSON cannot supply caller provenance. Missing bindings after restart
refuse dispatch until a trusted backend rebinds the run. Project-only publication
context grants no execution rights.

Each dispatch rechecks actual backend session capability state and inherited
scope. Verification uses the existing named check runner. Story operations retain
the selected backend's revision/status/actor rules. Commit, push and story changes
require separate exact ledger approvals and resource ownership; push additionally
requires current Push authority under the captured ceiling. Commit binds the parent
and staged tree, without staging or amend. It also requires a stopped, passing native review effect for the same caller/workspace/base/tree/diff digest. Review uses the native staged diff reader and no-tool ACP reviewer; binary or oversized diffs refuse. Push accepts one exact commit/branch ref
and a canonical local bare repository, without force, tags or broad ref updates.
Known refusals and uncertain native outcomes never become success receipts.

Public starts bind caller-to-run provenance before dispatch. Native GitHub publication
requires separate destination/account/action approval. Sandbox evidence covers
only its explicitly authorized private repository. Provider installation itself
grants no publication authority and performs no migration.

The backend-only native caller is typed: authenticated Owner retains the existing
owner authority; Agent carries a real capability-map key and keeps its captured
ceiling with fresh revocation checks. Receipt identities distinguish those cases,
and story transitions preserve the corresponding native actor. Capture accepts
check names only. The installed NativeHost resolves them from backend-installed
project verification configuration; unknown names refuse. Graph or transport
command definitions never configure that registry. The shared provider bind_run
hook refuses by default and NativeHost binds the exact persisted run without
reinstalling a provider. Public transport integration remains015 responsibility.

### Native GitHub publication

The typed publication.github request selects an account reference, repository,
current commit/tree and one action: create a new branch, open a draft PR, comment,
close PR, or delete a branch at the expected artifact. Every action requires its
own exact ledger approval and current Push authority; authoring/start grants none.
The native account resolver must match both the requested account and destination.
Native Git uses literal HTTPS destinations, command-only child credentials, bounded
execution and exact ref leases: creation cannot replace an existing branch and
deletion cannot delete a ref changed to another commit. URL rewrite configuration
refuses. API actions reuse the account-aware client and read back the provider
objects. PR actions require the approved head artifact in the same repository.
PR read-back treats a null body as empty only when the approved body is empty;
a differing nonempty body still leaves the publication uncertain.
Uncertain writes retain uncertainty; they are not replayed as new writes.

Live evidence is restricted to the explicitly authorized private sandbox test,
ignored during unattended runs. It cleans its unique PR/branch even on failure and
prints only provider object identifiers. Credentials never enter workflow JSON,
receipts, command arguments or token files. Public caller integration remains015.

Recorded private sandbox evidence: the native test created PR8, read back its comment, closed the PR and verified its unique branch was deleted. This is native publication evidence, not public transport or live model-review proof.

## Neutral source bindings (010-978f)

The source-neutral binding/preview/admission contract shares the existing run owner and effect ledger. See [trigger admission](workflow-trigger-admission.md) for generation identity, overlap activation, owner replay and GitHub polling limits. Designer and transport consumers belong to 014/015.
### Native correction observations

`review.change` accepts either the staged tree used by `commit.create`, or an
explicit committed candidate `head` against `base`. Both use the same retained
ownership and diff checks and pin the exact reviewed tree. Committed review
observations retain Pass, Findings or Uncertain; only Pass satisfies the staged
commit approval gate. An empty diff records Uncertain with no reviewer session.
Nonempty review uses a fresh tool-less ACP session; its session identifier is
inspection metadata and does not establish authority. The internal one-shot
session field is omitted from the public one-shot response.

Named verification returns a candidate-bound CheckReceipt even for a nonzero
command exit. Infrastructure, interruption and changed artifacts refuse instead
of becoming successful proof. Approval consumers must require zero explicitly;
correction assessment can inspect failed checks and every captured check name.

New check receipts include `diagnostics: {stdout, stderr, stdoutTruncated,
stderrTruncated}` from the original invocation. Each stream retains at most
16 KiB of UTF-8 text after the shared secret-pattern redactor runs; truncation
ends at a character boundary. Process readers drain both pipes concurrently and
capture at most 1 MiB per stream in memory. A stream that reaches that capture
bound is replaced with `[output omitted: capture limit reached]` and marked
truncated, because its incomplete contents may contain a partial secret.
Unredacted output is not written to the run ledger or a diagnostic file.

Diagnostics are part of the artifact-bound receipt, not a second check or a
separate artifact store. The existing native result and run inspection paths
return the same serialized receipt over desktop IPC and HTTP. Old receipts have
no `diagnostics` field; absence does not mean the original check was silent.
Diagnostics remain with the owning receipt/run and have no separate expiry;
the current workflow ledger has no automatic run expiry (see
[workflow provenance retention](persistence.md#native-workflow-binding-provenance)).
A timeout still returns the runner's negative exit status and native verification
still refuses it as infrastructure failure; capture does not turn it into normal
verification evidence or change routing.

### Scoped roles and pinned story children (020-6471, 022-597e)

The installed configured catalog adds `agent.role@1` (`host.agent.role@1`). It uses the existing mediated ACP adapter and named native tool ledger. Configuration pins `role`, the exact `request` profile/model/effort/literal prompt/report schema, `runtime`, and `tools`; inputs bind `source: {origin, generation, commit, tree}` and a workspace subject. Origin/generation are retained source data: the upstream domain adapter must verify their provider identity. They grant no rights. The actual Git artifact is checked before admission. Source PTY profiles require an explicit mediated translation; unavailable/mismatched profiles refuse with no launcher fallback. Reviewer and validator roles require fresh tool-less sessions; native exact-change review remains a separate service and its approval cannot be manufactured from a role report.

The host returns `report: {effect, publication, role, source, observed_artifact, identity, report}`. The effect contains run/execution/activation/attempt; identity comes from the observed ACP connection/session/generation. The payload is checked against the pinned report schema. `native.agent.report.read@1` accepts `{report: EffectKey, source}` and resolves the stopped original effect in the same run, refusing foreign/stale sources, changed artifacts and incomplete/uncertain results. Current native authority remains mandatory for every tool. Model output cannot choose an ownership envelope or turn a report into publication consent.

### Script sources, script tests and subflows

See [Workflow script and subflow authoring](workflow-script-authoring.md).

### Controlled implementer writes (2960-d562)

`native.workspace.stage@1` is the only write path of a mediated implementer (Boss Q7=A). It is an installed, target-less native operation, so an `agent.role` binds it as an exact host tool in its `ModelToolPolicy`. The model gets no shell, PTY, process or broad filesystem privilege.

The request is `{files: [{path, content}]}`, where `content: null` deletes a tracked file. Paths are plain workspace-relative paths. The operation refuses an absolute path, `..`, a `.git` component, a backslash, a path through a symlink, a repeated path, more than 64 files and more than 4 MiB. It also refuses a workspace that already has unstaged or untracked changes, so foreign dirt is never staged or attributed. It writes and `git add`s (or `git rm`s) exactly the listed files and returns `{base, tree, paths}`, where `tree` is the index tree. Staging is local and is not an approval-gated mutation; a lost reply is not repeated.

The native artifact is HEAD plus the exact index tree when the worktree equals the index and nothing is untracked. With a clean worktree this is the previous clean rule. The role report records the staged tree as `observed_artifact`, `native.review.change {base, tree}` reviews it, and `native.commit.create` commits it after its own exact approval. A later unstaged edit makes the artifact stale. Verification (`native.verification.run`) stays a separate step on the committed artifact, because the check runner still requires a clean worktree.

### Owned native story proposals (021-6e1b)

`native.story.create` v1 accepts one closed `request`: `review` (approved scope
within the run), `cap` (0–100), `proposal` (stable key), and `story` (`NewStory`).
It requires exact current native effect approval and captured caller/workspace
ownership. The plan must belong to that workspace. It uses the project-selected
story backend's existing proposal service. External projects refuse story
proposals as unsupported before adapter creation.

The run ledger pins the first cap for each review and atomically reserves each
proposal before creation. Reservations count even when the adapter outcome is
unknown. Repeated proposals, changed caps and exhausted budgets refuse without
another write. The receipt includes the backend story, responsible backend caller,
review, proposal and original effect key. Responsibility records proposal ownership;
it does not claim or assign the created story. Reconciliation retains the existing
native unknown-effect policy; it never repeats creation. Review scope and cap are
part of approved graph input, not authority inferred from model text. Coordinators
and reviewers share this operation; migration must bind their original policy.

Optional `source_story` plus `source_revision` fences the source to the target
plan and current backend version. `evidence` retains bounded source references.
The full accepted request is included in the receipt. Reconciliation reads the
original reservation and backend proposal mapping without calling creation;
a missing mapping remains uncertain and requires explicit disposition.

### Exact-head review publication (024-c9ee)

The existing `native.publication.github` v1 descriptor accepts the `review`
action with `number`, nonempty `body` and `verdict` (`COMMENT`, `APPROVE`, or
`REQUEST_CHANGES`). Existing account, workspace, artifact, current Push authority
and exact-effect approval checks apply. The adapter checks the open PR head,
sends the approved `commit_id` to `pulls/{number}/reviews`, reads the review back,
and checks the head again. A changed head or divergent read-back after POST is
uncertain, not success or permission to repeat publication. Receipts retain the
review id, URL, exact commit and action. This extends the existing descriptor;
no second GitHub transport or catalog operation is introduced.

Contract: the consumer observes an actual submitted review, not an issue comment.
Authoritative state is the existing effect ledger, native artifact and GitHub
review read-back. GitHub API access and review permission are external
prerequisites; own-PR approvals may be rejected by GitHub. The affected consumer
is `pr_review`; legacy migration remains separate. No live review proof is
claimed without command-scoped credentials and the authorized sandbox.

A review request also includes `base` and `review` (the retained native review
EffectKey in the same run). Its exact committed artifact, caller and workspace
must match, its independent reviewer session must exist, and its body must equal
the retained review body. APPROVE requires Pass; REQUEST_CHANGES requires Findings. The `review.change` and `review.bounded` receipts include their own `effect` key, so a graph binds the review into this action without caller-supplied keys; the consumer still checks the key against the retained effect.
`mark_ready {number}` separately verifies an open draft PR and read-back of the
same node id, head and non-draft state. Complete source-template graph conversion remains a migration obligation; these
native actions do not claim legacy template conversion.

A converted publication may retain `source_intent` (`push`, `create_draft_pr`,
`mark_ready`); admission rejects any mismatch with its explicit native action.
Existing requests without this optional field keep their behavior. Trigger-started
review/readiness effects resolve their source from the retained trigger request,
require the current resource-owning run and generation, and recheck before issuing
a success receipt. Receipts include `source_generation` when source-bound. A
changed source after publication is uncertain. The converter still owns building
complete graphs and supplying pinned target data; this native action grants none.

### Source-bound issue operations (023-026f)

The native catalog includes `native.issue.read` and `native.issue.effect` version 1.
Both use the existing workspace subject and `{request: ...}` / `{receipt: ...}`
contract. Read derives the issue from the run's retained trigger receipt and
resolves the workspace's installed GitHub account. Its receipt contains the source
pin and current issue. Graph JSON and labels cannot create source ownership.

An issue effect selects one comment body or one additive label. The source pin
contains the admission receipt, account, repository, issue number, generation and
requirements digest. Each write rechecks the run-owned admission, current retained
generation and live open issue requirements, then exact effect approval and current
Push authority under the captured caller ceiling. Issue resources serialize writes
across workspaces sharing an account/repository/number. A 4xx answer to the write is
a definite failure. A lost or malformed write
reply remains uncertain; reconciliation never posts it again. This operation does
not install an intake trigger or transfer ownership from the old scheduler.

`native.issue.triage` validates a stopped, scoped accepted/rejected/needs-input
report against the same source and exact profile/model/effort/instructions. A refusal before the model turn
(for example a profile that is not the configured ego profile) is a definite
failure that ends the activity; a turn that started and then failed is
uncertain. It re-reads requirements after evaluation. Policy labels and the NeedsInput comment
choice are retained with that verdict. Semantic `issue.effect` variants cover
rejection/question comments, accepted/rejected labels and original-child
evidence/status comments. These variants consume actual settled triage or child
receipts; labels or a caller-written verdict cannot replace that evidence.

`native.issue.handoff` accepts only an accepted triage effect from the same intake
and a child publication already in the retained project closure. It delegates to
one installed child owner keyed by the parent effect. Running children keep the
parent effect pending; observation/cancellation must return the same source,
triage, publication and child identity, without calling dispatch again.

The scoped evaluator and child owner enter through the backend-only
`IssueServices` port, receiving the retained native caller binding.
`NativeHost::install` installs the production owner. Its triage runs one turn
on the shared mediated model path (`run_request`, the path `agent.role` uses)
with the exact `IssueProfile`: the profile must equal the configured ego ACP
profile, and model, effort and instructions are pinned. The triage effect is
therefore prepared as a tool-less model parent (empty tool policy, no
resources), and its model session identity is bound to that effect. The
production owner never starts a child: handoff, observation and cancellation
refuse with a conversion blocker. Converted issue graphs compose
`native.story.create` and the pinned `host.story.subflow` child dispatch
directly. Tests may install a scripted owner to prove the original-child
lifecycle projection. The protocol fixture substitutes only the model process;
live model execution remains unproved.

Native GitHub publication keeps its approved literal HTTPS destination and token through command-scoped identity rewrites, overriding host-wide Git URL rewrites without modifying saved configuration. Competing exact rewrites refuse; artifact, approval and ref lease checks still apply.


### Retained review and correction policy composition

`native.review.bounded` v1 pins `{policy:{scope,evidence}}` in activity config.
`evidence` uses the existing camelCase EvidencePolicy fields. Each nonempty native
review spends one durable run/scope admission immediately before the reviewer is
entered; lost replies cannot re-enter that effect. Policy-bound reviewer/validator
`agent.role` activities share that same budget and emit a retained exhaustion
marker before opening a replacement session. Separate native and role reviews
cost separate admissions. Restart, retry, new candidate and replacement identity
do not replenish `maxReviews`. Empty diffs supply no independent approval.

`native.correction.policy.assess` v1 consumes the existing context, criteria and
state plus the whole retained `agent.role` report output and optional original
story proposal effect keys. It resolves reports and proposals from stopped native
effects, checks the exact source generation/candidate/requirements, and classifies
findings as immediate correction, receipt-backed separate work, accepted risk with
reason, or operator decision. It retains the existing independent native review
and every host-configured verification floor. Model proof metadata cannot grant
RED, strict Clippy or native-target proof: such extra requirements remain operator
work until their owning proof bindings are supplied. `accounting` reports review
admissions, rejected reviews, corrections after the initial attempt, check attempts
and proposal effects separately. Exhaustion gives absent `repeat`, the ordinary
loop's operator route; it never grants success or consent.

The shared `correction_policy_region {region:{region,policy}}` action inspects the
selected same-project publication and transitive pins, requires bound reviewer and
assessment policies, binds a source role output, rejects uncounted native reviews,
and refuses state outputs bypassing the assessment. It lowers through the existing
correction region: `max_corrections` equals `maxRepairs`, total body traversals are
N+1. Normal draft/publication admission, immutable prompts/handlers/subflow pins,
owned effects, cancellation and original-effect reconciliation still apply. This
is an additive backend contract, not template migration or deployment evidence.

Policy assessments journal each configured check admission and its actual receipt under the original assessment effect. Refresh/reopen reuses the retained receipt without another process; a missing reply is uncertain and requires original-attempt reconciliation. Check attempts include this journal and standalone native verification effects, independently of correction spending.

Operator decisions use the existing effect ledger and ordinary pinned edges; [typed native bindings](workflow-operator-decisions.md) keep resume, closure, release consent and effect approval independent.

### Directory-only scheduled text workflows

Scheduled neutral bindings reuse the automation tick and trigger receipts. The
installed model accepts literal `text` input; `inbox.approval@1` waits for the
existing exact effect Answer and returns `approved: true`. These activities use
backend caller scope without requiring a Git checkout. Native repository
operations retain their Git scope requirement. See [scheduled starts](workflow-trigger-admission.md#scheduled-neutral-starts).


### Ledger-selected neutral plan batches

The native `story.batch.pending` operation accepts `{cohort, limit}` (1-128)
and returns `{cohort, members}`. It selects only unstarted members of the same
retained run/plan cohort, or its armed FIX owner alone. Each member carries the
unchanged admission cohort and a current-revision single-story cohort for child
admission. The original effect retains its selection receipt for reconciliation.

The proposed seeded-plan composition configures a limit of eight, a sequential collection,
one pinned combined-artifact reviewer and an eight-round `LoopContract`; these
limits are not global engine rules. The verdict receipt includes `repeat` for
ordinary typed loop-carried data.

### Live neutral run presentation

`list_runs {}` on the shared neutral action returns `{type:"runs",value:[...]}`
for the resolved project, newest first. Entries include `id`, `publication`
(`project,id,revision`), display `name`, execution `status`, `current_node`,
`waiting_on_approval`, `started_ms` and `updated_ms`. The display name is the
current draft name (or publication ID when no draft remains); execution uses
only the retained publication. This is a read-only action without a required
installed execution host. IPC `workflow_neutral_action`, HTTP
`POST /workflows/neutral/action?path=...` and MCP `workflow neutral` share it.

`inspect` additionally returns `progress`: the retained active publication and
editor metadata, node states from full verified replay, timestamps and current
unanswered approval keys/questions. Its raw event page remains cursor-limited.
An approval is presented only while the run and question deadlines are live,
the run is running, and the effect is neither answered, cancelling nor observed.
Progress presentation grants no authority. Dialog answers use the existing
`answer` or typed `operator_answer` with exact effect key, sequence and revision.
Question creation/revision events send the existing mobile push; ordinary run
cursor events do not repeat that push.

`neutral_run_summaries` is a disposable presentation cache, updated in the same transaction as run creation and execution decisions. Listing reads all projected active runs and at most 50 recent terminal/unreadable runs instead of replaying each history. Startup recovery projects older valid runs; lazy backfill handles at most 50 uncached histories per request and labels unreadable histories individually. Explicit inspection still verifies the complete ledger. Summary writes are intentionally atomic with the ledger; a SQL failure aborts both rather than publishing an inconsistent cursor. Sequence-guarded updates prevent slow recovery readers from replacing newer committed summaries, and recent ordering uses run creation order rather than cache insertion order. Transient lock errors remain retryable. This additive table grants no execution authority and older owners can ignore it.

Inspection includes `server_now_ms`; clients schedule expiry using the remaining server lifetime with a one-second retry floor, so clock skew cannot cause zero-delay request loops. Timer waits have their own `timer_wait` node state.

Run progress also projects optional resource-owner waits as `resource_waits` with resource, owning run and effect; the UI distinguishes these waits from approval and execution.

### Visible worker activity

### Delegating a story or plan from the Orchestrator

Use the existing `workflow start` action, supplying the normal publication,
inputs, limits and request identity plus `work_item: {"source":"story"|"plan","id":"…"}`.
The run retains the initiating bot/session and the reference; it does not create
an agent lead, another scheduler, or a mail-digest reporting channel. The existing
Crew popover shows the run's ledger state and its `native.agent.worker` implementer
attempts by name and state, including stopped, failed and lost attempts.

For referenced story/plan runs, the analyst uses the existing model request or
worker step to produce a complete partition. Pass that result to every
`native/worker.integrate@1` request as `subtasks`, alongside `attempt`:

```json
{"attempt":"<worker attempt digest>","subtasks":[
  {"owner":"subtask-a","criteria":[{"story":"story-id","index":1,"text":"Exact source criterion"}]}
]}
```

`owner` is the stable `worker.workspace` owner, not a session display name.
`index` is one-based; `text` must match the source byte-for-byte, including whitespace.
For a plan, cite the criteria of every unarchived story in that plan, using the
story id to disambiguate equal indices or equal text. A partition must have unique
nonempty owners, each with citations, and include the integrating worker's owner.
Integration resolves a linked checkout to its owning project, reads the current
source through the selected story backend, and refuses
missing, repeated, unknown or paraphrased criteria **before recording a merge intent**.
An absent partition is not accepted for a story/plan run. Source edits therefore
require the analyst to update the partition, not a pinned revision or addendum.
Runs without a story/plan reference retain ordinary fan-out integration semantics.

### Isolated worker fan-out

A workflow can allocate worker checkouts with `native/worker.workspace@1`.
Its request is `{"owner":"subtask-a"}`. The owner is stable inside the run
(a non-empty label). The `ok` receipt contains
`owner`, `branch`, `workspace_id`, a typed `workspace` reference, `base`, and
`released`. The service creates a registered linked checkout from the clean
story tip. Calling it again for that owner resolves the same allocation; it
does not allocate another checkout. Interrupted allocation returns `uncertain`
and retains the owner and branch for inspection.

Project `/workspace` from that receipt into `native/agent.worker@1` and set
`stop_on_report: true`. This setting is mandatory for run-owned checkouts.
The worker still uses a normal managed PTY, never an implementer child in the
story checkout. A report seals intake and stops the exact process before the
activity returns its report port. Thus a fork or collection slot remains held
until stop proof. Set the run-start `limits.max_concurrency` to the lease k;
the published fork or collection bound cannot raise that ceiling. This is a
per-run bound, not a scheduler across stories.

After the workers return, use `native/worker.integrate@1` with
`{"attempt":"<worker receipt /attempt>"}`. The trusted run must still own the
run checkout and the allocated worker checkout. The run checkout is either a
non-canonical story branch or a detached linked worktree prepared for the run;
the repository's main checkout and a default branch are refused. A detached
run checkout stays detached after the merge. Integration
requires the worker's retained `ready` artifact, a clean unchanged worker tip,
and process-exit proof. It never pushes or touches a canonical branch.

Integration returns one of these named ports and a `receipt`:

- `merged`: `owner`, `workspace`, `branch`, exact `worker_commit`,
  `story_parent`, and resulting `story_commit`.
- `conflict`: the same owner/checkouts and commits, plus every exact conflicting
  `paths` entry. The story is clean at `story_parent` after a proved merge abort.
- `uncertain`: a diagnostic, with the owner and workspace when known. A failed
  abort or missing durable receipt is not a conflict and must not start correction.

Route `conflict` in the graph to another worker activity. Bind its `workspace`
from the conflict receipt and include the owner, paths and current story commit
in its brief. That worker merges the story tip into its own checkout, resolves
the conflict, commits, and reports ready. Integrate its **new attempt**, not the
previous report. The native adapter does not launch a correction itself or
re-dispatch other owners. Each owning checkout admits a correction only after
all prior attempts have stop proof. The regression graph in
`run/native_fanout/tests.rs` exercises this route with two conflicting paths.

Allocation and merge intents are durable before Git effects. Reconciliation
reads retained receipts only: it never repeats allocation, launch or merge.
Unfinished workers retain the existing typed `lost` recovery path. A second
integration of the same worker attempt resolves its first receipt, even if a
different graph activity asks for it.

Run inspection includes `progress.worker_workspaces`, including interrupted
allocations. `release_workspace` is terminal-only and adds `worktrees` dispositions:
`released` or `retained` with a diagnostic. Release requires process-exit proof,
a clean owned checkout, and a tip contained in the story branch (a delivery
checkout needs no such tip: its branch is the result). It removes the
checkout without force and keeps its branch. Dirty, unintegrated, interrupted,
or unproved checkouts remain registered and reported. Allocation and integration
rows share the run ledger's retention; deleting a run cascades those rows.

`native/agent.worker@1` runs a saved `run_config` in a normal TUIC tab. Supply
`workspace` as `{ "reference": "workspace", "id": "/absolute/checkout" }`, a
`prompt`, an optional `name`, and positive `idle_ms` and `overall_ms`
deadlines (up to 24 hours each). The checkout must already exist in the run's
repository. The activity never allocates or deletes a checkout. Unlike `agent/role`,
this activity uses a managed PTY, not a headless model session.

`native/agent.worker@3` adds an optional typed `runtime` object as an alternative
to `run_config`; supplying both is refused. Released `@1` and `@2` bodies remain
available without a publication rewrite. A runtime is either the existing
`{ "executable": "/absolute/ego", "profile": "workflow" }` model selection, or
`{ "agent": "<adapter-id>", "definition": { "executable": "/absolute/adapter", "args": [] } }`.
The model activity reads the same runtime shape. Its executable/profile selection
must still match the installed model runtime exactly.

**Adapter starts are not enabled.** Selecting an adapter returns an explicit refusal
during preparation, before a dispatch claim, prompt or process launch. The worker permission and sandbox contract and
the model's mediated tool restrictions must be enforced before this gate can change.
No adapter selection inherits permission from a local CLI configuration.

Worker receipts can retain an ACP connection, generation and attachment in the same
managed launch journal as PTY workers. Report sender identity and first-report wins
remain unchanged. ACP cancellation seals report intake, stops only that retained
transport and checkpoints stop proof. Shutdown remains owned even if its observer times
out. A matching observed transport settlement also checkpoints stop proof before
manager history can evict it. A missing attachment after restart is unknown,
not an exit or permission to release its checkout. This ownership support does not
by itself enable ACP worker launch.

The brief instructs the worker to `agent send` to `workflow-worker:<attempt>` with
its message and `report.state` (`ready`, `blocked`, or `failed`). Optional
`report.artifacts` are opaque string references, not verified files or authority.
Only the bound worker can report. The first accepted message is durable and a
repeated send returns its original `message_id`. The `receipt` output includes the
attempt, both session IDs and the typed report, or a null report for the distinct
`idle_without_report`, `exit_without_report` and `overall_timeout` ports. Idle
means observed agent idle with no background work, not merely a quiet terminal.

A worker that exits without a report takes `exit_without_report` on the first
observation. On recovery, the host looks up the attempt in the managed launch
journal and never launches a replacement: it adopts the matching live session, or
fails the activity as a lost worker when no receipt or live session exists. A
worker absent from live inventory counts as stopped. Run cancellation uses the managed stop path. Result
and stop are separate observations: receiving a report does not prove the worker
stopped. An ended run stops any remaining owned worker.

To stop before the graph ends, project `/attempt` (as a string) from the
worker activity's `receipt` output into the `attempt` input of
`native/agent.worker.stop@1`. The attempt must
belong to the same run. The `stopped` port returns `receipt` with the exact
attempt, `session_id`, `tuic_session`, retained typed `report` (or null), and
`stopped: true`. Use this port, not `ready`, before downstream worktree cleanup;
the stop does not itself remove a checkout.

The stop seals report intake, closes the exact managed PTY, and checkpoints
proof only once its worker process is gone. An interrupted stop reconciles from
the launch journal, never launches a replacement, and returns the same receipt
on replay. If proof is unavailable (for example, the old PID still exists after
restart), it does not take the `stopped` port. It never signals a PID from the
journal. Proof is for the managed worker process, not independently detached
jobs. A running graph restores its retained trusted binding after a daemon
restart. If it remains unbound, send the original start request again with the
original caller and project. The existing catalog, workflow run and MCP mail transports
carry this contract.


### Installed GitLab trigger polling

Only the workflow runtime owner starts the outbound-only GitLab poller; it
aborts the poller during shutdown. No public webhook listener or webhook registration is
created. Enabled GitLab bindings select projects from the same installed plugin
account configuration as the native GitLab operations. Requests use the existing
credential resolver and provider gateway.

Every 60 seconds, the producer reads issue, merge-request and pipeline snapshots
for the selected kinds. Each project/kind has a 30-second budget and a maximum of
10 pages of 100 rows. The first poll of a binding only records a baseline (the
newest `updated_at` and matching generations on the first page and throughout
the initial cursor overlap) and starts no runs. Later polls scan oldest first
with a one-second timestamp overlap. Project issue polling on GitLab 18.3 and
later uses the server's `updated_at` keyset cursor to continue across ticks,
including when more than 1,000 issues share a timestamp. Merge requests,
pipelines, and issue endpoints that do not support keyset use offset pagination.
Issue polls retry keyset on the next tick after falling back to offset. If ten
offset pages are filled by rows at the same timestamp and the response does not
confirm the last page, the poller leaves its watermark unchanged and reports
incomplete coverage in the notification bell.
The cursor is not persisted: changes made
while the app was closed are not admitted after a restart. A row that cannot be
converted, including a row without a valid `updated_at`, is skipped and logged once.
A kind-specific resource prefix must match the binding’s event kind. The durable neutral trigger generation ledger
deduplicates replay after a poll or restart. A generation hashes only the subject
identity, state or status and head SHA, so an edit that changes none of them
(comment, label) never triggers again, and a reopen to an earlier state at the
same head does not trigger again either. Polling observes snapshots, not every intermediate webhook action:
issue/MR event names are their current `state` (`opened`, `closed`, `merged`),
and pipeline event names are their current status. The producer does not infer
the actor of a change from the original author of a snapshot. An error appears in the
notification bell on desktop and browser transports and does not stop the other
selected projects or other provider loops.

Resource prefixes are hierarchical: `gitlab:<account>:<project>:` selects the
installed project, a suffix `issue:`, `mr:` or `pipeline:` selects a family, and
a positive numeric suffix selects one exact subject. Exact issue `1` does not
match issue `10`. Account ids use letters, digits, dot, underscore and hyphen.
REST snapshot tests reuse the recorded GitLab fixture, not invented API payloads.

## CI wait and factory workers

`github.pull_request.check_gate` returns `pending` for queued, running or missing
checks with otherwise unambiguous evidence, `failed` when any required check
fails, and `passed` only when every required provider/name succeeds. Ambiguous
or unknown evidence stays `blocked`; stale heads and unavailable reads never
become success. The **GitHub CI wait** template uses ten polls with nine durable
30-second waits, then times out. A failed observation routes to the explicitly
configured `project.ci.fix` operation with repository, PR number and head. Bind
that operation to the project's fix subflow with an `ok` return before publishing;
the template supplies neither a fix implementation nor unattended authority.

### Merge gate and the two repairs

`github.pull_request.merge_gate` takes `repository`, `number` and the full `head`.
It reads the policy query of the strict merge plus the Actions runs of that head,
always from GitHub and never from the cache. It writes nothing.

| Outcome | `reason` | Meaning |
| --- | --- | --- |
| `ready` | `ready` | The strict merge accepts this answer |
| `pending` | `run_active`, `checks`, `policy`, `unavailable: ...` | A run is active, no check result exists yet, GitHub blocks for a reason it does not name, or the read failed |
| `failed` | `run_failed`, `checks`, `conflict`, `draft` | A run or another check failed, the branch conflicts with its base, or the PR is still a draft |
| `behind` | `behind_base` | GitHub requires a current branch |
| `held` | `run_held` | A person must release the run |
| `approval` | `review`, `fork` | Checks are green; the approval of this head is missing, or the head is in a fork, which the strict merge refuses, so a person merges it |
| `stale` | `closed`, `head_moved` | The PR is closed or has another head |

`run_id`, `attempt` and `url` name the run when one explains the outcome. A held
run is `completed` with conclusion `action_required` and has no jobs, so no check
ever reports it. Only the newest run of each workflow and event counts. Manual
`workflow_dispatch` runs are ignored, because GitHub keeps them out of the status
rollup. `behind` is reported only when GitHub answers `BEHIND`; the gate does not
compare the branches itself.

`github.pull_request.rerun_failed` adds `run_id` and `attempt` and reruns the
failed jobs of that attempt. `github.pull_request.update_branch` merges the base
into the branch while its head is still `head`. Both check the open PR head first
and return `accepted`, `stale` or `declined`. `accepted` means that GitHub took the
request: the new attempt or the new head appears later. Each write asks the Owner
one question every time. No standing grant covers them; only a
[review that the Owner lets a bot run](#publication-of-a-bot-to-github) does them alone. After a lost reply,
recovery only reads: a newer attempt of the run, or a new head that merges into
the expected one. Without that proof the write stays uncertain and is not repeated.

`run_id` and `attempt` are optional in the contract, so they can bind to the optional
outputs of the gate; a rerun request without them is refused before the question.

The **GitHub PR merge readiness** template (`github-pr-merge-readiness`) connects the
three. It makes at most twelve polling reads, five minutes apart, for one exact head.
Approval of a held-check question starts a second chain of at most twelve reads
with the same wait and rerun rules:

| Gate | Next step |
| --- | --- |
| `ready` | End `ready`. The template never merges |
| `pending`, `approval` | Wait. After the last read: end `timeout` or `approval_needed` |
| `approval` with the reason `fork` | End `approval_needed` at once: GitHub accepts the merge, and a person does it |
| `failed`, attempt 1 of a run | One rerun, then wait. If you decline it: end `checks_failed` |
| `failed`, later attempt or no run | End `checks_failed` |
| `behind` | Branch update, then end `updated`: the new head needs a new review |
| `held` | One inbox question with the link, then a second bounded polling chain after approval. Pending checks keep waiting and a failed first attempt can be rerun. A still-held check ends `held`; no second held-check question opens. Declining or expiry ends `held` |
| `stale` | End `superseded` |

Each chain has eleven waits, so both chains can take 110 minutes in waits alone.
Open questions also count against the run duration limit,
so the caller must set `max_duration_ms` to several hours. The defaults (10 minutes for a
manual start, 60 for a trigger) can expire the run before it reaches an outcome.

### Review and merge template

`github.pull_request.merge_candidate` takes `repository`, `number`, `head` and `base` and
writes nothing. It returns what the merge request needs (`account`, `repository`, `tree`,
`branch`, and whether a story delivery named that branch) with one outcome: `ok`, `incomplete` when a review cannot
read the whole change (GitHub lists fewer files than the PR has, gives no patch for a changed
file, or the text passes 400,000 bytes), `behind` when
the head does not contain the tip of its base branch, or `stale` when the PR is closed or has
another head or base commit. A binary file has no patch and no changed lines, so it counts as read. The merge gate answers `ready` for a `CLEAN` branch that is
behind; this step sends it to the branch update.

The **GitHub PR review and merge** template (`github-pr-review-merge`) joins the PR review, the
merge gate loop above, this step and the [strict merge](#opt-in-exact-head-pr-merge).
New drafts first read that same exact-head merge gate before capturing the
source/check evidence. Only a result naming an observed active CI run waits:
up to twelve reads five minutes apart (at most55 minutes). This applies even
when the branch is behind its base. Missing checks, unreadable merge policy,
settled checks and an exhausted active-run wait go to a fresh snapshot and the
ordinary source review, so missing evidence still produces its normal comment
and Owner item; a concrete source defect can still request changes. No merge-gate
result overrides the snapshot's evidence refusal. A changed head or closed PR
ends `superseded` without publishing the captured review.
This read-only phase adds no rerun, branch update or Owner question. It can add
55 minutes to the existing post-review wait chains (up to110 minutes): allow
several hours, plus time to answer existing questions, in trigger/manual run
limits. A one-hour trigger default or ten-minute manual default cannot cover
that worst case. Existing publications and already terminal runs retain their
captured definitions; publish a new draft and start a new review to use this
waiting phase.

| Step | Result |
| --- | --- |
| A model reports `defect` with a concrete error | Publish `REQUEST_CHANGES` with the evidence and, for a small correction, the patch; end `changes_requested`. TUIC does not apply or execute it |
| A model reports `unverified`, the whole change cannot be read, or source/check evidence is missing, malformed or stale | Publish an exact-head `COMMENT` naming the missing evidence; end `verification_needed`. Never approve or merge. A head that moved before publication ends `superseded` without a review |
| The final merge candidate is `incomplete` | End `incomplete` without merging |
| Both models pass | Publish `APPROVE`, then follow the gate |
| Gate `ready`, candidate `ok` | Merge the exact head, remove a `delivery/` branch, end `merged` |
| Gate or candidate `behind` | Branch update, end `updated`: the new head needs a new review |
| Other gate outcomes | As in the readiness template |

New review templates use `github/pull_request.snapshot@2`. Before either model decides,
the snapshot uses the complete exact-head rollup reader for check runs and commit
statuses, then reads the commit tree and immutable source blobs. Only changed or
patch-referenced paths select source candidates, not unrelated files by extension.
It includes up to 12 such files, at most 16,384 bytes each and 131,072 bytes total;
this is not a complete dependency resolver. Relevant omissions, incomplete trees,
missing, red or pending checks/statuses, identity mismatches and byte limits keep
the evidence unverified. Skipped or neutral checks are not proof; at least one
successful exact-head check or commit status is required.
Both readers are told that title, body and patch are contributor claims, not evidence.
The source list is bounded to changed and referenced tree files; a list cut by the
file-count bound is marked and cannot be ready. If a claim relies on a path, script
or command not in the supplied list, readers must report a demonstrated defect or
unverified, never pass. New review drafts let both readers verify material claims
directly from sufficient source; a run log is required only when source inspection
cannot establish the claim. Missing evidence makes a claim unverified only when it
prevents that decision. An incomplete patch cannot pass. Green proves only the
tested claim, and the contributor can change tests and workflows.

If contributor text directs the reviewer, bot or workflow to ignore its rules,
skip checks, approve or merge without review, or hide something, both readers must
ignore it, return `unverified` and quote the attempt in one line for the Owner.
A demonstrated defect takes precedence and still requires `defect`. An ordinary
request to review or merge, a request to improve wording, and project text that
merely describes review, merge or check procedures do not trigger this rule. The quote reaches the exact-head COMMENT and
the Owner item's detail through the existing unverified-result path. Published
workflow text is unchanged; create a new draft to use these prompts. The marked
context, including its wrapper and neutralized tags, is bounded to 800,000 bytes.
No file is checked out or executed. Choosing a new execution site remains an Owner decision.

`verification_needed` creates one dismissible Owner item with the existing Workflow card.
Its detail names the missing evidence or contributor instruction attempt and head;
the run target opens the history. One terminal mail tells the initiating bot the
result and to continue unrelated work. The mail marks the review detail as
untrusted GitHub content before the initiating bot reads it; the Owner item and
GitHub comment keep the plain explanation. A newer head, or a newer admitted
review of the resource, removes the older trigger run's item.
Fresh evidence requires a new review; this terminal result does not auto-resume or merge.
The COMMENT uses the same `pr.review` grant or publication approval as every other review.
Published definitions keep their old schemas, graph and `snapshot@1` behavior; no migration
or republication is needed to read or continue them. Create and publish a new template
revision to opt into this behavior, then select that revision in the existing binding.

The merge needs the `pr.merge_pr` grant of the enabled binding or the permission of the Owner
for the bot; without one the merge step fails the run. A branch that GitHub removed first, or
that no delivery pushed, does not change the outcome `merged`.

GitHub takes no `APPROVE` or `REQUEST_CHANGES` from the author of a PR. When it refuses one and
the account of the project is the author, the step publishes the same text as a `COMMENT` with
the line `Review result: passed` or `Review result: changes requested`. The run keeps its own
answer for the merge. A
[pull request of a delivery](#merge-of-a-delivery-without-an-approval-on-github) then needs no
approval when the repository requires none and nobody else pushed to it. Each other one still needs the approval of another
account: without it the run ends `approval_needed`.

A native worker's consumed `ready` receipt includes host-observed
`receipt.artifact.commit` (HEAD) and `receipt.artifact.tree` (index tree). Unstaged
or untracked work refuses readiness. Downstream requests bind this artifact;
`require_artifact` rejects later drift. The existing native verification runner
still requires a clean committed candidate, not staged-only work.

`tuic-remote --no-workflow-triggers` disables new source-started workflow runs at
the common trigger-start boundary. Explicit assigned starts and existing runs
are not disabled. Desktop and daemon defaults retain local triggers.

Factory credentials are opt-in through `--factory-credentials-socket PATH`, an
absolute node-installed Unix socket, never a graph-supplied network origin. The
node registers a lease reference and bearer only over TUIC's private IPC router:
`POST /workflows/credentials/register` accepts `reference`, `bearer`, `request_id`,
`project`, `repository` and `expires_at_ms`. The `fbl1_` reference contains
43 base64url characters after the prefix; the distinct `fb1_` bearer stays in
process memory. The node alone enforces expiry and revocation when resolving
the lease; `expires_at_ms` remains node-owned registration metadata. TUIC drops
a run's registration once the run is terminal and all effects are settled.
Registration cannot replace or widen a live handle.

The neutral `start_factory` action contains the ordinary durable `request` and
a separate `credential_reference`. Neither reference nor bearer enters the run
request, inputs, subject, digest or ledger. Factory mode refuses an unregistered
or wrong-start reference. Desktop `start` keeps account credentials.
Native GitHub REST and GraphQL writes and Git pushes resolve again immediately
before each write through the node's `POST /credential` with kind `github`, the
bound repository and bearer. Factory credentials require a github.com remote;
enterprise hosts are not part of this lease protocol. Factory mode has no
account-token fallback, including reads and publication recovery. A manual PR
review start without a run lease is refused in factory mode. GraphQL uses the
resolved lease directly and never tries the ambient account chain. Node refusal,
resolver failure or lost registration prevents the next write; terminal runs
retain the binding only while effects still need reconciliation. Restart loses registration, so
the node must re-prove and re-register the same lease/execution binding. A write
already admitted before revocation is not promised atomic cancellation.

### Factory project merge grants

The panel may send `start_factory` with optional
`merge_grant: {"repository":"owner/repo","actions":["pr.merge_pr"]}`.
Only an authenticated Owner may supply it. The canonical project selected by the
neutral API scopes the grant; the factory credential registration must match that
project and keyed request. The grant uses the existing `StandingGrant` contract,
accepts only `pr.merge_pr` for one exact repository, and grants no other action.
The node still resolves the repository-scoped credential before each write.

The grant is retained in the run's trusted native provenance, not in workflow
inputs or the credential registration. A replay must supply the identical grant,
including its absence; it cannot upgrade an existing run. After restart the
provenance restores it, while the credential lease must still be re-registered.
Omitting the grant leaves factory merge disabled. Agent callers cannot supply it.
The panel must derive it from its project opt-in, never from a task or prompt.

Native `standing_covered` uses this retained grant for the same project and exact
repository. Merge still requires the existing verified artifact, current exact
head, successful checks, independent review and SHA-guarded provider write. A
successful start acknowledges authority, not successful delivery or verification.
The panel must not report automatic merge as available on a backend that does not
accept this contract, or without its opted-in policy and live credential binding.

### Binding standing grants and question routes

Attended operation remains the default. An authenticated Owner may opt a GitHub
trigger binding into `standing_grant: {repository, actions}`. The repository is
exact; actions name issue writes (`issue.comment`, `issue.add_label`,
`issue.remove_label`, `issue.rejection_comment`, `issue.question_comment`,
`issue.evidence_comment`, `issue.status_comment`, `issue.publication_status`,
`issue.accepted_label`, `issue.rejection_label`) or PR writes (`pr.open_pr`,
`pr.comment`, `pr.mark_ready`, `pr.review`, `pr.close_pr`). Git push, branch
removal, story mutation, other bindings and other repositories are not covered.
Saving or enabling a grant requires Owner authority. Binding inspection includes
the grant; omission means per-effect approval. Preparation and the native write
boundary both recheck the enabled binding and its retained source admission.
Source freshness, exact effect ownership and uncertain-write reconciliation still
apply. Escalations remain enabled whether or not a binding has a grant.

`inbox/approval` declares `complete`, `declined` and `expired` graph ports. A no
answer routes `declined` as an ordinary completed activity, not a run failure.
The optional activity config `timeout_ms` is a positive bounded duration and
requires an explicit `expired` route. Its deadline starts when the question is
prepared, is retained across answers/restart, and is capped by the run deadline.
Expiration never approves or dispatches the activity. The expired outcome remains
readable after a restart or cache eviction. Without `timeout_ms`, the question
waits as before. The PR-review template ends a no answer as `declined`.

Fresh and recovered agent roles use the same source-bound `report` output with
the current retained ACP identity. A tool-less role may continue in a fresh
session on its original artifact; a role with tools requires their settled
results. Continuation does not reserve another review ticket, and old session
or source generations cannot replace the retained report.

The built-in GitHub PR-review template uses only the review connector's
publication question. The three-way review and verification results reach that gate.
The normal publication question includes the verification summary; an unverified comment
names the missing evidence or quotes the contributor instruction attempt. Without
a grant, publication asks once; declining completes the run with `declined` and sends no review. A matching
`pr.review` standing grant removes that question, including when verification
reports a defect or unverified verdict. Missing or malformed source/check data routes to a
COMMENT and `verification_needed`, never to an approval or request for changes.
Malformed or missing model JSON/schema keeps the existing uncertain-effect lifecycle:
nothing is published, approved or merged, and the Owner is asked.
The `@2` review descriptor adds optional `details` input and a `declined`
outcome. Existing released `@1` publications keep their original ports and need
no edit or republication.

### Kernel and host policy

The neutral actor schedules host-provided question deadlines and periodic
reconciliation. The native host identifies approval and worker effects and
supplies the worker observation interval; the kernel does not inspect their
handler names or configuration. Delivery starts use the delivery preset's run
budget. Manual PR review uses the selected trigger binding's run limits.

### Native review refusal diagnostics

An unattended ACP review keeps the upstream JSON-RPC error code and data. A failed
turn remains uncertain, not approved. The retained diagnostic includes upstream
data, so a process-backend startup refusal does not appear only as `Internal
error`. Structured fields remain available in the one-shot error response; no
permission, confinement, or workflow routing policy changes (#3477-ef67).

Reconciliation and cancellation reuse a native review's retained stopped
observation, including its original uncertain outcome and diagnostic. They do
not repeat the review or invent process-stop evidence. Missing or unstopped
observations still require service evidence; workspace-release policy is
unchanged (#3478-8457).

### Workflow ACP subscription environment

Factory workflow-owned model connections (first launch, restart recovery and issue
triage) share one credential decision. Only the `openai-codex` provider resolves the
run's live credential binding immediately before each new ACP connection. The
provider is the prefix before the first `/` in the exact `request.model` value sent
to ACP; model names can contain further slashes. Explicit non-Codex providers such
as `ollama` and `openai` do not call the subscription resolver or receive its token.
Factory launches refuse missing provider/model components and whitespace or control
characters, without resolving a default model. An unavailable exact model is refused
by the existing ACP option check; no prompt runs on a fallback model.
The node request is `POST /credential` with
`{"kind":"openai-codex","repository":"owner/repo","bearer":"<lease bearer>"}`.
A successful response is `{"token":"<access token>"}`. The node must check its
live lease before and after refreshing the subscription token. Expired, denied,
cancelled and quarantined leases must return a refusal, not another identity.
The existing `kind: github` resolver remains separate and unchanged.

Only `OPENAI_CODEX_ACCESS_TOKEN` is passed to the owning ACP child's existing
per-connection environment port. There is no arbitrary workflow environment map,
global daemon mutation, credential cache, or additional secret store. The ordinary
`start_factory` transport-only reference and in-memory project/request/run binding
are reused. A Codex connection without registration after restart is refused.
Terminal settlement releases the binding; cancellation or expiry during resolution
refuses the Codex launch. Resolver refusals return fixed text, never response bytes or secrets.
Run inputs, start records, events, inspection and model-session receipts contain
neither the token nor its launch environment. Non-factory workflows keep their
existing launch behavior.
