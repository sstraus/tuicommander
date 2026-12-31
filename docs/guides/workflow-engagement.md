# Engaging TUIC workflows from an agent

This guide tells an agent (Claude, Codex, ego) **when and how** to hand work to a TUIC workflow instead of orchestrating it by hand with `repo`, `agent` and `session`. The backend reference is [`docs/backend/workflows.md`](../backend/workflows.md); this page is the entry point.

## 1. Workflow or manual orchestration?

| Use a workflow when | Orchestrate by hand when |
| --- | --- |
| The work fits an installed shape: story delivery, PR review, issue triage, or a published draft. | No published definition fits, and building one costs more than the task. |
| You want a durable run: it survives a restart, records evidence, and a human can inspect it in the Designer. | You must run several independent changes **in parallel** on the same project (see §6). |
| Each step must be bounded: correction loops with a cap, a reviewer separate from the implementer, a commit only after approval. | The task needs a decision that the workflow cannot express (a merge across foreign dirty work, a security confirmation). |

Do not decide "manual" because you did not see the tool. Check first (§2).

## 2. Find the tool

- MCP name: `workflow` (Claude Code: `mcp__tuicommander__workflow`). In Claude Code it is a **deferred** tool. Load its schema with ToolSearch `select:mcp__tuicommander__workflow` before the first call.
- TUIC lists the tool only for a bound project that has an installed neutral catalog, a workflow definition or an active run. A client that ignores `notifications/tools/list_changed` sees it only after an MCP reconnect.
- The MCP tool has one action, `neutral`. Every call has this shape:

  ```json
  {"action": "neutral", "input": {"action": "<neutral action>", ...}}
  ```

- The project comes from the live managed PTY/ACP binding of the caller. You cannot pass another project.
- First call: `{"action":"catalog"}`. When it fails with `native catalog not installed`, you can edit drafts and inspect old runs, but you cannot preview, publish or start runs.

The same service also answers desktop IPC `workflow_neutral_action` and HTTP `POST /workflows/neutral/action?path=<project>` (body = the neutral action). Replies are `{type, value}` with snake_case fields on all three transports.

## 3. Authority

- An agent needs **Operator** authority, in its captured ceiling and in its current capability set, to run script, model and connector steps. Paid model calls need no separate approval per call.
- HTTP and Jira/GitLab mutations also need the exact ledger write approval. Push authority is separate.
- An agent may `answer` only questions of its **own** run. The authenticated owner (Boss) may answer any run.
- Fields in a request never grant authority.

## Conversational drafts

Start with the user's goal, not a component form. Reuse the bound project, available templates and known model settings. Ask about missing prerequisites and material decisions only. Explain the trigger, external writes, stop conditions and differences from the previous draft. Do not infer publication, trigger activation or run permission from a request to edit.

Example: “Do not post the review if verification fails.” Send the following through `workflow`:

```json
{"action":"neutral","input":{"action":"author","base":{"kind":"template","key":"github-pr-review","name":"Verified review"},"edits":[{"op":"route","node":"verified","port":"false","target":"blocked"}]}}
```

Read `value.changes`, `validation` and `warnings`. Configure both `checks` branches (`review`, `verify`) with the `model` edit using the project's actual profile, model and effort. Repeat the proposal without a digest after changing any edit. To save, repeat the same input with `save_digest` set to the returned `value.digest`. Keep the returned draft ID and revision. If the reply is lost on creation, check `list_drafts` before retrying: creating from a template or definition is not idempotent.

For subsequent requests use `base: {kind:"draft", id, expected_revision}`. On conflict, inspect the current draft and propose again. For a new topology, compose from `catalog` and use `base: {kind:"definition", name, definition}`. To replace the topology of an existing draft, use validate and revision-checked update rather than creating a second draft.

For a Fabbrica local candidate, pass the target lock’s `native_operations` array as `target_operations`. Report `missing_target_operation` with the exact required version. If the inventory is unavailable, state that the comparison was skipped. Check the target’s actual admission decision separately: the lock is not a live capability negotiation. Describe `requirements` by activity, including capabilities and execution policy. If requirements are unknown, do not promise absence of external effects. Never present structural validation as proof of execution or remote eligibility.

## 4. Entry points

