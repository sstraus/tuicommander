import { createEffect, createSignal, For, type JSX, Match, Show, Switch } from "solid-js";
import { uiStore } from "../../stores/ui";
import { workflowsUi } from "../../stores/workflowsUi";
import { randomUuid } from "../../utils/randomId";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import { Input } from "../ui/Input";
import { SegmentedControl } from "../ui/SegmentedControl";
import { SplitResizer } from "../ui/SplitResizer";
import { ActivityPresets } from "./ActivityPresets";
import { BindingChoicesContext } from "./bindingChoices";
import { CatalogInspector } from "./CatalogInspector";
import { CorrectionRegionEditor } from "./CorrectionRegion";
import type { ActivityDescriptor } from "./catalogTypes";
import { DefinitionJson } from "./DefinitionJson";
import { DraftSwitcher } from "./DraftSwitcher";
import { NeutralControlInspector } from "./NeutralControlInspector";
import { NeutralGraphEditor } from "./NeutralGraphEditor";
import { NeutralInspection } from "./NeutralInspection";
import { NeutralScopeInspector } from "./NeutralScopeInspector";
import { NodeDataFlow } from "./NodeDataFlow";
import { NodeIcon } from "./NodeIcon";
import type { ControlNode, NeutralPublication } from "./neutralClient";
import { ScriptRegistrationForm } from "./ScriptRegistrationForm";
import { ScriptTest } from "./ScriptTest";
import { SubflowPalette } from "./SubflowPalette";
import { TriggerBindings } from "./TriggerBindings";
import { useNeutralDraft } from "./useNeutralDraft";
import s from "./WorkflowDesigner.module.css";
import { WorkflowInterface } from "./WorkflowInterface";

type AdvancedSection = "triggers" | "correction" | "json";
const ADVANCED_SECTIONS: { id: AdvancedSection; label: string }[] = [
	{ id: "triggers", label: "Trigger bindings" },
	{ id: "correction", label: "Correction region" },
	{ id: "json", label: "Definition JSON" },
];

const CONTROLS: { label: string; node: ControlNode }[] = [
	{ label: "Wait", node: { type: "wait", duration_ms: 1000 } },
	{ label: "Condition", node: { type: "condition", condition: "" } },
	{ label: "Fork", node: { type: "fork", scope: "" } },
	{ label: "Collection", node: { type: "collection", scope: "" } },
	{ label: "Loop", node: { type: "loop", scope: "", condition: "" } },
	{ label: "End", node: { type: "end", outcome: "completed" } },
];

