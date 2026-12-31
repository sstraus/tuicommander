# Native plans and stories

A detached **Plans and Stories** window without a project shows **No repository
selected**. A later Stories reveal opens the target project in that same window.

## Story backend

The compact backend disclosure beside **Workflow** identifies **TUIC native** or **Wiz**, automatic detection or an explicit override, availability, version and selection reason. Expand the reason for installation and failure details. Select **Approve installed Wiz connector** only after you inspect the displayed installation path and identity. Approval applies to every applicable Wiz project on that host; installation updates require new approval. Without an explicit selection or a usable connector command, automatic detection keeps a project on native if it has a non-archived native plan and no connector approval has ever been saved on this host. This includes plans whose stories are all done and missing connectors. The reason shows pending approval only when a connector identity is available; otherwise it shows the connector error. A saved approval, including a broken approval file, prevents this native continuity rule. Approved connectors and explicit selections keep precedence. Projects without non-archived native plans keep the usual detection behavior. Native plans stay readable and writable. Selection reads only native records and never starts or probes an unapproved connector. Unreadable native records cause an error. Refresh and project changes reload both identity and supported controls. The dialog defaults to **All plans**; choose one plan only when needed. To compare the Stories ticker with the dialog, use **All plans**, non-archived plans and stories, **Open** status and no story-type filter. The ticker reads the same selected-backend aggregate across all plans, including native records when native is selected. Backend failure clears a stale ticker instead of guessing from filenames.

Choose **All plans** in the Plans column to show stories from every non-archived plan together in List or Kanban. Each story row and card shows its plan title. Status, type and archived-story filters apply to the combined view. **Archived plans** switches the combined view to archived plans only, as it does for a single-plan view. Select a specific plan to filter back and enable plan editing or story creation. Story detail, status actions, workflow starts and run history use the selected story’s own plan; dependency choices stay inside that plan.

New story and Edit plan keep the primary action, then Cancel, together at the bottom-left. New story has no permanent manual-prefix hint below acceptance criteria; `[MANUAL]` criteria remain supported. Story Edit stays in the story header. Disabled Add dependency exposes its reason as a native tooltip and accessible description.

The dialog has three fixed columns: plans, stories and an inspector. The inspector shows the selected story, or the selected plan with its source and **Open** when no story is selected; **Back to <plan>** returns from a story to its plan. A strip at the top of the inspector shows the plan state, the won't-fix count and the **Edit plan** and **Archive plan** actions in both cases. **New story** is the primary action in the dialog header; **New plan** is the **+** beside the Plans heading. **Archived plans** sits below the plan list. Edit plan and New story each use the main dialog area instead of a narrow list column. In Edit plan, choose a **Repository plan document**, or choose **Other link…** to enter a document path or URL in **Plan document or link**. A repository source path appears once below the picker. **Open** opens a local document in a file tab and leaves the dialog, or opens a URL in the browser. When Save is disabled, its reason is available on hover as a native tooltip and to assistive technology, without an extra line in the form. Save sends only changed fields using the revision captured when editing started. A conflict keeps the draft and requires Cancel and reopening Edit plan to load the latest version; an active-coordinator refusal keeps the source draft and displays the backend remedy. Successful saves refresh the plan list. Plan state appears in the detail pane. Header tabs stay on one scrollable row at narrow widths.

Native plans have a stored `revision`. `update_plan` takes `plan_id`, `expected_revision`, and `patch` with optional `title` and `source`. At least one field is required. The shared service validates both fields and commits them with one revision increment in one transaction; stale revisions leave the plan unchanged. Existing records start at revision 1. A metadata change changes the workflow planning and verification fingerprints, including plans with no stories. Source prose stays in the external document; the update does not move or rewrite that file. Source-changing edits are refused with a user error while a plan coordinator/planner attempt is running, including an unbound attempt or a paused run. Finish the coordinator or cancel its run first. Title-only and unchanged-source edits remain allowed. The same action is available through MCP, HTTP, desktop IPC, and `tuic story`.

Native stories are managed directly in TUICommander. Plans, stories, criteria, dependencies, and revisions are stored in its configuration directory. A plan names one project and a source document; its state is derived from its stories.

