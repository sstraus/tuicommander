# Neutral Workflow Designer

The Designer edits project-owned neutral drafts. It is not a second workflow
runtime and does not infer execution authority from subjects, references or labels.

## AI-first target

Approved December 13, 2026. This section describes the target; the workspaces below document the current product.

**New workflow** starts with a request, not a component picker. Show a short proposal and only the decisions the agent cannot safely infer. For example, ask whether to submit a review or wait for approval, not which connector field carries the PR number. Previewing a proposal, saving a draft and activating it are distinct actions. Accept changes in natural language globally or in the context of a selected node. Show what changed before applying a revision.

| View | What the user can do |
|---|---|
| Graph (default) | See all declared paths before a run. Follow active nodes, distinguish waiting from failure, inspect a step or ask for a change. Show parallel completion counts and loop iterations, not a guessed overall percentage. |
| Details (optional) | Inspect the selected operation, bindings and any script. The definition pinned to a run is read-only. Agent edits use the same draft store as the Designer. |
| Execution | Inspect ordered events, results, errors and unresolved decisions. Select an occurrence to locate its node and source. Return to following the live run without losing the selection's revision. |

Keep one revision, run and selected occurrence across views. Do not mix draft source with a published run. The backend supplies the topology and observed state. Dynamic bodies need an explicit scope; never present an observed trace as a complete graph. Report actual decisions where paths converge. After reconnect, restore highlights from committed history, not the visible event page.

Before replacing the current authoring flow, demonstrate form-free creation and revision, a PR review with parallel checks, an issue awaiting clarification and a bounded multi-agent loop. Verify that changing a draft leaves an existing run intact and that rejecting a proposal has no external effect.

## Workspaces

- **Header:** one row holds the **Drafts** menu (drafts with revision and
  publication state, a blank draft and the built-in templates), the workflow name, the save state and **Validate**, **Save draft** and
  **Publish**. The Workflows dialog appends **Plans and stories** and Close.
- **Design:** the left **Add step** palette lists neutral controls, installed
  catalog descriptors and the project's published workflows; the refresh icon
  reloads the catalog.
  **Add as subflow** places a published revision on the graph as one activity:
  the backend `save_subflow` action registers it with its exact content pin and
  interface, or the existing operation for that revision is reused. The Designer
  never computes a digest. Search filters controls by name and catalog
  activities by namespace, name or purpose. The central canvas draws actual named control
  routes. Select a node to edit it in the right inspector. The inspector shows
  the node title, kind and catalog purpose once, then the label, then
  collapsible sections: Configuration and Inputs open, Outputs, Contract
  (catalog id, named outcomes, capabilities, raw descriptor) and Presets closed.
- **Inputs & returns:** three tables (Inputs, Returns, Subject), each with
  Name, Type and Presence columns and an add row at the bottom. Add, rename and
  remove typed root fields and edit their type/requiredness. A return row picks
  its source in the same row ("Value from"); there is no separate mapping block.
  Subject uses a None / Optional / Required switch. Renaming or removing a return
  field moves or drops its return mapping.
  A mapping picks the activity by its node title and the field from the
  descriptor's declared outputs (or the declared workflow inputs); free text
  remains only where nothing is declared. Existing defaults remain intact;
  advanced editing can change them.
- **Preview & runs:** runs on the left, the selected item on the right.
  **Start run…** and **Dry run…** open their forms in the right pane. Dry run
  sends sample inputs/subject to the backend's pure intent preparation; it
  neither starts a run nor persists a draft. Unknown values and unavailable
  preparation are not simulated success. **Start run** always starts the latest
  published revision, with typed inputs and explicit limits (folded behind their
  summary); edits made after that publication are not part of the run. The run
  summary shows status, current node and returned values; the exact snapshot and
  events stay in a disclosure.
- **Advanced:** a section nav shows one section at a time: Trigger bindings,
  Correction region and Definition JSON. A pinned publication (inspection and
  cloning) shows above the section. The full-height JSON editor applies only on
  **Apply**; the backend validates it before it replaces the current definition.
  **Revert** restores the current definition.

The whole Designer, palette and inspector forms included, uses toolbar control
density (22px; 44px at touch widths), so header, canvas and panels share one
control size (Boss, 2026-11-25).

## Graph editing

Select a source node, click one of its route pills under its card, then click
a destination node. The pending connection names the source and port. Cancel it
with the button or Escape in the canvas. The inspector offers the same operation
through named destination selectors; Unconnected removes only that port's edge.
An invalid imported target remains visible as Missing destination for repair.
Changing destinations preserves sibling routes, instance configuration, typed
bindings, scopes and editor labels.