| Goal | Neutral action | Notes |
| --- | --- | --- |
| See what exists | `catalog`, `templates`, `list_drafts`, `get_draft` | `catalog` lists activity descriptors (agent role, model request, GitHub PR review, native story and Git steps, Telegram) and published metanodes. |
| Deliver one story | `start_delivery {story, key, verify_command?}` | Supply the project test command when verification is unconfigured; the first call installs and publishes "Plan and story delivery". See §5. |
| List runs of a story | `delivery_runs {story}` | Newest first, with `run_id`, `key`, `status`, `bound`, `result`, `reason` (why a blocked run stopped). |
| Review one PR | `pr_review_targets {pull_request}`, then `start_pr_review {pull_request, binding?}` | `pull_request` is the web URL. Needs a GitHub `pull_request` trigger binding for that repository (a disabled binding counts). Several bindings and no `binding`: 409 with the ids. The same head returns the existing run. A bot adds the project `path` and can start only the review that the Owner allowed. |
| Run a published draft | `start` | Use the publication from `get_publication`. |
| Follow a run | `inspect`, `events` | `events` is cursor-ordered. Desktop and SSE also push `workflow-run-changed` as a wake hint. |
| Unblock a run | `answer`, `operator_answer`, `resolve_mutation` | Only for your own run, see §3. |
| Stop a run | `cancel` | Sequence-fenced. A bot can stop only a run that it started itself. |
| Author | `create_draft`, `update_draft` (`expected_revision`), `validate`, `preview`, `publish`, `clone_publication`, `save_operation`, `save_preset` | The backend validates the graph at publication. A human usually edits in the Designer. |

## 5. Story delivery in detail

`start_delivery {story: "<story id>", key: "<your key>", verify_command: ["sh", "-c", "pnpm install --frozen-lockfile && pnpm test"]}`:

1. The run input is a backend snapshot of the story (title, problem, criteria, `file_scope`, plan).
2. Loop `correction`, at most 3 attempts: **implement** → **verify** → **review**. A rejected `{passed, approved}` pair starts the next attempt with the previous findings.
3. Only a completed loop reaches **deliver**, which commits once and ends `delivered`. Otherwise the run ends `blocked` without a commit.
4. Defaults: implementer `ego run --sandbox workspace -`, reviewer `ego run --sandbox ro -` (approves with `APPROVE` on the first line), verification has no default. Supply `verify_command` on first use or for an existing installation without a policy. It runs in a clean checkout and must install its dependencies, as in the example above. Later runs use the pinned command and can omit it. Existing commands and `opt_out` policies are not overwritten. If the root draft has unpublished edits, resolve or publish the named draft in Designer before retrying.
5. Deliver stages only the paths the implementer changed (inside `file_scope` when the story has one). It refuses when a path changed after review or the index has other staged paths.
6. Request id `story-delivery:<story>:<key>`. Call `start_delivery` again with the **same key** after a restart: it rebinds and resumes the run at its recorded position. A new key starts a new run only when no run of the story is active and no run delivered the story as it is now; otherwise the 409 names that run and its key. A changed story, and a run that ended blocked, cancelled, failed or expired, can start again.

## 6. Known limits

- **One delivery at a time per project.** Implement and deliver hold the claim `plan-delivery:workspace:<project>` for the whole run. A second run shows a resource wait. For parallel fixes, keep using one worktree and one managed agent per area.
- **Delivery commits on its own branch.** Each run works in its own checkout on `delivery/<story title>-<run>`, from the project `HEAD` or from the result of the finished dependency. The project folder does not change. It does not merge branches or relabel review documents. Those stay with the orchestrator.
- **Graph runs (`start_graph`, `resume_graph`) and definition file actions** are described in `workflows.md` as MCP `workflow action=run` and `action=definition`. The MCP tool currently exposes only `neutral` (`WORKFLOW_ACTIONS` in `src-tauri/src/mcp_http/mcp_transport_catalogue.rs`). Use desktop IPC or HTTP for them.
- Scheduled definitions live in the separate `automations` tool. Stories, plans and ideas live in the `story` tool.
- **MCP run pages are compact.** `events` and `inspection` through MCP show each embedded publication as `{project,id,revision}`; read its definition once with `get_publication`. An `events` command keeps only the fields that differ from its decision. HTTP, IPC and the stored events keep the full documents.
- **An invalid `input` names every action.** The error lists each `action(required+fields)`; there is no `help` action.

## 7. Example: a review-fix batch

| Step | With workflows today |
| --- | --- |
| One review row that maps to a story | `start_delivery` on that story; follow with `inspect`/`events`; answer its questions. |
| A PR that needs review | `start_pr_review` with the PR URL. |
| Many rows in different areas at the same time | Manual: one worktree and one agent per area, because delivery is serial per project (§6). |
| Merge, validate on master, relabel the row | Manual orchestrator work. |

Before you report "the workflow is not available", run `catalog` and quote its reply.
