import { For, Show } from "solid-js";
import { Input } from "../ui/Input";
import { Select } from "../ui/Select";
import type { ActivityDescriptor } from "./catalogTypes";
import { NodeIcon } from "./NodeIcon";
import type { ControlNode, NeutralDefinition } from "./neutralClient";
import { connectRoute, defaultNodeTitle, nodeKind, nodePorts, nodeTitle } from "./neutralGraph";
import s from "./WorkflowDesigner.module.css";

/** Configuration is deliberately outside the canvas so graph selection never changes geometry. */
export function NeutralControlInspector(props: {
	definition: NeutralDefinition;
	activities: ActivityDescriptor[];
	selected: string;
	labels: Record<string, string>;
	/** The activity's catalog purpose, shown under its title. */
	description?: string;
	onChange: (definition: NeutralDefinition) => void;
	onLabel: (label: string) => void;
}) {
	const node = () => props.definition.control.nodes[props.selected];
	function replace(next: ControlNode) {
		props.onChange({
			...props.definition,
			control: { ...props.definition.control, nodes: { ...props.definition.control.nodes, [props.selected]: next } },
		});
	}
	const title = (id: string) => nodeTitle(id, props.definition, props.labels);
	return (
		<Show when={node()}>
			{(current) => (
				<section aria-label="Control node inspector">
					<h4 class={s.inspectorTitle}>
						<NodeIcon type={current().type} />
						{title(props.selected)}
						<span class={s.muted}>{nodeKind(current(), props.definition)}</span>
					</h4>
					<Show when={props.description}>
						<p class={s.muted}>
							<strong>Catalog purpose:</strong> <span>{props.description}</span>
						</p>
					</Show>
					<label>
						Label
						<Input
							aria-label={current().type === "activity" ? "Activity label" : "Node label"}
							placeholder={defaultNodeTitle(props.selected, props.definition)}
							value={props.labels[props.selected] ?? ""}
							onInput={(event) => props.onLabel(event.currentTarget.value)}
						/>
					</label>
					<Show when={current().type === "wait"}>
						<label>
							Wait milliseconds
							<Input
								type="number"
								min="1"
								value={(current() as { duration_ms: number }).duration_ms}
								onInput={(event) => replace({ type: "wait", duration_ms: Number(event.currentTarget.value) })}
							/>
						</label>
					</Show>
					<Show when={"condition" in current()}>
						<label>
							Condition key
							<Input
								value={(current() as { condition: string }).condition}
								onInput={(event) => {
									const n = current();
									if ("condition" in n) replace({ ...n, condition: event.currentTarget.value });
								}}
							/>
						</label>
					</Show>
					<Show when={"scope" in current()}>
						<label>
							Scope key
							<Input
								value={(current() as { scope: string }).scope}
								onInput={(event) => {
									const n = current();
									if ("scope" in n) replace({ ...n, scope: event.currentTarget.value });
								}}
							/>
						</label>
					</Show>
					<Show when={current().type === "end"}>
						<label>
							End outcome
							<Input
								value={(current() as { outcome: string }).outcome}
								onInput={(event) => replace({ type: "end", outcome: event.currentTarget.value })}
							/>
						</label>
					</Show>
					<Show
						when={current().type !== "end" || Object.keys(props.definition.control.edges[props.selected] ?? {}).length}
					>
						<h5>Outcome destinations</h5>
					</Show>
					{/* Recreate the route rows per node: a reused Select keeps the previous node's value before its options reconcile. */}
					<Show when={props.selected} keyed>
						<For
							each={[
								...new Set([
									...nodePorts(current(), props.definition, props.activities),
									...Object.keys(props.definition.control.edges[props.selected] ?? {}),
								]),
							]}
						>
							{(port) => (
								<label class={s.route}>
									<code>{port}</code>
									<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
										<path d="M2 7.3h9.2L8 4.1l1-1L14 8l-5 4.9-1-1 3.2-3.2H2z" />
									</svg>
									<Select
										aria-label={`${title(props.selected)} ${port} target`}
										value={props.definition.control.edges[props.selected]?.[port] ?? ""}
										onChange={(event) =>
											props.onChange(connectRoute(props.definition, props.selected, port, event.currentTarget.value))
										}
									>
										<For
											each={[
												"",
												...Object.keys(props.definition.control.nodes),
												...(props.definition.control.edges[props.selected]?.[port] &&
												!props.definition.control.nodes[props.definition.control.edges[props.selected][port]]
													? [props.definition.control.edges[props.selected][port]]
													: []),
											]}
										>
											{(id) => (
												<option
													value={id}
													selected={id === (props.definition.control.edges[props.selected]?.[port] ?? "")}
												>
													{!id ? "Unconnected" : props.definition.control.nodes[id] ? title(id) : "Missing destination"}
												</option>
											)}
										</For>
									</Select>
								</label>
							)}
						</For>
					</Show>
					<Show when={current().type === "end"}>
						<p>This node ends the workflow with its named outcome.</p>
					</Show>
				</section>
			)}
		</Show>
	);
}
