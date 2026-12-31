import { For, type JSX, Show } from "solid-js";
import { Disclosure } from "../ui/Disclosure";
import { Select } from "../ui/Select";
import type { ActivityDescriptor, ActivityInstance } from "./catalogTypes";
import { SchemaFields } from "./SchemaFields";
import s from "./WorkflowDesigner.module.css";

/** No operation-name branches: custom scripts use the same descriptor form. */
export function CatalogInspector(props: {
	descriptor: ActivityDescriptor;
	instance: ActivityInstance;
	/** A scope body has no node header above it, so it names its own activity. */
	standalone?: boolean;
	children?: JSX.Element;
	onChange: (instance: ActivityInstance) => void;
}) {
	return (
		<section aria-label="Catalog activity inspector">
			<Show when={props.standalone}>
				<h4 class={s.inspectorTitle}>{props.descriptor.id.name}</h4>
				<p class={s.muted}>
					<strong>Catalog purpose:</strong> <span>{props.descriptor.purpose}</span>
				</p>
			</Show>
			{props.children}
			<Disclosure summary="Configuration">
				<SchemaFields
					schema={props.descriptor.config}
					values={props.instance.config}
					onChange={(config) => props.onChange({ ...props.instance, config })}
				/>
				<label>
					Execution policy
					<Select
						aria-label="Execution policy"
						value={props.instance.execution_policy}
						onChange={(event) => props.onChange({ ...props.instance, execution_policy: event.currentTarget.value })}
					>
						<option value="">Choose policy</option>
						<For each={props.descriptor.execution_policies}>{(policy) => <option value={policy}>{policy}</option>}</For>
					</Select>
				</label>
			</Disclosure>
			<Disclosure summary="Contract">
				<dl class={s.fieldList}>
					<dt>Catalog</dt>
					<dd>
						{props.descriptor.id.namespace} · v{props.descriptor.id.version}
					</dd>
					<dt>Named outcomes</dt>
					<dd>{props.descriptor.outcomes.join(", ")}</dd>
					<dt>Capabilities</dt>
					<dd>{props.descriptor.required_capabilities.join(", ") || "None"}</dd>
				</dl>
				<Show when={props.descriptor.subject}>
					{(subject) => (
						<Disclosure summary="Operation subject constraints">
							<pre>{JSON.stringify(subject(), null, 2)}</pre>
						</Disclosure>
					)}
				</Show>
				<Disclosure summary="Schema and handler contract">
					<pre>{JSON.stringify(props.descriptor, null, 2)}</pre>
				</Disclosure>
			</Disclosure>
		</section>
	);
}
