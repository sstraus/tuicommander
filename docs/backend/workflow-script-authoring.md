# Workflow script and subflow authoring

Split from [workflows.md](workflows.md). The script protocol itself is in [workflow-script-interface.md](workflow-script-interface.md).

## Register a script source

Use `save_script` on the existing neutral workflow action, not a new tool or route:

- Desktop: `invoke("workflow_neutral_action", { project, action })`.
- HTTP: `POST /workflows/neutral/action?path=<encoded absolute project>` with `action` as the JSON body.
- MCP: tool `workflow` with `{ "action": "neutral", "input": action }`; the live managed session selects the project.

Example `action` for a structured script (the input and output fields are examples):

```json
{
  "action": "save_script",
  "expected_version": 0,
  "script": {
    "id": { "namespace": "user", "name": "transform", "version": 1 },
    "purpose": "Transform text",
    "program": "sh",
    "source": { "type": "file", "path": "scripts/transform.sh" },
    "inputs": { "fields": { "text": { "value_type": "string", "required": true } } },
    "outputs": { "fields": { "answer": { "value_type": "integer", "required": true } } },
    "outcomes": ["done"],
    "policy": {
      "version": 1,
      "timeout_secs": 5,
      "input_bytes": 4096,
      "stdout_bytes": 4096,
      "stderr_bytes": 4096,
      "artifact_limit": 0,
      "resources": [],
      "environment_refs": {},
      "secret_refs": {},
      "mutation": false,
      "retry": "never",
      "reconciliation": { "type": "read_only" },
      "output": { "type": "structured" }
    }
  }
}
```

For pasted source, use `"source": { "type": "text", "text": "..." }` instead.
`config` is an optional object schema (defaults to `{ "fields": {} }`), and
`subject` is optional or null (otherwise `{ "required": boolean, "fields": ObjectSchema }`).
`config.fields.script` is reserved; set the script's default execution policy in
`policy`. `policy.hold_resources_for_run` defaults to false. Schema fields use
`{ "value_type": <type>, "required": boolean, "default"?: <value> }`. The request
cannot specify a handler, execution target, or capability grants.

`source.path` is resolved relative to the owning repository using the existing
repo file resolver, including its owner-symlink behavior. A source must be
nonempty UTF-8, at most 32,768 bytes, and contain no NUL. File content is copied
as read, including whitespace and line endings. Authoring checks the typed
contract but does not execute source, check that the interpreter is installed, or
resolve credentials. Normal publication and execution checks still apply.

The response is `{ "type": "operation", "value": ActivityDescriptor }`. The
returned descriptor has `handler: { "name": "host.script", "version": 1 }`,
`target: { "type": "script", "invocation": { "type": "shell", "version": 1, "program": <program>, "script": <captured text> } }`,
`execution_policies: ["local"]`, and `required_capabilities: []`. Its
`config.fields.script` contains the validated policy as its default. The Designer
can use the returned `value.id` or reload `catalog` to get all saved versions.
The file path is not kept as an execution dependency. To capture changed file
contents, create another version: version 1 requires `expected_version: 0`,
and each update requires `id.version = expected_version + 1`.

IPC rejects with a string; HTTP and MCP return `{ "error": "<message>" }`
for authoring refusals. Invalid source and contract messages begin with
`invalid script authoring:` (HTTP 400); a nonconsecutive version reports
`invalid reusable operation version` (400). On `stale reusable operation version`
(409), reload the catalog before choosing another expected version.

## Test a pinned script with a one-node workflow

There is no `test_script` action. `save_script`, `validate`, `preview`, and
`publish` do not execute the script; even a successful preview is not a test
result. To run a controlled fixture, use the regular workflow actions above
in a disposable project (and an isolated app instance for manual trials):

1. Save a reviewed fixture with explicit input/output schemas, a short
   `policy.timeout_secs`, empty environment and secret references, and no
   model or connector activities. For example, a Python fixture using program
   `python3` (`python` on Windows) can respond to the version-1 stdin request:

   ```python
   import json, sys

   request = json.load(sys.stdin)
   print(json.dumps({"version": 1, "identity": request["identity"],
                     "outcome": "done", "data": {"answer": len(request["inputs"]["text"])},
                     "artifacts": {}}))
   ```