Fit graph scales the graph to the canvas width, between 60% and 100%; a long
graph keeps its size and scrolls vertically. Zoom controls float over the canvas.
A node shows its label, or its activity or control name, numbered only when
another node shares that name; its kind is shown below. Nodes on a common control layer occupy separate lanes. A
cyclic, disconnected or missing-target draft still renders for inspection;
rendering does not certify validity. Layout, selection and viewport state are not
saved as executable semantics. Opening another draft resets pending connections.
No drag/drop or pointer-move behavior is added by this workspace.

Activity ports come from the exact namespace/name/version descriptor. Neutral
conditions retain true/false/unknown, scopes their existing complete/blocked or
complete/exhausted/unknown/failed routes, and ends their named outcome. Neither a
route label nor a presentation label changes the backend contract.

## Persistence and validation

Save retains editor labels beside the same neutral definition with expected
revision fencing. Unsaved drafts cannot be replaced by another selected draft,
blank draft or template. Publication still saves no pending edits: it requires a
saved draft and backend validation before publishing. Catalog refresh updates
metadata without replacing unsaved authoring state.

Desktop IPC, HTTP and MCP retain the existing shared neutral action service.
This presentation change introduces no new endpoints or client-side scheduler.

## Current authoring boundaries

The generic catalog and complete definition remain available; this is not a
fixed business-process wizard. Conditions, collections, loops and fork/all-join
scopes are authored natively in the scope inspector, and a scope node opens a
read-only topology of its declared bodies (a view of declarations, not a second
control graph). Recursive object/projection mappings use native source forms;
root and return schemas support add, rename and remove with return mappings
following the change. Published workflows can be added as subflows from the
palette; the backend `save_subflow` action pins the exact publication.
Advanced definition stays available for anything outside these forms.

Scope body ownership: every activity instance has exactly one owner, an ordinary
activity node or one scope body/branch. Body pickers offer only unowned
instances plus the scope's own current body, a new scope never defaults to an
ordinal held by another owner, and choosing a new catalog body for a collection
or loop replaces its body instance in place (a loop's carried results are then
cleared and must be bound again) so no orphan instance is left for the backend
to reject. Selecting a different existing instance from the picker can leave the
previous one unowned; it is offered again until it is assigned.

A conservative return warning is not control-path dominance proof. Backend
validation remains authoritative for types, reachability, cycles, scopes,
required inputs, bounds and publication pins. Side-effect-free preview is not a
live execution test or an approval.

## Live runs and approvals

**Preview & runs** lists active and recent runs, newest first. The list shows
the open workflow's runs by default (**This workflow**); **All in project** shows
every run, because the backend list is project-wide. Select a row to inspect it;
no run ID entry is needed. Each row has a status dot and names the workflow,
publication revision, current node, status and update time (full timestamp and
run ID in the tooltip). Waiting for approval
is distinct from running. The read-only run graph uses the retained publication,
including its labels, and marks current, completed, failed and waiting nodes with
text and visual states. The graph opens at full size and shows scrollbars on the axes that overflow.
Drag the run graph with the mouse or one finger to pan. Use the mouse wheel
or pinch with two fingers to zoom around the pointer or the pinch midpoint.
Use **Fit to view** for an overview; select it again to return to full size.
Dashed routes touch an unvisited node. A solid route does not prove the run took it.
Node history comes from complete verified backend replay,
so paging the raw events does not erase graph progress. `workflow-run-changed`
refreshes the list and selected inspection; reconnect refreshes both.

An unanswered workflow approval opens a dialog even with the Designer closed.
The dialog is up to 640 px wide and keeps margins on narrow screens. Its question
and Markdown evidence accompany **Approve** and **Decline**.
**Later** leaves it in the attention inbox and the pending approval count.
An attention toast opens the same dialog; sound follows notification settings.
Desktop and mobile shells share this host. A closed mobile client receives the
existing mobile push notification and restores pending approvals when opened.
The first accepted answer wins through the existing sequence/revision-fenced
command. Other clients retract the dialog, count, bell item and toast on the next
run event; expired, superseded and terminal-run questions are not presented.

The run selection survives workspace tab changes. Bursts of progress events coalesce run-list refreshes over 100 ms. The list retains every projected active run and the latest 50 terminal runs; unreadable histories have an individual unavailable row. Typed operator approvals disclose the exact retained request as well as their Markdown question and details.
