import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { randomUuid } from "../../utils/randomId";
import { Button } from "../ui/Button";
import type { ActivityDescriptor, JsonValue } from "./catalogTypes";
import { blankDefinition, type NeutralDefinition, neutralClient, plainMessage } from "./neutralClient";
import type { Inspection } from "./neutralInspectionTypes";
import { SchemaFields } from "./SchemaFields";
import s from "./WorkflowDesigner.module.css";

/** The standard start → pinned local activity → end recipe; one end per declared outcome. */
function testDefinition(script: ActivityDescriptor): NeutralDefinition {
	const ends = script.outcomes.map((outcome, i) => ({ id: `end-${i}`, outcome }));
	return {
		...blankDefinition(),
		control: {
			nodes: {
				start: { type: "start" },
				work: { type: "activity", activity: 0 },
				...Object.fromEntries(ends.map(({ id, outcome }) => [id, { type: "end", outcome }])),
			},
			edges: { start: { next: "work" }, work: Object.fromEntries(ends.map(({ id, outcome }) => [outcome, id])) },
		},
		inputs: script.inputs,
		outputs: script.outputs,
		outcomes: script.outcomes,
		instances: [{ descriptor: script.id, config: {}, execution_policy: "local" }],
		input_bindings: {
			0: Object.fromEntries(
				Object.keys(script.inputs.fields).map((field) => [field, { source: "workflow_input", field }]),
			),
		},
		output_bindings: Object.fromEntries(
			Object.keys(script.outputs.fields).map((field) => [field, { source: "activity_output", activity: 0, field }]),
		),
	};
}

function record(value: JsonValue | undefined): Record<string, JsonValue> | undefined {
	return value && typeof value === "object" && !Array.isArray(value) ? value : undefined;
}