Open a project, then select **Plans and Stories** in the toolbar. Choose **New plan** to see Markdown plans in the project's `plans/` and `.claude/plans/` directories. Select a plan; its title comes from its front-matter `title` or first Markdown heading. Files in nested directories such as `plans/archive/` are excluded. Choose **Refresh** after an agent creates a plan file. **Add from path or link** remains available for another document; a web link needs a typed title because its document is not read locally. Add stories with acceptance criteria, priority, an optional story type, and optional relative file paths. Select a story to inspect its criteria, dependencies, and status. To work without an agent terminal, choose **Start work**, check criteria as they are met, then **Submit for review**. Approve the story or request changes; blocking and "Won't fix" are explicit manual actions. A dependency can be added while a story is Ready or Backlog. The dialog works in both desktop and browser mode.

Story details show the saved description and acceptance criteria before operational information. You do not need to enter Edit to read the description. Below, metadata shows the persisted origin, plan step, revision and claiming session. A live terminal name appears beside the stable session ID; closed or unavailable terminals retain the ID. Transition history shows committed commands, revisions and actors in backend order, with Refresh history and explicit loading, error and empty states. Transition history uses readable command labels and 1-based criterion numbers, with the current criterion text when available. Actors show a live session name or an eight-character session ID; hover the actor to see the complete session ID. The current history API does not return timestamps. New story offers Native or Plan step origin; a plan-step story requires a step label. When a story has no claiming session, its detail shows all live worker names, or **Unclaimed** if there are no live workers.

The dialog keeps the same viewport-bounded size when you switch tabs or select a story or plan. Long content scrolls inside its columns. On desktop, choose **Open in separate window** in its header to detach it into a resizable window. Choose **Bring back to main window** to return it; closing the detached window also restores the dialog. Browser mode keeps the dialog inline.

The Stories bar above the columns holds **Status**, **Story type**, **Archived stories** and the **List / Kanban** switch. Use **Status** to show all, open, or closed stories. Open includes every native status except **Done** and **Won't fix**. Combine it with **Story type**: feature, fix, refactor, chore, task, or untyped. Existing stories and creation requests that omit a type remain untyped; no type is inferred from origin or title. These filters and the **List / Kanban** switch remain selected for the application session, including when the dialog is detached and brought back. Detached windows receive the current controls in their panel parameters and return changes through the shared panel-action channel. The board has one column for each native status and uses the same filtered stories as the list. An empty status collapses to a narrow rail that stays a drop target; when no story matches, one empty-state message replaces the list or board. Select a card to inspect its story. Drag a card to change its phase: dashed outlines show legal destinations and the hovered destination has a solid outline. Release to submit the backend command with the displayed revision. An illegal destination or a backend refusal leaves the card in place and shows the reason. Escape cancels a drag. In List, each row has a keyboard-accessible Phase selector; selecting a destination submits immediately. Story detail groups the labelled Phase selector with Edit below the title. Selectors show only backend-provided legal destinations; automatic QA and dependency-bound destinations come from the same transition evaluator as a committed move. Archived records have no phase moves. A phase-read failure disables that selector and exposes its reason as a tooltip. It follows the Wiz Kanban column and card layout, but is a core Solid view with native story data. The separate Wiz plugin is unchanged.

The close button receives keyboard focus when the dialog opens. If the running backend predates native stories, the dialog asks you to restart TUICommander to load the newer backend.

A failed project read shows a plain read error with its path and **Retry**, not internal error codes or empty-project guidance. Retry reloads the project without discarding an open plan draft; a confirmed empty result shows plan creation controls.

Before loading plans, the dialog checks whether the running backend has native story support. A missing capability prompts a restart; a story action error remains visible as that action's error, shown as the plain message (for example `criteria are incomplete: unchecked indexes 1` or `plan document not found: <path>`), not as the raw HTTP response. Workflow Designer: **Publish** is disabled while the draft has no edit since its last publication.

"Won't fix" cancels a story without delivering its output. It never satisfies a dependency or releases a dependent story for work. The Rust service marks a story **abandoned** when it or any dependency path reaches a cancelled story; the dialog renders that label. A human can remove a direct cancelled prerequisite from a Backlog story; this changes that story's requirements and makes it Ready only when every remaining prerequisite is Done. A separate Blocked story is never automatically unblocked. A plan remains Active while an unfinished dependent remains. A nonempty plan becomes Done when every story is either Done or Won't fix; an empty plan stays Draft. The service supplies the cancellation count and **All cancelled** flag to the dialog.

Select a story and use **Run delivery workflow** in its **Delivery workflow**
section. The backend installs the delivery workflow on first use and owns the
story snapshot and run link. The section lists that story's runs; **Refresh**
reloads them. A run waiting for resume after restart offers **Resume**, which
reuses its existing run key rather than starting another run. A run that shows
**Blocked** has one line below it that says why the delivery stopped. Errors remain
visible in the section.

