import { createSignal, For, type JSX, Show } from "solid-js";
import { Button } from "../ui/Button";
import { Input } from "../ui/Input";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Select } from "../ui/Select";
import { BindingSourceEditor } from "./BindingSourceEditor";
import { type ObjectSchema, type ValueType, VALUE_TYPES as valueTypes } from "./catalogTypes";
import type { InputBindings } from "./MappingFields";
import type { NeutralDefinition } from "./neutralClient";
import s from "./WorkflowDesigner.module.css";

/** Edit the backend's shallow field schema without inventing nested schema semantics. */
export function WorkflowSchemaEditor(props: {
	title: string;
	/** One line under the title, such as what the fields are for. */
	description?: string;
	schema: ObjectSchema;
	/** `renamed` reports a rename (`to`) or a removal (`to: null`) so dependent mappings can follow. */
	onChange: (schema: ObjectSchema, renamed?: { from: string; to: string | null }) => void;
	/** Extra content under one field's row, such as where a return takes its value from. */
	rowDetail?: (key: string) => JSX.Element;
}) {
	const [name, setName] = createSignal("");
	const [kind, setKind] = createSignal<ValueType>("string");
	const [error, setError] = createSignal("");
	const keys = () => Object.keys(props.schema.fields);
	function add() {
		const key = name().trim();
		if (!key || Object.hasOwn(props.schema.fields, key)) {
			setError("Use a nonempty, unique field name.");
			return;
		}
		props.onChange({
			fields: { ...props.schema.fields, [key]: { value_type: kind(), required: true, default: null } },
		});
		setName("");
		setError("");
	}
	return (
		<section aria-label={props.title} class={s.schemaCard}>
			<header class={s.schemaCardHeader}>
				<h4>{props.title}</h4>
				<span class={s.muted}>
					{props.description ?? `${keys().length} ${keys().length === 1 ? "field" : "fields"}`}
				</span>
			</header>
			<Show when={keys().length > 0}>
				<div class={s.schemaColumns} aria-hidden="true">
					<span>Name</span>
					<span>Type</span>
					<span>Presence</span>
				</div>
			</Show>
			<For each={keys()}>
				{(key) => {
					const field = () => props.schema.fields[key];
					return (
						<div class={s.schemaRow}>
							<div class={s.schemaFields}>
								<FieldName
									title={props.title}
									name={key}
									taken={(next) => Object.hasOwn(props.schema.fields, next)}
									onRename={(next) => {
										// Rebuild in order so the renamed field keeps its position.
										const fields = Object.fromEntries(
											Object.entries(props.schema.fields).map(([name, value]) => [name === key ? next : name, value]),
										);
										props.onChange({ fields }, { from: key, to: next });
									}}
								/>
								<Select
									aria-label={`${props.title} ${key} type`}
									value={field()?.value_type}
									onChange={(event) =>
										props.onChange({
											fields: {
												...props.schema.fields,
												[key]: { ...field(), value_type: event.currentTarget.value as ValueType },
											},
										})
									}
								>
									<For each={valueTypes}>{(type) => <option value={type}>{type}</option>}</For>
								</Select>
								<Select
									aria-label={`${props.title} ${key} presence`}
									value={field()?.required ? "required" : "optional"}
									onChange={(event) =>
										props.onChange({
											fields: {
												...props.schema.fields,
												[key]: { ...field(), required: event.currentTarget.value === "required" },
											},
										})
									}
								>
									<option value="required">Required</option>
									<option value="optional">Optional</option>
								</Select>
								<Button
									variant="ghost"
									shape="icon"
									aria-label={`Remove ${props.title.toLowerCase()} field ${key}`}
									title="Remove field"
									onClick={() => {
										const { [key]: _removed, ...fields } = props.schema.fields;
										props.onChange({ fields }, { from: key, to: null });
									}}
								>
									<svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor" aria-hidden="true">
										<path d="M6 1.5h4l.5 1H14V4H2V2.5h3.5zM3.5 5h9l-.7 9.5H4.2z" />
									</svg>
								</Button>
							</div>
							<Show when={field() && field().default !== null}>
								<small class={s.muted}>
									Default: {JSON.stringify(field()?.default ?? null)} · retained; edit in Advanced definition.
								</small>
							</Show>
							{props.rowDetail?.(key)}
						</div>
					);
				}}
			</For>
			<div class={s.schemaAdd}>
				<Input
					aria-label={`${props.title} new field name`}
					placeholder="New field name"
					value={name()}
					onInput={(event) => setName(event.currentTarget.value)}
					onKeyDown={(event) => {
						if (event.key === "Enter") add();
					}}
				/>
				<Select
					aria-label={`${props.title} new field type`}
					value={kind()}
					onChange={(event) => setKind(event.currentTarget.value as ValueType)}
				>
					<For each={valueTypes}>{(type) => <option value={type}>{type}</option>}</For>
				</Select>
				<Button aria-label={`Add ${props.title.toLowerCase()} field`} onClick={add}>
					Add
				</Button>
			</div>
			<Show when={error()}>
				<p role="alert" class={s.schemaError}>
					{error()}
				</p>
			</Show>
		</section>
	);
}