export function ScriptTest(props: { project: string; script: ActivityDescriptor; onClose: () => void }) {
	const project = props.project;
	const script = props.script;
	const call = neutralClient(() => project);
	const label = `${script.id.namespace}/${script.id.name} · v${script.id.version}`;
	const compatible =
		script.execution_policies.includes("local") &&
		!script.subject?.required &&
		!Object.values(script.config.fields).some((field) => field.required && field.default === null);
	const [inputs, setInputs] = createSignal<Record<string, JsonValue>>({});
	const [inputErrors, setInputErrors] = createSignal<Record<string, string>>({});
	const [preparing, setPreparing] = createSignal(false);
	const [reading, setReading] = createSignal(false);
	const [runId, setRunId] = createSignal("");
	const [inspection, setInspection] = createSignal<Inspection>();
	const [error, setError] = createSignal("");
	const status = () => record(inspection()?.snapshot.status);
	const statusType = () => status()?.type;
	const pending = () => statusType() === "running";
	const outputs = () => record(record(inspection()?.snapshot.outputs)?.values);
	let heading: HTMLHeadingElement | undefined;
	let disposed = false;
	let deadline = 0;
	let poll: ReturnType<typeof setTimeout> | undefined;
	onMount(() => heading?.focus());
	onCleanup(() => {
		disposed = true;
		clearTimeout(poll);
	});

	function scheduleInspect() {
		if (disposed || !pending()) return;
		if (Date.now() >= deadline) {
			setError("Result not verified: still pending. Refresh the result or check Preview & runs.");
			return;
		}
		poll = setTimeout(() => void inspect(), 300);
	}

	function accept(result: Inspection, id: string) {
		if (record(result.snapshot.run)?.id !== id) throw new Error("Inspection did not identify the requested run.");
		const status = record(result.snapshot.status);
		if (
			status?.type === "completed" &&
			(typeof status.outcome !== "string" || !record(record(result.snapshot.outputs)?.values))
		)
			throw new Error("Completed inspection did not include its outcome and structured outputs.");
		if (!status || !["running", "completed", "failed", "cancelled", "expired", "limited"].includes(String(status.type)))
			throw new Error("Inspection did not report a recognized run status.");
		setInspection(result);
		scheduleInspect();
	}

	async function inspect() {
		if (disposed || reading() || !runId()) return;
		clearTimeout(poll);
		setReading(true);
		setError("");
		try {
			const result = await call({ action: "inspect", run_id: runId(), after_sequence: 0, limit: 1 }, "inspection");
			if (!disposed) accept(result, runId());
		} catch (cause) {
			if (!disposed) setError(`Result not verified: ${plainMessage(cause)}`);
		} finally {
			if (!disposed) setReading(false);
		}
	}

	async function start() {
		if (disposed || !compatible || preparing() || reading() || pending() || (runId() && !statusType())) return;
		setError("");
		const invalid = Object.values(inputErrors()).filter(Boolean);
		if (invalid.length) {
			setError("Correct the invalid sample values before running the test.");
			return;
		}
		const sample = inputs();
		const missing = Object.entries(script.inputs.fields).find(
			([name, field]) => field.required && field.default === null && !Object.hasOwn(sample, name),
		);
		if (missing) {
			setError(`Enter a sample value for ${missing[0]}.`);
			return;
		}
		setPreparing(true);
		setRunId("");
		setInspection(undefined);
		const definition = testDefinition(script);
		let stage = "Validate the script test";
		try {
			const validation = await call({ action: "validate", definition }, "validation");
			if (disposed) return;
			if (!validation.valid) {
				throw new Error(
					validation.diagnostics.map(({ path, message }) => `${path}: ${message}`).join("; ") ||
						"Invalid test workflow.",
				);
			}
			stage = "Create the script test draft";
			const draft = await call(
				{
					action: "create_draft",
					name: `Script test · ${script.id.name.slice(0, 128)} · v${script.id.version}`,
					definition,
				},
				"draft",
			);
			if (disposed) return;
			stage = "Publish the script test revision";
			const publication = await call(
				{ action: "publish", id: draft.id, expected_revision: draft.revision },
				"publication",
			);
			if (disposed) return;
			if (
				publication.id !== draft.id ||
				publication.revision !== draft.revision ||
				publication.project !== draft.project
			) {
				throw new Error("Publication did not match the test draft and revision.");
			}
			stage = "Start the script test (check Preview & runs before trying again if the result is uncertain)";
			const result = await call(
				{
					action: "start",
					request: {
						publication: { project: publication.project, id: publication.id, revision: publication.revision },
						request_id: randomUuid(),
						inputs: sample,
						subject: null,
						limits: { max_activations: 4, max_concurrency: 1, max_duration_ms: 30_000 },
					},
				},
				"inspection",
			);
			if (disposed) return;
			const id = record(result.snapshot.run)?.id;
			if (typeof id !== "string" || !id) throw new Error("Start did not return a run ID.");
			setRunId(id);
			stage = "Result not verified";
			deadline = Date.now() + 35_000;
			accept(result, id);
		} catch (cause) {
			if (!disposed) setError(`${stage}: ${plainMessage(cause)}`);
		} finally {
			if (!disposed) setPreparing(false);
		}
	}

	const active = () => preparing() || reading() || pending() || (!!runId() && !statusType());
	return (
		<section class={s.interfaceEditor} aria-label="Test script">
			<h3 tabIndex={-1} ref={heading}>
				Test script · {label}
			</h3>
			<p>
				<strong>Real execution in {project}.</strong> This is not a dry run or sandbox. Only test code you trust: it
				runs with the host user’s permissions and can change files or contact other systems. Use non-sensitive sample
				values.
			</p>
			<p class={s.schemaHint}>
				Run script test creates and publishes a separate one-step workflow in this project, then starts the pinned
				version above. The test workflow and run remain in this project; the open draft is not changed.
			</p>
			<Show
				when={compatible}
				fallback={
					<p role="alert">
						This script needs additional configuration or a subject. Add it to a workflow and configure it there to run
						it.
					</p>
				}
			>
				<fieldset class={s.scriptFields} disabled={active()}>
					<legend>Sample inputs</legend>
					<Show when={Object.keys(script.inputs.fields).length} fallback={<p>This script does not take inputs.</p>}>
						<SchemaFields
							schema={script.inputs}
							multilineStrings
							values={inputs()}
							onChange={setInputs}
							onFieldError={(name, message) => setInputErrors((old) => ({ ...old, [name]: message }))}
						/>
					</Show>
					<Button variant="primary" onClick={() => void start()}>
						Run script test
					</Button>
				</fieldset>
			</Show>
			<Show when={preparing()}>
				<p role="status">Preparing the script test…</p>
			</Show>
			<Show when={pending()}>
				<p role="status">
					Script test pending{inspection()?.progress?.waiting_on_approval ? " · waiting for approval" : ""}.
				</p>
			</Show>
			<Show when={statusType() === "completed"}>
				<p role="status">Script test passed · Outcome: {String(status()?.outcome)}</p>
				<Show when={Object.entries(outputs() ?? {}).length} fallback={<p>No structured outputs returned.</p>}>
					<dl class={s.runSummary} aria-label="Script test outputs">
						<For each={Object.entries(outputs() ?? {})}>
							{([name, value]) => (
								<>
									<dt>Return {name}</dt>
									<dd>{JSON.stringify(value)}</dd>
								</>
							)}
						</For>
					</dl>
				</Show>
			</Show>
			<Show when={statusType() === "failed"}>
				<p class={s.error} role="alert">
					Script test failed: {String(status()?.diagnostic ?? "No diagnostic returned.")}
				</p>
			</Show>
			<Show when={["limited", "cancelled", "expired"].includes(String(statusType()))}>
				<p class={s.error} role="alert">
					Script test did not pass: {String(statusType())}
					{status()?.reason ? ` · ${String(status()?.reason)}` : ""}.
				</p>
			</Show>
			<Show when={error()}>
				<p class={s.error} role="alert">
					{error()}
				</p>
			</Show>
			<Show when={runId()}>
				<p class={s.muted}>Run {runId()} · also retained in Preview &amp; runs → All in project.</p>
			</Show>
			<div class={s.actions}>
				<Button disabled={preparing()} onClick={props.onClose}>
					{runId() && (pending() || !statusType()) ? "Close test view (does not stop run)" : "Back to design"}
				</Button>
				<Show when={runId() && (pending() || !statusType())}>
					<Button disabled={preparing() || reading()} onClick={() => void inspect()}>
						Refresh test result
					</Button>
				</Show>
			</div>
		</section>
	);
}
