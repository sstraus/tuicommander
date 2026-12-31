# Create a workflow from a GitHub issue snapshot

Use `github-issue-to-plan` to turn a **supplied** issue snapshot into an implementation and verification plan. The template does not fetch, verify, comment on, or change the GitHub issue. Its source URL is provenance, not authorization to contact GitHub. The selected model processes the issue text: use synthetic or approved data, never credentials or a private issue you are not allowed to disclose to that model.

## Find the template and set the model

Open a live, managed TUIC session in the registered Git project where the workflow will run. In a lazy MCP client, use `search_tools` with `{"query":"select:workflow"}` and use its `top_schema`, or request `get_tool_schema` with `{"tool_name":"workflow"}`. A bound project with an installed neutral catalog does not need an existing workflow. If the tool is missing, check that the session is bound to the intended registered project and the installation has the neutral catalog; reconnect if your client caches its tool list. The Workflow Designer's templates are the desktop entry point. A disabled or denied tool is not a reason to try a different transport.

The same guide is built into `workflow` with `{"action":"help"}`, under `creationGuide`. For the native template call, the arguments are `{"action":"neutral","input":{"action":"templates"}}`. In a lazy client, pass the same object as `arguments` to `call_tool` with `tool_name: "workflow"`. Below, each workflow step shows only `input`, to put under that same envelope. Successful neutral replies are `{ "type": "…", "value": … }`; the fields described below are inside `value`.

1. `templates`: select the entry whose `key` is `github-issue-to-plan`. Keep its `name`, `editor`, and complete `definition`.
2. In the returned definition, edit `instances[0].config.request`: set `profile` to the installation's configured isolated ego profile, `model` to the exact model ID exposed by that profile, and `effort` to an exact supported reasoning effort ID. The template's empty fields are not defaults. Check the intended profile's model catalogue in your local ego client; do not guess or change host settings without the owner's consent. Missing, mismatched or unavailable model settings fail rather than silently switching models. A successful validation or preview does not prove the live model can run.

## Draft, validate, preview, publish

The snippets below use symbolic values such as `definition` and `id`; substitute the returned JSON objects, strings and integers, not literal placeholder names.

| Step | `input` fields besides `action` |
| --- | --- |
| `create_draft` | `name`, `editor`, `definition` from the configured template. Retain the returned `id`, `project`, and draft `revision`. |
| `get_draft` | `id`. Re-read before changing a stale draft. |
| `update_draft` | `id`, `expected_revision` (current draft `revision`), `name`, `editor`, `definition`. Use the newly returned revision. |
| `validate` | `definition` from the saved draft. Stop if `value.valid` is false; use `diagnostics` to repair the draft. |
| `preview` | `definition`, `inputs`, `subject` (see below). Check `value.validation` and resolved inputs. Preview does not run the assessment or open a wait. |
| `publish` | `id`, `expected_revision` (current draft `revision`). Save the returned publication's `project`, `id`, and `revision`; the publication revision is not the draft revision. |

For preview and start, supply:

- `inputs.issue_text`: title, body and any acceptance criteria, as a single string.
- `inputs.source_url`: the issue's HTTPS URL without credentials or secrets.
- `inputs.artifact`: `{ "commit": "…", "tree": "…" }`. From the **owning project checkout**, use `git rev-parse HEAD` for `commit` and `git write-tree` for `tree`. `git write-tree` records the current index as a Git tree object; it does not stage files or make a commit. `HEAD^{tree}` can be wrong when the index differs from HEAD. Do not stage, reset or commit just to satisfy this check.
- `subject`: `{ "workspace": { "reference": "workspace", "id": "…" } }`. Use the exact `project` returned by `create_draft` or `get_draft` as the workspace ID, not a display name or arbitrary worktree path.

## Start, inspect, answer, and receive mail

Wrap the published revision, runtime input and subject in `request`:

```json
{
  "action": "start",
  "request": {
    "publication": {"project":"<project>","id":"<publication-id>","revision":1},
    "request_id": "issue-42-attempt-1",
    "inputs": {
      "issue_text": "Export reports as CSV. Acceptance: the first row contains headers.",
      "source_url": "https://github.com/example/example/issues/42",
      "artifact": {"commit":"<HEAD hash>","tree":"<index tree hash>"}
    },
    "subject": {"workspace":{"reference":"workspace","id":"<project>"}},
    "limits": {"max_activations":20,"max_concurrency":1,"max_duration_ms":120000}
  }
}
```

Use the actual publication revision in place of `1`. The initiating agent must already have the host-authorized Operator capability for model execution; if it does not, stop and report the refusal rather than granting a capability or switching transports. Recheck the Git hashes just before start. Retry the **identical request** with the same `request_id` if its result was lost; use a fresh ID for a deliberately new run. Do not reuse an ID for changed inputs. Save `value.run_id` (`value.snapshot.run.id` over HTTP).

- Inspect with `{"action":"inspect","run_id":"<run-id>"}` and look at `value.status`. The default MCP reply clips large outputs; on completion add `"full":true` and read the plan in `value.snapshot.outputs.values`. HTTP always returns the full shape. A sufficient issue can return `planned` without waiting. `planned_with_clarification` includes the provisional plan and the operator's explicit requirement. A blocked or declined case is not a plan. For an invalid, unavailable, stale, or expired run, inspect the reported state and fix the cause before any deliberate new run; do not invent output or bypass fences.
- If `value.approvals` (`value.progress.approvals` in a full or HTTP reply) has a question, ask the **human owner**. A managed MCP workflow call runs as an agent and cannot grant consent for this operator wait. To submit an actual clarification, use the authorized owner workflow action (local or owner-authenticated `POST /workflows/neutral/action?path=<URL-encoded project>`, with the action itself as the JSON body). From a fresh full or HTTP inspect, use this exact body shape:

  ```text
  {"action":"operator_answer","run_id":<snapshot.run.id>,"command_id":<new unique string>,
   "expected_sequence":<snapshot.sequence>,"key":<approval.key>,"revision":<approval.question.revision>,
   "answer":{"request":<approval.operator_request>,"accept":true,"reason":<human's clarification>}}
  ```

  Echo the entire request and key unchanged; `reason` is the actual nonblank clarification (up to 2,000 UTF-8 bytes), not just “approved.” A human can decline with `accept: false` and a nonblank reason. The separate boolean `answer` action cannot answer this wait. On a stale sequence, re-inspect and have the owner review the current pending question; if it expired, the Git artifact changed, or authority is missing, stop rather than forcing the old answer.
- The initiating managed PTY session can receive durable clarification and terminal mail. With the `agent` tool, an ordinary managed session uses `{"action":"subscribe","subscription_id":"workflow","filter":"workflow"}`. A registered orchestrator uses the same call with `filter: "actionable"`; a workflow-only subscriber cannot read general mail. On a wake, read `{"action":"inbox","subscription_id":"workflow"}` and then acknowledge the returned `cursor` with `{"action":"ack","subscription_id":"workflow","cursor":42}` (replace `42` with the batch's cursor after processing it). Read further batches if `has_more`; if `missed_count` is nonzero, recover run state through `inspect`. Mail is a pointer to run state, not permission to answer. Use the filter and subscription ID shown in your tool schema or wake; if mail is unavailable, inspect the known run rather than trying another session's inbox.