/** Rename commits on blur or Enter, so a half-typed name never moves mappings. */
function FieldName(props: {
	title: string;
	name: string;
	taken: (name: string) => boolean;
	onRename: (name: string) => void;
}) {
	const [error, setError] = createSignal("");
	const commit = (input: HTMLInputElement) => {
		const next = input.value.trim();
		if (next === props.name) return setError("");
		if (!next || props.taken(next)) {
			setError("Use a nonempty, unique field name.");
			input.value = props.name;
			return;
		}
		setError("");
		props.onRename(next);
	};
	return (
		<div class={s.schemaName}>
			<Input
				aria-label={`${props.title} field ${props.name} name`}
				value={props.name}
				onBlur={(event) => commit(event.currentTarget)}
				onKeyDown={(event) => {
					if (event.key === "Enter") commit(event.currentTarget);
				}}
			/>
			<Show when={error()}>
				<span role="alert">{error()}</span>
			</Show>
		</div>
	);
}

/** Follow a return field rename or removal in the return mappings. */
function renameBinding(bindings: InputBindings, change?: { from: string; to: string | null }): InputBindings {
	if (!change || !Object.hasOwn(bindings, change.from)) return bindings;
	const { [change.from]: moved, ...rest } = bindings;
	return change.to === null ? rest : { ...rest, [change.to]: moved };
}

type SubjectMode = "none" | "optional" | "required";

const SUBJECT_MODES = [
	{ id: "none", label: "None" },
	{ id: "optional", label: "Optional" },
	{ id: "required", label: "Required" },
] as const;

export function WorkflowInterface(props: {
	definition: NeutralDefinition;
	onChange: (definition: NeutralDefinition) => void;
}) {
	const subjectMode = (): SubjectMode =>
		props.definition.subject ? (props.definition.subject.required ? "required" : "optional") : "none";
	return (
		<section class={s.interfaceEditor} aria-label="Workflow interface">
			<p class={s.muted}>
				The typed interface that other workflows, triggers and Start run see. Validate checks every mapping before
				publication.
			</p>
			<WorkflowSchemaEditor
				title="Inputs"
				schema={props.definition.inputs}
				onChange={(inputs) => props.onChange({ ...props.definition, inputs })}
			/>
			<WorkflowSchemaEditor
				title="Returns"
				description="Each return reads one value from the workflow"
				schema={props.definition.outputs}
				onChange={(outputs, change) =>
					props.onChange({
						...props.definition,
						outputs,
						output_bindings: renameBinding(props.definition.output_bindings, change),
					})
				}
				rowDetail={(key) => (
					<Show when={props.definition.outputs.fields[key]}>
						{(schema) => (
							<div class={s.schemaValueFrom}>
								<span class={s.muted}>Value from</span>
								<BindingSourceEditor
									name={key}
									schema={schema()}
									source={props.definition.output_bindings[key]}
									onChange={(source) => {
										const { [key]: _removed, ...rest } = props.definition.output_bindings;
										props.onChange({
											...props.definition,
											output_bindings: source ? { ...rest, [key]: source } : rest,
										});
									}}
								/>
							</div>
						)}
					</Show>
				)}
			/>
			<p class={s.schemaHint}>
				A mapping names a value, not a guarantee that its producer runs on every path. Preview the paths you expect
				before publishing.
			</p>
			<section aria-label="Subject" class={s.schemaCard}>
				<header class={s.schemaCardHeader}>
					<h4>Subject</h4>
					<span class={s.muted}>The resource a run is about, such as a pull request</span>
					<SegmentedControl
						aria-label="Subject requirement"
						options={SUBJECT_MODES}
						value={subjectMode()}
						onChange={(mode) =>
							props.onChange({
								...props.definition,
								subject:
									mode === "none"
										? null
										: { required: mode === "required", fields: props.definition.subject?.fields ?? { fields: {} } },
							})
						}
					/>
				</header>
				<Show
					when={props.definition.subject}
					fallback={
						<p class={s.schemaEmpty}>
							This workflow takes no subject. Choose Optional or Required to declare its fields.
						</p>
					}
				>
					{(subject) => (
						<WorkflowSchemaEditor
							title="Subject fields"
							schema={subject().fields}
							onChange={(fields) => props.onChange({ ...props.definition, subject: { ...subject(), fields } })}
						/>
					)}
				</Show>
			</section>
		</section>
	);
}
