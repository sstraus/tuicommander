import { createMemo, For, Show } from "solid-js";
import { Disclosure } from "../ui/Disclosure";
import { knownBindingSource } from "./bindingSourceShape";
import type { ActivityDescriptor, FieldSchema } from "./catalogTypes";
import { type InputBindings, MappingFields } from "./MappingFields";
import type { ControlNode, NeutralDefinition } from "./neutralClient";
import { activityTitle, nodeTitle } from "./neutralGraph";
import s from "./WorkflowDesigner.module.css";

const record = (value: unknown): Record<string, unknown> =>
	value !== null && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};

/** Read mappings as references, not resolved data or proof of execution order. */
function describeSource(source: unknown, definition: NeutralDefinition, labels: Record<string, string>): string {
	if (!knownBindingSource(source)) return "Unsupported source · original value retained";
	switch (source.source) {
		case "workflow_input":
			return `Workflow input · ${source.field || "field not selected"}`;
		case "activity_output": {
			const title = definition.instances[source.activity]
				? activityTitle(definition, labels, source.activity)
				: `Missing activity ${source.activity + 1}`;
			return `${title} → output ${source.field || "field not selected"}`;
		}
		case "scope_output":
			return `Scope output · ${source.scope || "scope not selected"} · ${source.field || "field not selected"}`;
		case "constant":
			return "Configured constant";
		case "projection":
			return `${describeSource(source.from, definition, labels)} · nested value ${source.pointer || "path not selected"}`;
		case "object":
			return (
				Object.entries(source.fields)
					.map(([name, member]) => `${name}: ${describeSource(member, definition, labels)}`)
					.join("; ") || "Empty object mapping"
			);
	}
}

function readers(definition: NeutralDefinition, labels: Record<string, string>, ordinal: number) {
	const byField = new Map<string, Set<string>>();
	function inspect(source: unknown, consumer: string) {
		if (!knownBindingSource(source)) return;
		if (source.source === "activity_output" && source.activity === ordinal) {
			const existing = byField.get(source.field) ?? new Set<string>();
			existing.add(consumer);
			byField.set(source.field, existing);
		} else if (source.source === "projection") inspect(source.from, consumer);
		else if (source.source === "object") for (const member of Object.values(source.fields)) inspect(member, consumer);
	}
	for (const [index, bindings] of Object.entries(definition.input_bindings)) {
		for (const [field, source] of Object.entries(record(bindings))) {
			inspect(source, `${activityTitle(definition, labels, Number(index))} → input ${field}`);
		}
	}
	for (const [field, source] of Object.entries(definition.output_bindings))
		inspect(source, `Workflow return · ${field}`);
	for (const [id, node] of Object.entries(definition.control.nodes)) {
		const title = nodeTitle(id, definition, labels);
		if ("condition" in node) {
			const c = record(definition.conditions[node.condition]);
			const operands =
				c.operator === "exists"
					? ["value"]
					: c.operator === "compare"
						? ["left", "right"]
						: c.operator === "contains"
							? ["collection", "value"]
							: [];
			for (const name of operands) inspect(c[name], `${title} → condition ${name}`);
		}
		if (node.type === "collection") {
			inspect(record(definition.collections[node.scope]).collection, `${title} → collection items`);
		}
		if (node.type === "loop") {
			const loop = record(definition.loops[node.scope]);
			for (const phase of ["initial", "result"]) {
				for (const [field, source] of Object.entries(record(loop[phase])))
					inspect(source, `${title} → loop ${phase} ${field}`);
			}
		}
	}
	return byField;
}

function injectedInput(definition: NeutralDefinition, owner: ControlNode | undefined, ordinal: number, field: string) {
	if (owner?.type === "collection") {
		const collection = record(definition.collections[owner.scope]);
		if (collection.body === ordinal && collection.item_input === field) return "Current collection item";
		if (collection.body === ordinal && collection.index_input === field) return "Current collection index";
	}
	if (owner?.type === "loop") {
		const loop = record(definition.loops[owner.scope]);
		if (loop.body === ordinal && Object.hasOwn(record(record(loop.carried).fields), field)) return "Loop-carried state";
	}
}

function fieldDescription(field: FieldSchema) {
	const kind =
		field.value_type === "object"
			? "fields not declared"
			: field.value_type === "array"
				? "item type not declared"
				: "";
	return [field.value_type, field.required ? "required" : "optional", kind].filter(Boolean).join(" · ");
}

export function NodeDataFlow(props: {
	descriptor: ActivityDescriptor;
	definition: NeutralDefinition;
	ordinal: number;
	labels: Record<string, string>;
	owner?: ControlNode;
	onChange: (bindings: InputBindings) => void;
}) {
	const bindings = () => props.definition.input_bindings[props.ordinal];
	const injection = (field: string) => injectedInput(props.definition, props.owner, props.ordinal, field);
	const mappingSchema = createMemo(() => ({
		fields: Object.fromEntries(Object.entries(props.descriptor.inputs.fields).filter(([field]) => !injection(field))),
	}));
	const consumers = createMemo(() => readers(props.definition, props.labels, props.ordinal));
	function inputSource(name: string) {
		const configured = bindings();
		const supplied = injection(name);
		if (supplied) return supplied;
		if (configured && Object.hasOwn(configured, name))
			return describeSource(configured[name], props.definition, props.labels);
		if (!configured && !props.owner && Object.hasOwn(props.definition.inputs.fields, name))
			return `Workflow input · ${name} (same-name fallback)`;
		return props.descriptor.inputs.fields[name].default !== null
			? "Catalog default · no source mapped"
			: "No source mapped";
	}
	return (
		<section aria-label="Activity data flow" class={s.dataFlow}>
			<h5>Input sources</h5>
			<Show when={Object.keys(props.descriptor.inputs.fields).length} fallback={<p class={s.muted}>None declared.</p>}>
				<dl class={s.fieldList}>
					<For each={Object.keys(props.descriptor.inputs.fields)}>
						{(name) => (
							<>
								<dt>{name}</dt>
								<dd>
									{fieldDescription(props.descriptor.inputs.fields[name])}
									<p>{inputSource(name)}</p>
								</dd>
							</>
						)}
					</For>
				</dl>
			</Show>
			<h5>Outputs and consumers</h5>
			<Show when={Object.keys(props.descriptor.outputs.fields).length} fallback={<p class={s.muted}>None declared.</p>}>
				<dl class={s.fieldList}>
					<For each={Object.keys(props.descriptor.outputs.fields)}>
						{(name) => (
							<>
								<dt>{name}</dt>
								<dd>
									{fieldDescription(props.descriptor.outputs.fields[name])}
									<Show when={consumers().get(name)} fallback={<p>No configured consumers found.</p>}>
										{(items) => <For each={[...items()]}>{(item) => <p>{item}</p>}</For>}
									</Show>
								</dd>
							</>
						)}
					</For>
				</dl>
			</Show>
			<Show when={Object.keys(mappingSchema().fields).length}>
				<Disclosure open summary="Edit input mappings">
					<MappingFields schema={mappingSchema()} bindings={bindings() ?? {}} onChange={props.onChange} />
				</Disclosure>
			</Show>
		</section>
	);
}