2. Create a draft with `start → activity → end`; use the exact `value.id`
   returned by `save_script` for the activity, with `execution_policy: "local"`.
   For the example, declare workflow input `text: string` and output
   `answer: integer`, bind `text` from `workflow_input`, map the activity's
   `done` outcome to the end, and bind `answer` from `activity_output` of
   activity `0`. Validate the draft separately and publish only the disposable
   workflow. The stored publication refers to the immutable operation version,
   not the editor contents or a file that might have changed since saving.
3. Explicitly start the published revision. This is real execution through the
   same scoped start and dispatch checks as any other workflow. For example
   (use the actual publication ID, revision, and canonical project path):

   ```json
   {"action":"start","request":{
     "publication":{"project":"/absolute/disposable/project","id":"<id>","revision":1},
     "request_id":"<unique fixture run ID>","inputs":{"text":"normal"},"subject":null,
     "limits":{"max_activations":4,"max_concurrency":1,"max_duration_ms":30000}
   }}
   ```

   Use the authenticated owner path or the normal managed MCP session with
   current Operator authority. `start` returns an `inspection`, not proof of
   completion. Read `value.run_id` over MCP or `value.snapshot.run.id` over HTTP,
   then use
   `{"action":"inspect","run_id":"<id>","full":true,"after_sequence":0,"limit":50}`.
   Check `value.snapshot.status.type` and, on completion,
   `value.snapshot.outputs.values` (`answer` is `6` above). A failed result
   carries `value.snapshot.status.diagnostic`; protocol errors and nonzero
   exits are failures. A process timeout can appear as exit `-1`, which is not
   a distinct timeout status. The ordinary run wire does not return raw
   stdout or stderr; structured results must use the declared outputs.

This recipe is not a sandbox or dry run. The adapter uses the bound project
as its working directory, not a filesystem or network boundary. The script
runs with the host user's process permissions. Empty reference lists and
`mutation: false` do not enforce confinement or prevent side effects; the
process timeout does not roll them back. Do not use this recipe for untrusted
scripts or run real user scripts against a shared instance just to test authoring.

## Register a subflow

`save_subflow` accepts `expected_version`, an operation `id` and a `publication: PublicationRef` of the same project. The backend loads that exact publication and builds the reusable operation itself: handler `host.subflow@1`, a `PublicationPin` whose `sha256` is the backend `content_digest` of the stored publication, and the child's inputs, subject, outputs and outcomes. Callers never supply a digest; a foreign project is refused with the publication-project refusal, and the save goes through the same immutable-version and interface checks as `save_operation`. The Designer's **Published workflows** palette uses it for **Add as subflow** and reuses an operation already pinned to the same revision.

`save_child_dispatch` accepts `expected_version`, an operation `id`, an exact `publication: PublicationPin`, and `cohort: {plan, plan_revision, source, stories: [{id, revision}]}`. It creates an immutable reusable operation through the existing save/catalog path, using the registered `host.story.subflow@1` handler. The child interface must require the cohort and workspace and return `receipt` from `native.story.cohort.observe@1`, routing its `completed`/`blocked` outcomes directly. Admission checks the selected project's real story backend, exact plan/source and each existing story revision. The input cohort must equal the saved snapshot; cross-project references cannot widen inherited scope.

Children run as pinned frames in the same run owner, retaining their transitive publications and typed mappings. They do not launch terminals or a second scheduler. The native observation retains its effect identity, ordered cohort and observed stories. It reports completed only when every selected story is Done; otherwise it reports blocked. Lost replies, cancellation, uncertain effects and resource retention use the existing effect ledger and frame joins. No new write is inferred from missing evidence. Ordered cohorts retain order as data; `integration_barrier: not_attested` and individually blocked `integration_obligations` (combined artifact, independent batch review and FIX re-entry) explicitly block any claim of combined-artifact critic, independent batch approval or FIX re-entry parity. Those obligations require their own configured graph and evidence.
