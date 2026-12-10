import { createSignal, createUniqueId, onMount, Show } from "solid-js";
import { hasErrorCode } from "../../utils/errorCode";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import { Textarea } from "../ui/Textarea";
import type { ActivityDescriptor, ObjectSchema } from "./catalogTypes";
import { plainMessage, type ScriptRegistration } from "./neutralClient";
import type { useNeutralDraft } from "./useNeutralDraft";
import s from "./WorkflowDesigner.module.css";
import { WorkflowSchemaEditor } from "./WorkflowInterface";

const namespace = "user";
const policy: ScriptRegistration["policy"] = {
	version: 1,
	timeout_secs: 5,
	input_bytes: 4096,
	stdout_bytes: 4096,
	stderr_bytes: 4096,
	artifact_limit: 0,
	resources: [],
	environment_refs: {},
	secret_refs: {},
	mutation: false,
	retry: "never",
	reconciliation: { type: "read_only" },
	output: { type: "structured" },
};

export function ScriptRegistrationForm(props: {
	state: ReturnType<typeof useNeutralDraft>;
	onCancel: () => void;
	onSaved: (activity: ActivityDescriptor) => void;
}) {
	const [name, setName] = createSignal("");
	const [purpose, setPurpose] = createSignal("");
	const [program, setProgram] = createSignal("sh");
	const [sourceType, setSourceType] = createSignal<"text" | "file">("text");
	const [text, setText] = createSignal("");
	const [path, setPath] = createSignal("");
	const [inputs, setInputs] = createSignal<ObjectSchema>({ fields: {} });
	const [outputs, setOutputs] = createSignal<ObjectSchema>({ fields: {} });
	const [outcomes, setOutcomes] = createSignal("done");
	const [error, setError] = createSignal("");
	const [mustReload, setMustReload] = createSignal(false);
	const reloadNeeded = () => mustReload() || !!props.state.catalogError();
	const currentVersion = () =>
		props.state.catalog().activities.reduce((latest, { id }) => {
			return id.namespace === namespace && id.name === name().trim() ? Math.max(latest, id.version) : latest;
		}, 0);
	const outcomeHelp = createUniqueId();
	let nameInput: HTMLInputElement | undefined;
	onMount(() => nameInput?.focus());

	function save() {
		if (reloadNeeded()) return;
		const scriptName = name().trim();
		const selectedSource: ScriptRegistration["source"] =
			sourceType() === "file" ? { type: "file", path: path() } : { type: "text", text: text() };
		const declared = outcomes()
			.split(",")
			.map((item) => item.trim())
			.filter(Boolean);
		if (!/^[a-zA-Z0-9._-]+$/.test(scriptName)) {
			setError("Enter a script name using letters A–Z, digits, dots, underscores or hyphens.");
			return;
		}
		if (!purpose().trim() || !program().trim() || !declared.length) {
			setError("Enter a purpose, an interpreter and at least one outcome name.");
			return;
		}
		if (new Set(declared).size !== declared.length) {
			setError("Give each outcome a unique name.");
			return;
		}
		if (selectedSource.type === "text" ? !selectedSource.text : !selectedSource.path.trim()) {
			setError(
				selectedSource.type === "text" ? "Paste the script source." : "Enter the path to a file in this project.",
			);
			return;
		}
		const expectedVersion = currentVersion();
		void props.state.perform(async () => {
			setError("");
			let saved: ActivityDescriptor;
			try {
				saved = await props.state.call(
					{
						action: "save_script",
						expected_version: expectedVersion,
						script: {
							id: { namespace, name: scriptName, version: expectedVersion + 1 },
							purpose: purpose().trim(),
							program: program().trim(),
							source: selectedSource,
							inputs: inputs(),
							outputs: outputs(),
							outcomes: declared,
							policy,
						},
					},
					"operation",
				);
			} catch (cause) {
				const message = plainMessage(cause);
				const stale = hasErrorCode(cause, "conflict");
				setMustReload(stale);
				setError(stale ? `${message}. Reload the catalog, review the new version, then save again.` : message);
				return;
			}
			// A refresh failure must not present the already-persisted save as a refusal.
			try {
				await props.state.refresh();
			} finally {
				props.onSaved(saved);
			}
		});
	}

	function reload() {
		void props.state.perform(async () => {
			try {
				await props.state.refresh();
			} finally {
				if (!props.state.catalogError()) {
					setMustReload(false);
					setError("");
				}
			}
		});
	}

	return (
		<section class={s.interfaceEditor} aria-label="Register script activity">
			<header>
				<h3>Register script activity</h3>
				<p>
					Save a reusable step to this project’s catalog. Registration checks the contract; it does not run the script
					or verify the interpreter is installed.
				</p>
			</header>
			<fieldset disabled={props.state.busy()} class={s.scriptFields}>
				<div class={s.scriptMetadata}>
					<label>
						Script name
						<Input ref={nameInput} value={name()} onInput={(event) => setName(event.currentTarget.value)} />
					</label>
					<label>
						Purpose
						<Input value={purpose()} onInput={(event) => setPurpose(event.currentTarget.value)} />
					</label>
					<label>
						Interpreter
						<Input
							value={program()}
							placeholder="sh or python3"
							onInput={(event) => setProgram(event.currentTarget.value)}
						/>
					</label>
					<label>
						Source type
						<Select
							value={sourceType()}
							onChange={(event) => setSourceType(event.currentTarget.value === "file" ? "file" : "text")}
						>
							<option value="text">Paste script</option>
							<option value="file">Project file</option>
						</Select>
					</label>
				</div>
				<Show
					when={sourceType() === "file"}
					fallback={
						<label>
							Script source
							<Textarea
								rows={6}
								spellcheck={false}
								value={text()}
								onInput={(event) => setText(event.currentTarget.value)}
							/>
						</label>
					}
				>
					<label>
						Project-relative path
						<Input
							placeholder="scripts/transform.sh"
							value={path()}
							onInput={(event) => setPath(event.currentTarget.value)}
						/>
					</label>
				</Show>
				<p class={s.schemaHint}>
					Saving captures the current UTF-8 source (up to 32 KiB) in an immutable version. A project file is copied at
					save time, not read at run time. To capture edits, save a new version with the same name.
				</p>
				<WorkflowSchemaEditor
					title="Script inputs"
					description="Values the workflow passes to the script"
					schema={inputs()}
					onChange={setInputs}
				/>
				<WorkflowSchemaEditor
					title="Script outputs"
					description="Values the script returns to the workflow"
					schema={outputs()}
					onChange={setOutputs}
				/>
				<div>
					<label>
						Outcomes
						<Input
							aria-describedby={outcomeHelp}
							value={outcomes()}
							placeholder="done, skipped"
							onInput={(event) => setOutcomes(event.currentTarget.value)}
						/>
					</label>
					<small class={s.muted} id={outcomeHelp}>
						Comma-separated route names the script can return.
					</small>
				</div>
				<p class={s.schemaHint}>
					The script receives a JSON request on stdin. On stdout, return a JSON object with version 1, the request’s
					identity, one named outcome, the output values in data, and an empty artifacts object. Use stderr for logs.
					This preset uses a 5-second timeout and does not configure secrets, retries, or resource mutations.
				</p>
				<Show when={error()}>
					<p class={s.error} role="alert">
						{error()}
					</p>
				</Show>
				<Show when={!reloadNeeded()}>
					<p class={s.muted}>
						Save version {currentVersion() + 1}
						{currentVersion() > 0 ? `; existing steps stay on their pinned version.` : " as a new project activity."}
					</p>
				</Show>
				<div class={s.actions}>
					<Button onClick={props.onCancel}>Cancel</Button>
					<Show when={reloadNeeded()}>
						<Button onClick={reload}>Reload catalog</Button>
					</Show>
					<Button variant="primary" disabled={reloadNeeded()} onClick={save}>
						Save script activity
					</Button>
				</div>
			</fieldset>
		</section>
	);
}
