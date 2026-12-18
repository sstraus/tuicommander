# Ledger problem solver

The built-in template solves one small Python stdin/stdout problem
through a file ledger. It does not fan out workers or create branches. It uses
the existing neutral workflow engine and its captured script-operation protocol.

## Setup

Install the shipped `project.ledger.step` script operation through the existing
Save script action. The script text is captured in the operation revision, not
read from a mutable path during a run. Configure the exact local ego executable,
profile and effort before publication. Select the exact configured model for the live check. Model selection is supplied explicitly to a
fresh call, with no fallback.

No new capability or standing grant is installed. The existing native script
authority boundary, exact effect identity and resource/reconciliation policy
apply. Native checks execute the generated Python solution as the current OS
user; this is not a Python sandbox. Do not use the template for untrusted code
when that access is inappropriate.

## Inputs and outputs

| Input | Meaning |
| --- | --- |
| problem | The complete stdin/stdout problem text |
| samples | A nonempty array of `{stdin, stdout}` public sample pairs |
| model | The exact provider/model name used by every role |
| max_rounds | Maximum manager/worker rounds; default 10 |

Outputs are the full solution text, the native sample `passed` boolean, and
`rounds_used`. Finalization does not increment the round count. A successful
workflow terminal event is not itself proof that the samples passed: inspect the
returned boolean and retained check receipt.

## Roles and routing

1. Plan writes the strategy and a curated task list.
2. Ideate makes one fresh call to list distinct approaches without code.
3. Manage reads the ledger, curates the tasks and chooses exactly one next task,
   or asks to close. A native sample failure overrides a model done claim.
4. A fresh worker sees only the current workspace-file context, writes the full
   solution and rewrites the notes. It does not inherit a chat transcript.
5. The native sample check runs the solution against every public sample.
6. Stop when done agrees with a current passing receipt, the same normalized task
   is requested again, or the requested/hard round bound is reached.
7. If the manager did not close, finalize once and check that final solution.
8. Collect the result and reach exactly one Finish node.

The graph owns the loop and stop routes. The helper performs one stage per
activity; it is not a second orchestration scheduler. Each role invocation is a
fresh, tool-free, single-turn model call. Native checks, file writes and transport
errors remain recorded activity effects.

## Ledger and retention

A run-specific directory in the assigned workspace contains `task.md`, `plan.md`,
`tasks.json`, `notes.md`, `solution.py`, the native check receipt, run state and a
role transcript. Failed model calls retain `model-error.json` with the bounded
CLI exit/output diagnostic. Worker notes are replaced rather than appended without bound.
The current native check receipt must identify the exact solution bytes it
checked; modifying the solution invalidates it.

Do not remove active-run evidence. After the run is terminal and its result is
saved, remove that run directory explicitly if it is no longer needed. The
helper must not keep an unbounded global history or change the project's tracked
files outside its run directory.

## Recovery and limitations

The existing neutral effect ledger retains dispatch, approval and process-stop
state. A mutating script with an uncertain result uses its declared manual
reconciliation procedure; do not silently replay a model call or solution write.
No claim of transactional Python side effects is made.

The known native worktree check-policy defect (3474) and factory failure issue
(049) are not worked around by substituting a hidden execution path. Record an
exact refusal and report it when either prevents the isolated run.

## Install and publish

1. Copy `scripts/workflows/ledger_step.py` and
   `scripts/workflows/ledger-step.operation.json` into the project with the same
   relative paths. Send the JSON object to that project's neutral workflow API
   (`POST /workflows/neutral/action?path=<project>`, body is the action object). The
   `save_script` action captures the Python source. It does not execute it.
2. Open **Ledger problem solver** from the Designer's template picker.
3. Set the operation configuration on every activity before publication:
   `ego_program` is the installed executable (an absolute path is recommended),
   `profile` is an optional configured profile, and `effort` defaults to `medium`.
   Select an effort supported by the exact model; unsupported efforts fail before
   a model generation.
   Keep the exact model in the workflow input; do not use a model fallback.
4. Validate, save and publish the draft through the existing Designer. Supply a
   workspace reference and Operator authority through the normal start flow.
   Existing host authority and effect preparation checks apply. If the host
   requests an exact approval, answer it through the existing approval UI.
   The script holds the conservative `ledger-workspace` resource for the run.

`max_rounds` accepts integers 1 through 10. Samples accept 1 through 16 pairs;
text fields and program output are bounded to 64 KiB. Each sample has a two-second
wall-clock limit; overflow, timeout or a nonzero exit is a failure. Comparison
ignores leading and trailing whitespace, but preserves internal whitespace.
The operation has a 240-second host limit, and each fresh model call has a
180-second model limit. A host timeout is not a sample verdict.

The ledger is `.tuic-ledger/<sha256(run id)>` in the assigned workspace. It also
contains `samples.json`, `options.json` and invocation-local model session and
artifact stores. Add `.tuic-ledger/` to the project's local ignore file if needed.
After a terminal run, save its outputs and remove the entire run directory
explicitly. Do not retain closed or abandoned run directories indefinitely.
No helper process deletes active evidence.