/** Neutral workflow authoring surface. */
export function NeutralDesigner(props: { project: string; title?: string; actions?: JSX.Element }) {
	let inspectorPane: HTMLElement | undefined;
	const state = useNeutralDraft(() => props.project);
	const [selected, setSelectedNode] = createSignal("start");
	const [selectedBody, setSelectedBody] = createSignal<number>();
	const setSelected = (id: string) => {
		setSelectedBody(undefined);
		setSelectedNode(id);
	};
	const [pin, setPin] = createSignal<NeutralPublication>();
	const [advanced, setAdvanced] = createSignal<AdvancedSection>("triggers");
	const node = () => state.definition().control.nodes[selected()];
	const ordinal = () => {
		if (selectedBody() !== undefined) return selectedBody();
		const current = node();
		return current?.type === "activity" ? current.activity : undefined;
	};
	const instance = () => {
		const index = ordinal();
		const value = index === undefined ? undefined : state.definition().instances[index];
		return value && index !== undefined ? { index, value } : undefined;
	};
	const descriptor = () => {
		const id = instance()?.value.descriptor;
		return state
			.catalog()
			.activities.find(
				(item) => item.id.namespace === id?.namespace && item.id.name === id?.name && item.id.version === id?.version,
			);
	};
	const [search, setSearch] = createSignal("");
	const [registerScript, setRegisterScript] = createSignal(false);
	const [savedScript, setSavedScript] = createSignal<ActivityDescriptor>();
	const [scriptUnderTest, setScriptUnderTest] = createSignal<ActivityDescriptor>();
	let scriptTestTrigger: HTMLButtonElement | undefined;
	function openScriptTest(script: ActivityDescriptor, trigger: HTMLButtonElement) {
		scriptTestTrigger = trigger;
		setScriptUnderTest(script);
	}
	function closeScriptTest() {
		setScriptUnderTest(undefined);
		scriptTestTrigger?.focus();
	}
	const [restorePaletteFocus, setRestorePaletteFocus] = createSignal(false);
	let registerButton: HTMLButtonElement | undefined;
	function closeRegistration() {
		setRegisterScript(false);
		setRestorePaletteFocus(true);
	}
	const matches = (text: string) => text.toLowerCase().includes(search().toLowerCase());
	const [view, setView] = createSignal<"design" | "interface" | "inspect" | "advanced">("design");
	const [inspectionOpened, setInspectionOpened] = createSignal(false);
	createEffect(() => {
		if (restorePaletteFocus() && view() === "design" && !state.busy()) {
			registerButton?.focus();
			setRestorePaletteFocus(false);
		}
	});
	// A run opened from elsewhere (PR review start) lands on Preview & runs.
	createEffect(() => {
		if (!workflowsUi.run()) return;
		setInspectionOpened(true);
		setView("inspect");
	});
	const [documentKey, setDocumentKey] = createSignal(0);
	/** A replaced definition starts at its entry with a fresh canvas. */
	function openDocument() {
		setDocumentKey((key) => key + 1);
		setSelected("start");
	}
	function addControl(node: ControlNode) {
		const definition = state.definition();
		const id = randomUuid();
		state.edit({
			...definition,
			control: { ...definition.control, nodes: { ...definition.control.nodes, [id]: node } },
		});
		setSelected(id);
	}
	function add(descriptor: ActivityDescriptor) {
		const definition = state.definition();
		const id = randomUuid();
		state.edit({
			...definition,
			instances: [
				...definition.instances,
				{
					descriptor: descriptor.id,
					config: {},
					execution_policy:
						descriptor.target?.type === "script" && descriptor.execution_policies.length === 1
							? descriptor.execution_policies[0]
							: "",
				},
			],
			control: {
				...definition.control,
				nodes: { ...definition.control.nodes, [id]: { type: "activity", activity: definition.instances.length } },
			},
		});
		setSelected(id);
	}

	return (
		<BindingChoicesContext.Provider
			value={{
				definition: state.definition,
				activities: () => state.catalog().activities,
				labels: () => state.editor().labels,
			}}
		>
			{/* Toasts default to the bottom-left while a dialog is open, which is this palette; keep them over the canvas. */}
			<section class={s.designer} aria-label="Catalog workflow designer" data-toast-placement="center">
				<header class={s.header}>
					<div class={s.titleGroup}>
						<Show when={props.title}>{(title) => <h2>{title()}</h2>}</Show>
						<DraftSwitcher
							drafts={state.drafts()}
							templates={state.templates()}
							current={state.draft()}
							locked={state.dirty() || state.busy()}
							onBlank={() => {
								state.newDraft();
								openDocument();
							}}
							onTemplate={(template) => {
								state.fromTemplate(template);
								openDocument();
							}}
							onDraft={(draft) => {
								state.choose(draft);
								openDocument();
							}}
						/>
						<div class={s.nameField}>
							<Input
								aria-label="Workflow name"
								value={state.name()}
								onInput={(event) => {
									state.setName(event.currentTarget.value);
									state.setDirty(true);
								}}
							/>
						</div>
						<span class={s.muted} title={props.project}>
							{state.dirty()
								? "Unsaved changes"
								: state.draft()
									? `Saved · revision ${state.draft()?.revision}`
									: "New draft"}{" "}
							·{" "}
							{state.draft()?.latest_published_revision
								? `Published revision ${state.draft()?.latest_published_revision}`
								: "Not published"}
						</span>
					</div>
					<div class={s.actions}>
						<Button
							disabled={state.busy()}
							onClick={() =>
								void state.perform(async () => {
									await state.validate();
								})
							}
						>
							Validate
						</Button>
						<Button
							data-ready={state.dirty() ? "true" : undefined}
							disabled={state.busy()}
							onClick={() => void state.perform(state.save)}
						>
							Save draft
						</Button>
						<Button
							variant="primary"
							disabled={state.busy() || state.dirty() || !state.draft()}
							onClick={() => void state.perform(state.publish)}
						>
							Publish
						</Button>
						{props.actions}
					</div>
				</header>
				<Show when={state.error() || state.catalogError()}>
					<p class={s.error} role="alert">
						{state.error() || state.catalogError()}
					</p>
				</Show>
				<For each={state.diagnostics()}>
					{(item) => (
						<p class={s.error}>
							{item.path} · {item.message}
						</p>
					)}
				</For>
				<div class={s.workspaceTabs}>
					<SegmentedControl
						aria-label="Workflow workspace"
						value={view()}
						onChange={(next) => {
							if (next === "inspect") setInspectionOpened(true);
							setView(next);
						}}
						options={[
							{ id: "design", label: "Design" },
							{ id: "interface", label: "Inputs & returns" },
							{ id: "inspect", label: "Preview & runs" },
							{ id: "advanced", label: "Advanced" },
						]}
					/>
				</div>
				<fieldset
					disabled={state.busy()}
					class={s.body}
					style={
						uiStore.getSplitWidth("workflow-inspector") === undefined
							? undefined
							: { "--inspector-width": `${uiStore.getSplitWidth("workflow-inspector")}px` }
					}
					hidden={view() !== "design" || registerScript() || !!scriptUnderTest()}
				>
					<aside class={s.sidebar} aria-label="Catalog palette">
						<div class={s.sectionHeading}>
							<h4>Add step</h4>
							<Button
								shape="icon"
								variant="ghost"
								aria-label="Refresh catalog"
								title="Refresh catalog"
								onClick={() => void state.perform(state.refresh)}
							>
								<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
									<path d="M8 2.5a5.5 5.5 0 1 0 5.3 7h-1.5A4 4 0 1 1 8 4c1 0 2 .4 2.7 1L9 6.8h5V1.8l-2.2 2.1A5.5 5.5 0 0 0 8 2.5z" />
								</svg>
							</Button>
						</div>
						<Input
							type="search"
							aria-label="Search catalog"
							placeholder="Search steps"
							value={search()}
							onInput={(event) => setSearch(event.currentTarget.value)}
						/>
						<h4>Flow control</h4>
						<div class={s.controlGrid}>
							<For each={CONTROLS.filter((control) => matches(control.label))}>
								{(control) => (
									<Button aria-label={`Add ${control.node.type}`} onClick={() => addControl(control.node)}>
										<NodeIcon type={control.node.type} />
										{control.label}
									</Button>
								)}
							</For>
						</div>
						<div class={s.sectionHeading}>
							<h4>Activities</h4>
							<Button size="compact" ref={registerButton} onClick={() => setRegisterScript(true)}>
								Register script
							</Button>
						</div>
						<Show when={savedScript()}>
							{(saved) => (
								<>
									<p class={s.muted} role="status">
										Saved {saved().id.name} · v{saved().id.version}. Add it from Activities
										{state.catalogError() ? " after refreshing the catalog" : ""}.
									</p>
									<Button size="compact" onClick={(event) => openScriptTest(saved(), event.currentTarget)}>
										Test saved script
									</Button>
								</>
							)}
						</Show>
						<div class={s.palette}>
							<Show
								when={state.catalog().latest_activities.length}
								fallback={
									<p class={s.muted}>No catalog activities loaded. Refresh when the neutral backend is available.</p>
								}
							>
								<For
									each={state
										.catalog()
										.latest_activities.filter((item) =>
											matches(`${item.id.namespace} ${item.id.name} ${item.purpose}`),
										)}
								>
									{(item) => (
										<div>
											<button
												type="button"
												data-control-layout="row"
												class={s.draft}
												aria-label={`Add ${item.id.name} · v${item.id.version}`}
												title={`${item.id.namespace}/${item.id.name} · ${item.purpose}`}
												onClick={() => add(item)}
											>
												<strong>{item.id.name}</strong>
												<small>
													v{item.id.version} · {item.purpose}
												</small>
											</button>
											<Show when={item.target?.type === "script"}>
												<Button
													size="compact"
													aria-label={`Test script ${item.id.name} · v${item.id.version}`}
													onClick={(event) => openScriptTest(item, event.currentTarget)}
												>
													Test script
												</Button>
											</Show>
										</div>
									)}
								</For>
							</Show>
						</div>
						<h4>Published workflows</h4>
						<SubflowPalette
							state={state}
							onAdd={add}
							onInspect={(item) =>
								void state.perform(async () => {
									setView("advanced");
									setPin(
										await state.call(
											{ action: "get_publication", id: item.id, revision: item.revision },
											"publication",
										),
									);
								})
							}
						/>
					</aside>
					<NeutralGraphEditor
						documentKey={documentKey()}
						definition={state.definition()}
						activities={state.catalog().activities}
						labels={state.editor().labels}
						selected={selected()}
						selectedBody={selectedBody()}
						onInspectBody={setSelectedBody}
						onSelect={setSelected}
						onChange={state.edit}
					/>
					<SplitResizer
						splitId="workflow-inspector"
						pane={() => inspectorPane}
						label="Resize step inspector"
						min={220}
						maxShare={0.5}
					/>
					<aside ref={inspectorPane} class={s.inspector} aria-label="Neutral node inspector">
						<NeutralControlInspector
							definition={state.definition()}
							activities={state.catalog().activities}
							selected={selected()}
							labels={state.editor().labels}
							description={selectedBody() === undefined ? descriptor()?.purpose : undefined}
							onChange={state.edit}
							onLabel={(label) =>
								state.editEditor({ ...state.editor(), labels: { ...state.editor().labels, [selected()]: label } })
							}
						/>
						<NeutralScopeInspector
							definition={state.definition()}
							activities={state.catalog().activities}
							nodeId={selected()}
							documentKey={documentKey()}
							onChange={(definition) => {
								setSelectedBody(undefined);
								state.edit(definition);
							}}
							onInspectBody={setSelectedBody}
						/>
						<Show when={selectedBody() !== undefined}>
							<p>Editing scoped body · activity {selectedBody()}</p>
							<p class={s.muted}>Outcome destinations above belong to the enclosing scope.</p>
							<Button onClick={() => setSelectedBody(undefined)}>Back to scope</Button>
						</Show>
						<Show when={ordinal() !== undefined && !descriptor()}>
							<p class={s.muted}>
								Activity contract unavailable in the catalog; inputs and outputs cannot be inspected.
							</p>
						</Show>
						<Show when={descriptor()}>
							{(entry) => (
								<Show when={instance()}>
									{(current) => (
										<>
											<CatalogInspector
												descriptor={entry()}
												instance={current().value}
												standalone={selectedBody() !== undefined}
												onChange={(next) => {
													const index = ordinal();
													if (index === undefined) return;
													state.edit({
														...state.definition(),
														instances: state.definition().instances.map((value, i) => (i === index ? next : value)),
													});
												}}
											>
												<NodeDataFlow
													descriptor={entry()}
													definition={state.definition()}
													ordinal={current().index}
													owner={selectedBody() !== undefined ? node() : undefined}
													labels={state.editor().labels}
													onChange={(bindings) => {
														const index = ordinal();
														if (index === undefined) return;
														state.edit({
															...state.definition(),
															input_bindings: { ...state.definition().input_bindings, [index]: bindings },
														});
													}}
												/>
											</CatalogInspector>
											<Disclosure summary="Presets">
												<ActivityPresets
													busy={state.busy()}
													onSave={(id, revision) =>
														state.perform(async () => {
															await state.call(
																{
																	action: "save_preset",
																	id,
																	expected_revision: revision - 1,
																	instance: current().value,
																},
																"preset",
															);
														})
													}
													onLoad={(id, revision) =>
														state.perform(async () => {
															const saved = await state.call({ action: "get_preset", id, revision }, "preset");
															const index = ordinal();
															if (index === undefined) return;
															state.edit({
																...state.definition(),
																instances: state
																	.definition()
																	.instances.map((value, i) => (i === index ? saved.instance : value)),
															});
														})
													}
												/>
											</Disclosure>
										</>
									)}
								</Show>
							)}
						</Show>
					</aside>
				</fieldset>
				<Show when={registerScript()}>
					<div class={s.workspacePanel} hidden={view() !== "design"}>
						<ScriptRegistrationForm
							state={state}
							onCancel={closeRegistration}
							onSaved={(saved) => {
								setSavedScript(saved);
								setSearch(saved.id.name);
								closeRegistration();
							}}
						/>
					</div>
				</Show>
				<Show when={scriptUnderTest()} keyed>
					{(script) => (
						<div class={s.workspacePanel} hidden={view() !== "design"}>
							<ScriptTest project={props.project} script={script} onClose={closeScriptTest} />
						</div>
					)}
				</Show>
				<fieldset disabled={state.busy()} hidden={view() !== "interface"} class={s.workspacePanel}>
					<WorkflowInterface definition={state.definition()} onChange={state.edit} />
				</fieldset>
				<fieldset disabled={state.busy()} hidden={view() !== "inspect"} class={s.workspacePanel}>
					<Show when={inspectionOpened()}>
						<NeutralInspection state={state} project={props.project} />
					</Show>
				</fieldset>
				<div hidden={view() !== "advanced"} class={s.workspacePanel}>
					<div class={s.advancedSplit}>
						<nav aria-label="Advanced sections" class={s.advancedNav}>
							<For each={ADVANCED_SECTIONS}>
								{(section) => (
									<Button
										variant="ghost"
										geometry="stretch"
										class={s.advancedNavItem}
										aria-current={advanced() === section.id}
										onClick={() => setAdvanced(section.id)}
									>
										{section.label}
									</Button>
								)}
							</For>
						</nav>
						<div class={s.advancedPage}>
							<Show when={pin()}>
								{(publication) => (
									<section class={s.canvas} aria-label="Pinned metanode graph">
										<h4>
											{publication().id} · revision {publication().revision} · read only
										</h4>
										<pre>{JSON.stringify(publication().definition, null, 2)}</pre>
										<Button
											disabled={state.busy() || state.dirty()}
											onClick={() =>
												void state.perform(async () => {
													const draft = await state.call(
														{
															action: "clone_publication",
															id: publication().id,
															revision: publication().revision,
															name: `${publication().id} draft`,
														},
														"draft",
													);
													state.choose(draft);
													openDocument();
													setView("design");
													setPin(undefined);
													await state.refresh();
												})
											}
										>
											Customize in a new draft
										</Button>
									</section>
								)}
							</Show>
							<Switch>
								{/* Mounted only while visible: the bindings list reads the backend on mount. */}
								<Match when={view() === "advanced" && advanced() === "triggers"}>
									<TriggerBindings project={props.project} publications={state.catalog().metanodes} />
								</Match>
								<Match when={advanced() === "correction"}>
									<CorrectionRegionEditor state={state} />
								</Match>
								<Match when={advanced() === "json"}>
									<DefinitionJson
										definition={state.definition()}
										onApply={(value) =>
											state.perform(async () => {
												const checked = await state.call({ action: "validate", definition: value }, "validation");
												if (!checked.valid) {
													state.setError(checked.diagnostics.map((item) => `${item.path}: ${item.message}`).join("\n"));
													return;
												}
												state.edit(value as import("./neutralClient").NeutralDefinition);
												openDocument();
											})
										}
										onError={state.setError}
									/>
								</Match>
							</Switch>
						</div>
					</div>
				</div>
			</section>
		</BindingChoicesContext.Provider>
	);
}