On first use, enter the project test command in **Tests**; until then **Run delivery workflow** and **Allow** are off. Quotes group arguments, and the command runs directly as argv, not through a shell; the backend pins it as the verification policy for later runs in this project. Agents supply the same one-time choice as `start_delivery {story, key, verify_command: ["sh", "-c", "pnpm install --frozen-lockfile && pnpm test"]}`; an explicit `opt_out` is never a default and has no control in the app: see [Deliver without tests](../backend/workflows.md#deliver-without-tests).

The commit hooks (`pre-commit`, `prepare-commit-msg`, `commit-msg` and
`post-commit`) run once after tests and before review, in the private
candidate copy. They run unattended with the same rights as the tests and can
have effects outside that copy; it is not a security sandbox. The pinned test
command must also prepare hook tools and dependencies in each fresh copy.
Installed hooks retain their relative links and manager support files. Hook paths
inside the project, including absolute paths, use candidate files. Global and
repository-local configured hooks run once. Message hooks may add ticket prefixes
and trailers while retaining the story message. Hooks are never skipped. A failure, missing tool,
120-second hook timeout or changed candidate returns findings to the worker,
within the same three attempts. A test-command timeout also returns correction
findings, including in repositories without hooks. Identical-byte rewrites are
allowed. No changes still ends as "nothing to deliver" without correction retries.
Detached-HEAD delivery remains supported. Only the exact prepared, tested and reviewed
commit is published locally, without running those commit hooks again. `post-commit` runs
before that commit is on the real branch. Adapt hooks that require the real ref.
Other Git hooks, such as `reference-transaction`, keep Git's normal behavior
and can run in the source repository on ref updates.
An unobserved hook result after a crash is uncertain and requires reconciliation,
not an automatic retry. After a crash that follows the publication, TUIC finds the
exact commit on the delivery branch and finishes the delivery without a second commit.

An existing installation whose verifier supports a policy but has none configured asks for the same one-time command. The backend preserves the current child definition and publishes the repaired child and root. If that repair is needed and the root draft has unpublished edits, the refusal names it: resolve or publish those edits in **Edit in Designer**, then retry. Existing commands and `opt_out` policies are never overwritten. A supplied command that differs from an installed policy is refused; omit it to use that policy, or edit and publish the workflow before changing it.

The command runs in a clean checkout and must install its dependencies. For example, enter `sh -c 'pnpm install --frozen-lockfile && pnpm test'` in the input. Agents pass `verify_command: ["sh", "-c", "pnpm install --frozen-lockfile && pnpm test"]`.

The same section says in words what the implement and review commands can do, and whether
the Orchestrator may start the workflow. **Allow** permits the bot for this registered
project and revision; **Stop allowing** withdraws it. A new revision needs another approval,
and a stale displayed revision is refused. When the published workflow has its tests turned off, a line above **Allow** says so,
and **Tests** shows **Not run**.
See [Bots](bots.md#allow-the-orchestrator-to-start-story-delivery) for the routes
that this permission does not restrict.

After an application update changes built-in scripts, the Owner can run the delivery
workflow again to install their current text in a new revision. The dialog names
the replaced scripts. Nodes, wiring, verification settings and labels stay as saved;
old publications and runs remain readable. The same update adds the story binding
and manual-recovery policy for hook preparation. The old bot permission does not move:
review the new revision, then allow the Orchestrator again. Each built-in step can
be in either the root or attempt graph, including a customized attempt saved in
Designer. A step missing from both graphs refuses by name. Unpublished draft edits
refuse only when installation needs a change; they do not block starting a current
published workflow. An installation older than 2.1.5 whose verifier has no policy
field refuses before writes: a script update cannot repair that graph. A non-Owner
caller cannot replace script text and receives the refusal that names **Run delivery
workflow** for the Owner; verification-command repair for current scripts stays available.

**Merge into** names a local branch that gets the finished commit; **Do not merge** leaves
it on its own branch. See [Bots](bots.md#allow-the-orchestrator-to-start-story-delivery)
for the merge rules. The row of a delivered run shows the branch that holds its result. A
click copies the full name.

To replace an installed test command or the target branch, change **Tests** or **Merge
into** in the story's **Delivery workflow** section and select **Save**, which appears
after a change. **Run delivery workflow** waits until you save. This Owner
action publishes a new revision through the same update path as the built-in
scripts. It does not start a run or move the Orchestrator's permission: review the
new revision, then allow it separately. A
`start_delivery` request with a different command still refuses and names
**Save**. A running delivery or a retry with its existing key keeps its
retained revision and command.

Use **Workflows** in the dialog header or **Edit in Designer** in the delivery
section to open the Workflows space. Definitions, publication and run inspection
live there; they are not a second plan-level Run history tab in this dialog.

Use `tuic story '<JSON action>' --project /absolute/project` to call the story service. For example:

```sh
tuic story '{"action":"create_plan","title":"Release","source":"plans/release.md"}' --project /absolute/project
tuic story '{"action":"list_plans"}' --project /absolute/project
tuic story '{"action":"list_plan_sources"}' --project /absolute/project
tuic story '{"action":"add_plan_source","source":"plans/release.md"}' --project /absolute/project
```

The result is JSON with a `type` and `value`. Supply the returned plan ID when creating a story:

```sh
tuic story '{"action":"create_story","input":{"planId":"PLAN_ID","title":"Implement","criteria":["Behavior verified"],"priority":1,"origin":{"type":"native"},"fileScope":[]}}' --project /absolute/project
```

Selecting a New plan source that already belongs to an archived plan shows its title and ID with instructions to enable **Archived plans**, select it, and choose **Restore plan**. This does not create a duplicate or restore the plan implicitly; an active source match still selects its existing plan.

## Amend a story

`update_story` takes `story_id`, `expected_revision`, and a camel-case `patch`. Omitted fields stay unchanged. The patch accepts `title`, `priority` (1–3), `fileScope`, `origin` (including a plan step), nullable `storyType` (`feature`, `fix`, `refactor`, `chore`, `task`), optional `problem` and `risk` (`low`, `medium`, `high`), ordered `criteria`, and the final `dependencies` set. Null clears `storyType`, `problem` or `risk`; old story records default both to absent. Unknown fields, invalid values, cross-plan dependencies, duplicates, cycles and stale revisions are rejected without partial story writes. Only unclaimed Backlog/Ready stories without active or paused workflow ownership can be amended. QA, like In progress, is not editable: manual verification must stay bound to its requirements. Unique byte-identical criteria retain their checks after reorder; changed, new or ambiguous duplicate criteria become unchecked. A priority-only patch preserves all checks. Amendments do not rewrite append-only story notes: a note keeps the subject revision recorded when it was added, even after a later amendment. Dependency changes recompute readiness. Planning and execution fingerprints include the amended requirements/revision, so existing evidence cannot certify changed work.

```sh
tuic story '{"action":"update_story","story_id":"STORY_ID","expected_revision":1,"patch":{"priority":3}}' --project /absolute/project
```

In StoriesDialog, select an eligible story and choose **Edit**. Edited titles must contain 1 to 200 Unicode characters after trimming. Invalid titles disable Save without truncating the draft. One form edits the title, priority, type, origin/plan step, problem, risk, ordered criteria, file scope and dependencies. Each criterion has its own textarea, with Add, Remove, Up and Down controls. Editing or moving one entry preserves every other entry exactly, including embedded newlines and indentation. File scope uses one path per line. **Save** sends only changed fields with the revision captured when Edit opened; **Cancel** discards the draft. The form hides lifecycle controls while editing. A revision conflict keeps the draft visible and never retries against a newer revision. Cancel and reopen Edit to load the latest record before preparing a new amendment. Workflow ownership is checked by the backend on Save, even when Edit was available when the form opened.

Read `get_story` first and use its current revision. After a revision conflict, reload the story before preparing another amendment. `criteria` and `dependencies` are final lists, not incremental commands. The existing `remove_dependency` action keeps its narrower cancelled-prerequisite rules; use `update_story` for a full requirement amendment before work starts. Plan ownership cannot be moved by this patch.

Changes to an existing story take its current `revision` as `expected_revision`; a stale request is rejected. The `start_manual` transition moves a Ready story into progress without a PTY claim. A terminal `claim` instead takes `--session-id` with a live PTY ID from the same project. Closing that tab releases its claim. A session-bound agent can perform the same transitions as other trusted callers. `transition_history` shows who performed each committed transition, including approval. Any trusted caller can approve after checking the acceptance criteria. Sessionless local HTTP records `local_api` provenance; a valid token records `human` provenance. These labels describe the transport, not a verified person. The desktop and browser dialogs both offer approval.

To remove a cancelled prerequisite, any trusted caller, including a session-bound agent, can send `{"action":"remove_dependency","story_id":"DEPENDENT_ID","dependency_id":"CANCELLED_ID","expected_revision":2}`. Use the dependent story's current revision as `expected_revision`. The dependent must be in Backlog and must already list the prerequisite as a dependency. The prerequisite must belong to the same plan and be Won't fix. Stale revisions, non-Backlog dependents, missing dependencies, and prerequisites in another plan or any state other than Won't fix are rejected.

Caller identity does not restrict dependency removal. Managed MCP calls, the Plans and Stories dialog, and CLI or HTTP calls use the same state and revision rules within their project scope. A managed caller does not need to omit its session identity to remove a dependency.

The same records are available through desktop IPC, guarded HTTP, and the `story` MCP tool. `Done` records an approval with actor provenance. In a manual plan with no workflow run, approval immediately releases dependents whose other prerequisites are Done. Once a workflow run owns the plan, a dependent remains held until its accepted prerequisite has a current integration receipt: the checked source commit must be merged into the canonical branch and TUIC must pass the published checks on the merge result. A later unrecorded ref or tree change invalidates that proof. Import, export, and bidirectional external sync are not supported. The optional mdkb search projection below is read-only.

API and CLI callers can filter `list_stories` by native `state` (including `qa`), `priority`, and `story_type`. Add `limit` (1–100) to page the results, then send the returned `next_cursor` as `cursor` with the same plan and filters. The `value` field stays an array; no cursor means the final page. Omitting `limit` preserves a complete filtered list. For example: `tuic story '{"action":"list_stories","plan_id":"<id>","state":"ready","priority":1,"story_type":"fix","limit":25}' --project /absolute/project`. Dispatch order is not affected.

## Manual QA

The dialog shows QA in the story list and its own Kanban column. Select **QA only** in the Status filter. In story details, check the manual criteria, then select **QA passed** or **QA failed**. **Submit for QA** is available during development or review; the backend validates its criteria.

Use the **QA** state when development is complete and only human checks remain. Prefix a manual criterion with `[MANUAL]` when you create the story, or send a transition command such as `{"set_criterion_manual":{"index":1,"manual":true}}`. Set `manual` to `false` to remove the marker. Indexes start at zero. The marker is part of the criterion text, not a second checklist.

Starting work, claiming a story, checking or unchecking a criterion, changing its manual marker, and submitting review evaluate QA readiness in the backend. An In progress or Review story enters QA when at least one criterion is unchecked and every unchecked criterion is manual. An open non-manual criterion prevents QA. An all-manual story enters QA when work starts. This automatic transition shares the triggering revision and transaction and releases its terminal claim.

Use `"submit_qa"` to move an In progress or Review story to QA explicitly. It requires at least one manual criterion and no unchecked non-manual criteria. In QA, check each manual criterion after it passes, then send `"approve"` to reach Done. Approval refuses any unchecked criterion. Send `"reject_qa"` after a failed check to return to In progress. Unchecking a non-manual criterion or removing the manual marker from an unchecked criterion also returns the story to In progress. All commands require the current `expected_revision`.

If a workflow starts a Ready story whose checks are all manual, the story enters QA and the run pauses before it reserves an implementer spawn or creates a worktree. While QA remains pending, resuming the run does not launch an implementer. After QA approval, resume settles the unspawned implementation attempt from the durable Done story, including after daemon recovery. Run history records native approval instead of an agent report. No spawn, worktree, check receipt or integration receipt is invented; later workflow steps retain their normal requirements. Blocked, Backlog and Won't fix stories pause before implementation. Fail QA back to development when implementation changes are required.

QA is not Done: it keeps a plan Active and does not release dependent stories. Story lists return `status:"qa"`; the project summary reports a separate `qa` count. Run history incidents identify QA stories with source `story_qa`, including after an agent attempt completes, and describe the next human action. Existing stored story documents, revisions and checks are retained without a JSON rewrite when the status constraint is upgraded.

## Which caller can do what

| Caller | Scope | Reads | Story actions (claim, check criteria, submit review, add dependency, create, approve) | Administrative actions (reject, block, unblock, won't fix, start manual, remove dependency) |
|---|---|---|---|---|
| `story` MCP tool in a managed session | The session's own registered project only | Yes | Yes | Yes |
| Plans and Stories dialog | The open project | Yes | Yes | Yes |
| `tuic story ... --project /abs/path` (HTTP `POST /stories/action?path=...`, loopback or authenticated) | Any project named by `--project` | Yes | Yes | Yes (actor provenance follows the session or credentials) |

An orchestrating session in another project cannot read or approve this repo's plan through its `story` MCP tool: the tool resolves the project from the calling session, so a plan id of another project is refused with `plan does not belong to project`. It can do both from a shell with `tuic story '{"action":"plan_view","plan_id":"..."}' --project /abs/path/of/the/repo` and, for review, `{"action":"transition","story_id":"...","expected_revision":N,"command":"approve"}`. That path carries no session identity, so it records local API provenance unless credentials are supplied; as stated above, this is a workflow convention, not a security boundary. No cross-project MCP path exists, and none was added.

## MCP tool schema

Send the service action itself as the tool arguments, for example `{"action":"list_plans"}`. The `story` tool publishes the full `StoryAction` JSON Schema (actions, fields, types, enums, the `origin` tag shape, priority range 1 to 3) in its `inputSchema`. It is generated from the Rust types, so it follows the code. Story fields inside `input` and `patch` are camelCase (`planId`, `fileScope`) while the action fields are snake_case (`story_id`, `expected_revision`). The former `workflow action=story` envelope is refused; there is no alias.

Actor identity is tracking only and never restricts an action. Localhost remains trusted, including local token exchange. Administrative story decisions use the same state and revision rules for human, local API and managed callers.

A workflow plan reaches Done after all stories are approved and their integration checks are current. Moving the canonical branch or committing new work returns the plan to Active until those checks are recertified. Manual plans continue to finish through approval.

## Workflow Designer and runs

The Designer edits the neutral workflow definition. Its graph layout is derived
from the definition; it is not saved node coordinates. Catalog activities and
control nodes expose their declared outcome ports, and connections update the
selected source/port mapping.

In **Preview & runs**, **Start run…** starts the latest published revision with
typed inputs, an optional subject and explicit run limits. Unpublished edits do
not change that run. **Dry run…** prepares intents without starting execution.
The run view shows retained status, returned values and event details.

See the [Workflow Designer](../frontend/workflow-designer.md) for graph editing,
parallel controls, publication and run inspection, and
[Workflow definitions](../backend/workflows.md) for runtime contracts.

## Notes through the API and CLI

Append commentary with `tuic story '{"action":"add_note","story_id":"STORY_ID","expected_revision":1,"text":"Verified the observable effect"}' --project /absolute/project`. Read it with `{"action":"list_notes","story_id":"STORY_ID"}`. The backend records the author provenance, time, and subject revision. Notes cannot be edited or removed, and adding a note does not change the story revision or invalidate its workflow evidence.

An optional `receipts` array holds up to 16 `{runId, commandId}` references to persisted workflow receipts in the same project and plan. These are references, not copied results or proof of current approval. Note text is required and limited to 16,000 characters. The same actions are available through `workflow action=story` MCP, HTTP, and desktop IPC. Select a story and use **Notes and evidence** to read its trail. Each entry shows author provenance, time, the revision it was written against, and any workflow receipt references. Enter text in **Add note** and choose **Append note**. Errors keep the draft; a confirmed append clears it. Use **Refresh notes** to load a note added by an agent or another window. Selecting another story starts a separate empty draft.

### Reversible native record archival

In Plans and Stories, **Archive plan** and **Archive story** move the selected record out of the default list. Use **Archived plans** or **Archived stories** to select archived records, then choose **Restore plan** or **Restore story**. The toggles are independent, so archived stories remain reachable inside active plans. Archived detail stays readable; restore before starting work. Backend refusal messages remain visible when a claim or active run owns the record.

All native story transports share `archive_story`, `unarchive_story`, `archive_plan`, and `unarchive_plan`. Story actions take `story_id`; plan actions take `plan_id`. Each requires `expected_revision` and returns the updated record with its incremented `revision` and `archived` flag. Stale revisions fail without a write. Archival preserves status, criteria, dependencies, and child archive flags; it never deletes records or cascades to children.

`list_plans` and `list_stories` default to `archived: false`. Set `archived: true` to select archived records. The story filter combines with the other filters and is bound into pagination cursors. Direct reads remain available. Default plan views and workflow dispatch omit archived stories; archived plans and stories cannot start manual or workflow work. Restore the parent plan before starting its stories.

Both archive and restore refuse claimed stories and plans that contain a claimed story. Story archival also refuses any prerequisite that is not Done while an open dependent references it, including inside an archived plan. The refusal lists the dependent IDs and leaves the record and history unchanged. WontFix does not satisfy dependencies. Done prerequisites and unresolved stories with only closed dependents remain archivable. Adding a dependency to an archived unresolved story requires restoring it first; both dependency editors enforce this rule. Whole-plan archival does not change dependency readiness. An active or paused plan-root workflow owns the plan's story set. A story-root workflow owns its target and execution stories, not unrelated siblings. Cleanup of an owned story or its parent plan is refused until the run ends. The workflow writer lock remains held through the archive transaction, so a concurrent run cannot start between the ownership check and the write.

`story_archive_history` (`story_id`) and `plan_archive_history` (`plan_id`) return `{type:"archive_history",value:[{revision,archived,actor}]}` in revision order. Events commit atomically with the record and retain caller provenance. Existing status transition history remains separate. Consecutive archive-only revisions preserve accepted-work integration receipts; a work change or a moved canonical Git ref still invalidates them. Example: `tuic story '{"action":"archive_story","story_id":"<id>","expected_revision":1}' --project /absolute/project`.

## Ideas through the planner

Ideas are separate from append-only story notes. They use the Ideas panel's `notes.json`, not the story database. No plan is required.

```sh
tuic story '{"action":"add_idea","text":"Investigate a smaller build","source":"ego"}' --project /absolute/project
tuic story '{"action":"list_ideas"}' --project /absolute/project
tuic story '{"action":"update_idea","idea_id":"note-ID","text":"Investigate the incremental build"}' --project /absolute/project
```

The same inputs work as arguments of the `story` MCP tool. MCP uses the calling session's project. CLI and HTTP use the named project. `add_idea` records the owning repository's registered UI key as `repoPath`. Canonical Windows paths and existing symlink aliases resolve to that same key. Existing Ideas with equivalent canonical paths also use the registered key when loaded; `list_ideas` includes that project's Ideas and global Ideas, just like the panel. `update_idea` can change only text on an Idea owned by that project. It preserves the id, timestamp, source, image list, used state and repository assignment. Global Ideas are visible but cannot be updated through a project-scoped action.

Text is trimmed and must contain 1–16000 characters. Optional `source` must contain 1–256 characters after trimming. Without it, the source is the bound session id, or `local-api` for a sessionless request. Replies are `{type:"idea",value:Idea}` for add/update and `{type:"ideas",value:Idea[]}` for list. Idea records have camelCase fields: `id`, `text`, `createdAt` (Unix milliseconds), `repoPath`, `repoDisplayName`, `usedAt`, `images` and `source`.

All mutations use the backend's locked notes writer. An `ideas-changed` desktop/SSE event reloads the panel without saving the read back. Local edits finish before reload; stale UI snapshots apply only their changed ids and fields to current disk state. They cannot remove unseen agent additions or restore a remotely deleted Idea. Concurrent text edits use the last committed text intent.

## Draft a story from a request

In **New story**, type the request in plain words and choose **Fill with AI**.
The configured ego executable and model run one isolated, unattended turn through
TUIC's existing one-shot path. No new provider client or API key is used.
Title, story type, priority, problem and acceptance criteria fill the editable form.
Nothing is saved by Fill: review and edit the fields, then choose **Create story**.
Manual creation remains available without AI.

A filling status and **Cancel fill** action stay visible during generation.
Cancel stops the owned model turn and waits for connection shutdown when it has
started; cancellation during initialization waits for initialization cleanup before
shutdown, without submitting a prompt. Failed or malformed replies keep the request
and existing form fields. Late cancelled replies never replace the draft.
Generated criteria are one requirement per line; `[MANUAL]` stays a native QA marker.
The reviewed problem is saved atomically with creation through the optional
`problem` field beside `input` in the `create_story` action.

For a remote repository, Fill with AI reserves, generates and cancels on the
repository's owning daemon. Changing the viewed project or closing the dialog
does not move cancellation to a different machine.

## Search native stories with mdkb

When an mdkb daemon with external-ingest support is running on the owning host,
TUICommander pushes native stories into its project index under source
`tuic-stories`. Search by a title, acceptance-criterion phrase or note with
`mdkb search "phrase" --root /absolute/project`. Closed and archived stories
remain searchable. The result is read-only: use the native story tools to change
it, not mdkb. Plans remain their existing source documents.

The story database remains authoritative. No story Markdown file is written to
the project, and there is no `.tuic/stories` directory to commit or ignore.
Committed story changes and notes wake a background sync on both desktop and
headless hosts. Network calls never run inside a story mutation. An unavailable
daemon does not prevent creating, editing, checking or closing a story.
TUICommander retries every 30 seconds and compares story IDs and ingest revisions
on each connection, sending only missing or newer records. It does not start or
restart the daemon for this integration. The project must be admitted by mdkb's
root whitelist and must already have an mdkb store (a `.mdkb` folder; a linked
worktree uses the store of its main checkout). TUICommander does not create the
store: run `mdkb init` in the project to include its stories in the search. The
next sync sends them.

The persisted ingest revision also advances for notes, without changing the
story revision used by workflow proof. A deletion retains an ingest tombstone;
archiving is not deletion. Another isolated TUICommander instance can index the
same project, so unknown IDs in mdkb are not deleted. Push failures are logged and
retried. A document exceeding mdkb's 4 MiB request limit remains unsynchronized;
its story mutation still succeeds. Restoring an older story database can leave
mdkb with a newer revision: this conflict is logged, not silently overwritten.
The indexed update time begins at migration for existing stories; it does not
claim to reconstruct historical transition times.

Story search synchronization retains its durable ledger when a project directory is removed. Missing paths and paths replaced by files are skipped without RPC attempts or repeated warnings. Synchronization resumes automatically when the project directory exists again; other projects continue syncing.

### Read legal phase moves

`available_transitions` takes `story_id` and `expected_revision` and returns `{type:"available_transitions",value:{revision,moves:[{status,command}]}}`. It does not change the story or transition history. The backend evaluates the same status, criterion, dependency, archival and workflow-start rules as a commit; each destination appears once. Actor-specific approval rules still apply. The reply is a snapshot, not a reservation: submit the chosen command through `transition` with that revision. A stale revision fails without a write; refresh before preparing a new move. This action shares the existing IPC, HTTP, CLI and MCP story envelope.

The Plans and Stories toolbar pill shows active-plan, Ready and In progress counts with distinct glyphs and a tooltip line for each number. Ready comes from the Rust `summary` action, not a frontend subtraction; Done/total remains the progress bar tooltip. Ready-only work therefore remains visible when no story is running.

The Workflow Designer places nodes without saved positions in downward flow layers by distance from Start. Wide layers and tall graphs scroll instead of reversing flow. Saved node positions stay unchanged. Orthogonal connectors avoid node rectangles and end with target arrows. Outcome labels sit on their own connector; a label on a vertical segment rotates with it. Back and self links follow visible return routes.

In the Workflow Designer, open a saved draft, edit its review policy or Agent contract, then Save draft and Publish. Use Duplicate draft to create an independent unpublished workflow with template provenance. Discard draft restores the latest publication; an unpublished workflow discards only unsaved local edits. Published revisions and active runs stay unchanged. Inspect published revision opens a read-only snapshot; Call and Story Dispatch nodes also link to their exact pinned revision. Run timelines offer Inspect live pins and Inspect replay pins with separate review, reject, repair and check-attempt counts. If Start needs a host routing policy, review the exact saved profile/model/effort/tool/scope proposal and explicitly import it. Missing or ambiguous settings remain blocked; no alternate profile is chosen.

### Inspect delivery and cost

In **Run history**, select a run and expand **Inspect delivery and cost**. Expand a delivery to see its pinned definition, policy and branch activations. Reports, questions, partial integration, proof obligations and incident next actions retain their existing owners. Evidence buttons open HTTP links or absolute local assets; **Open owned session** selects a retained terminal and is disabled when that session is unavailable. ACP identity remains visible without inventing a terminal.

Provider usage shows known tokens and exact recorded money with its currency and rate source. Missing receipts say **unknown**; subscription API equivalents stay estimates, so they cannot claim settled cost parity. Machine command time is separate. Expand **Usage attribution and sources** to inspect the direct requests and owners. A disconnected refresh retains the last committed status and displays a separate warning. **Next cursor page** reads retained events; **Refresh evidence and cost** reloads the committed view. The English/Italian digest can be recovered from the durable run after reconnect.

### Backend continuity and approval identity

Automatic detection follows the [native continuity rule](#story-backend). Expand backend details to choose **Use TUIC native** for retained native records, or **Use automatic selection** to return to detection.
On phones, filters and header actions wrap to fit the screen. Each phase selector sits below its story title. Backend details open in an inset bottom sheet. Tap outside it or
choose **Close** to return to the story without changing the backend.
Do not change backends during an active or paused workflow run. The current
neutral run engine does not pin story backend identity; use the explicit native
override before continuing an existing native run.
Registry scopes resolve local > project > user for the canonical owning project;
remove duplicate winning-scope installations in the plugin manager if requested.
Approval binds the displayed installation and entry/version identity. Dependencies
are not fingerprinted. A changed entry/version between display and click requires
refresh and a new approval. No native or external records are migrated.

### Limited external editing

A backend can offer title, priority and criterion addition without promising the
full editor. Edit remains available for supported fields; unsupported metadata
and editor dependencies are disabled. Save one title, one priority, or one new
criterion at a time. Multiple simultaneous changes cannot be saved. Native and
legacy full-edit backends retain their existing editor behavior.
