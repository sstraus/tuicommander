import { createEffect, createSignal, For, Match, on, onCleanup, Show, Switch } from "solid-js";
import { workflowsUi } from "../../stores/workflowsUi";
import { subscribeEvents } from "../../transport";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import { SegmentedControl } from "../ui/SegmentedControl";
import { Textarea } from "../ui/Textarea";
import { RetainedCorrections } from "./CorrectionRegion";
import type { JsonValue } from "./catalogTypes";
import { activityTitle } from "./neutralGraph";
import type { Inspection, Preview, RunView } from "./neutralInspectionTypes";
import { RunGraph } from "./RunGraph";
import { RunList, runTone } from "./RunList";
import { RunSummary } from "./RunSummary";
import { StartRun } from "./StartRun";
import type { useNeutralDraft } from "./useNeutralDraft";
import s from "./WorkflowDesigner.module.css";

const record = (value: JsonValue | undefined): Record<string, JsonValue> =>
	value && typeof value === "object" && !Array.isArray(value) ? value : {};

const RUN_SCOPES = [
	{ id: "workflow", label: "This workflow" },
	{ id: "project", label: "All in project" },
] as const;

export function NeutralInspection(props: { state: ReturnType<typeof useNeutralDraft>; project: string }) {
	const [sample, setSample] = createSignal("{}");
	const [subject, setSubject] = createSignal("null");
	const [preview, setPreview] = createSignal<Preview>();
	const [inspection, setInspection] = createSignal<Inspection>();
	const [run, setRun] = createSignal("");
	const [runs, setRuns] = createSignal<RunView[]>([]);
	let listGeneration = 0;
	let listTimer: ReturnType<typeof setTimeout> | undefined;
	function scheduleRuns() {
		if (listTimer !== undefined) return;
		listTimer = setTimeout(() => {
			listTimer = undefined;
			void refreshRuns().catch((cause) => props.state.setError(String(cause)));
		}, 100);
	}
	// A burst of events for the selected run costs one trailing 500-event read, not one per event.
	let inspectTimer: ReturnType<typeof setTimeout> | undefined;
	function scheduleInspect() {
		if (inspectTimer !== undefined) return;
		inspectTimer = setTimeout(() => {
			inspectTimer = undefined;
			void inspect(pageAfter).catch((cause) => {
				if (!disposed) props.state.setError(String(cause));
			});
		}, 100);
	}
	async function refreshRuns() {
		const generation = ++listGeneration;
		const result = await props.state.call({ action: "list_runs" }, "runs");
		if (!disposed && generation === listGeneration) setRuns(result);
	}
	createEffect(() => {
		props.project;
		readGeneration++;
		setRun("");
		setInspection(undefined);
		void refreshRuns().catch((cause) => props.state.setError(String(cause)));
	});
	// After the project reset above: select the run another surface asked for.
	createEffect(() => {
		if (!workflowsUi.run()) return;
		const id = workflowsUi.takeRun();
		if (!id) return;
		readGeneration++;
		setRun(id);
		// Not through perform(): it returns without running while the mount refresh holds
		// busy, and the run id is already consumed. Reading a run needs no draft lock.
		void inspect().catch((cause) => {
			if (!disposed) props.state.setError(String(cause));
		});
	});
	createEffect(
		on(
			() => props.state.definition(),
			() => setPreview(undefined),
		),
	);
	let readGeneration = 0;
	// The event page the operator selected; run events refresh that page, not the first.
	let pageAfter = 0;
	async function inspect(after_sequence = 0) {
		pageAfter = after_sequence;
		const request = ++readGeneration;
		const id = run();
		const result = await props.state.call({ action: "inspect", run_id: id, after_sequence, limit: 500 }, "inspection");
		if (!disposed && request === readGeneration && run() === id) setInspection(result);
	}
	let disposed = false;
	let unlisten: (() => void) | undefined;
	void subscribeEvents(
		{
			"workflow-run-changed": (payload) => {
				const event = payload as { repo_path?: unknown; payload?: { runId?: unknown } } | null;
				if (event?.repo_path === props.project) scheduleRuns();
				if (event?.repo_path === props.project && event.payload?.runId === run()) scheduleInspect();
			},
		},
		{
			onResync: () => {
				void refreshRuns().catch((cause) => props.state.setError(String(cause)));
				if (run())
					void inspect(pageAfter).catch((cause) => {
						if (!disposed) props.state.setError(String(cause));
					});
			},
		},
	)
		.then((stop) => {
			if (disposed) stop();
			else unlisten = stop;
		})
		.catch((cause) => props.state.setError(String(cause)));
	onCleanup(() => {
		disposed = true;
		clearTimeout(listTimer);
		clearTimeout(inspectTimer);
		unlisten?.();
	});
	const [pane, setPane] = createSignal<"run" | "start" | "preview">("run");
	const [scope, setScope] = createSignal<"workflow" | "project">("workflow");
	const shownRuns = () => {
		if (scope() === "project") return runs();
		const id = props.state.draft()?.id;
		return runs().filter((item) => item.publication.id === id);
	};
	const selectedRun = () => runs().find((item) => item.id === run());
	const preview_ = () =>
		void props.state.perform(async () => {
			setPreview(
				await props.state.call(
					{
						action: "preview",
						definition: props.state.definition(),
						inputs: JSON.parse(sample()),
						subject: JSON.parse(subject()),
					},
					"preview",
				),
			);
		});
	return (
		<section aria-label="Preview and retained run inspection" class={s.runsSplit}>
			<aside class={s.runsAside}>
				<div class={s.runsTop}>
					<div class={s.runsActions}>
						<Button variant="primary" aria-pressed={pane() === "start"} onClick={() => setPane("start")}>
							Start run…
						</Button>
						<Button aria-pressed={pane() === "preview"} onClick={() => setPane("preview")}>
							Dry run…
						</Button>
					</div>
					<div class={s.runsFilter}>
						<SegmentedControl
							aria-label="Runs shown"
							options={RUN_SCOPES}
							value={scope()}
							onChange={(next) => setScope(next)}
						/>
						<span class={s.muted}>
							{shownRuns().length} {shownRuns().length === 1 ? "run" : "runs"}
						</span>
					</div>
				</div>
				<RunList
					runs={shownRuns()}
					selected={pane() === "run" ? run() : ""}
					empty={scope() === "workflow" ? "No retained runs for this workflow." : "No retained runs for this project."}
					onSelect={(id) => {
						readGeneration++;
						setPane("run");
						setRun(id);
						setInspection(undefined);
						void props.state.perform(() => inspect());
					}}
				/>
			</aside>
			<div class={s.runPane}>
				<Switch fallback={<p class={s.runPaneEmpty}>Select a run, or start one.</p>}>
					<Match when={pane() === "start"}>
						<StartRun
							state={props.state}
							project={props.project}
							onCancel={() => setPane("run")}
							onStarted={(result) => {
								const id = record(result.snapshot.run).id;
								if (typeof id !== "string") return;
								readGeneration++;
								setPane("run");
								setRun(id);
								setInspection(result);
								scheduleRuns();
							}}
						/>
					</Match>
					<Match when={pane() === "preview"}>
						<section aria-label="Side-effect-free preview">
							<header class={s.paneHeader}>
								<h4>Dry run</h4>
								<span class={s.badge}>current draft · no effects</span>
								<span class={s.spacer} />
								<Button variant="ghost" onClick={() => setPane("run")}>
									Close
								</Button>
								<Button variant="primary" aria-label="Preview sample IO and effect intents" onClick={preview_}>
									Preview
								</Button>
							</header>
							<div class={s.paneBody}>
								<div class={s.paneGrid}>
									<label>
										Sample inputs (JSON)
										<Textarea
											rows={6}
											value={sample()}
											onInput={(event) => {
												setSample(event.currentTarget.value);
												setPreview(undefined);
											}}
										/>
									</label>
									<label>
										Sample subject (JSON or null)
										<Textarea
											rows={6}
											value={subject()}
											onInput={(event) => {
												setSubject(event.currentTarget.value);
												setPreview(undefined);
											}}
										/>
									</label>
								</div>
								<Show when={preview()}>
									{(result) => (
										<section aria-label="Resolved preview" class={s.previewResult}>
											<For each={result().validation.diagnostics}>
												{(item) => (
													<p role="alert">
														{item.path} · {item.message}
													</p>
												)}
											</For>
											<h5>Effect intents · {result().activities.length} steps</h5>
											<For each={result().activities}>
												{(activity) => (
													<Disclosure
														open
														class={s.previewIntent}
														summary={
															<>
																{activityTitle(
																	props.state.definition(),
																	props.state.editor().labels,
																	activity.activity,
																)}{" "}
																· sample input and effect intent
															</>
														}
													>
														<dl class={s.runSummary}>
															<For each={Object.entries(activity.inputs)}>
																{([name, datum]) => (
																	<>
																		<dt>{name}</dt>
																		<dd>
																			{datum.state.state === "present"
																				? JSON.stringify(datum.state.value)
																				: datum.state.state}
																		</dd>
																	</>
																)}
															</For>
														</dl>
														<Show when={activity.unavailable_reason}>
															<p>{activity.unavailable_reason}</p>
														</Show>
														<h5>Effect preparation</h5>
														<pre>{JSON.stringify(activity.effect_intent, null, 2)}</pre>
														<h5>Output schema · {activity.outcomes.join(", ")}</h5>
														<pre>{JSON.stringify(activity.outputs, null, 2)}</pre>
													</Disclosure>
												)}
											</For>
										</section>
									)}
								</Show>
							</div>
						</section>
					</Match>
					<Match when={inspection()}>
						{(result) => (
							<section aria-label="Retained run">
								<header class={s.paneHeader}>
									<i class={s.runDot} data-status={runTone(selectedRun())} />
									<h4>Run {run().slice(0, 8)}</h4>
									<Show when={result().progress}>
										{(progress) => <span class={s.badge}>revision {progress().publication.revision}</span>}
									</Show>
									<Show when={selectedRun()}>
										{(item) => (
											<span class={s.muted}>
												{item().name} · updated {new Date(item().updated_ms).toLocaleString()}
											</span>
										)}
									</Show>
								</header>
								<div class={s.paneBody}>
									<RunSummary
										inspection={result()}
										tone={runTone(selectedRun())}
										definition={result().progress?.publication.definition ?? props.state.definition()}
										labels={result().progress?.publication.editor.labels ?? props.state.editor().labels}
									/>
									<Show when={result().progress}>{(progress) => <RunGraph progress={progress()} />}</Show>
									<Disclosure class={s.rawRun} summary={<>Raw snapshot and events · {result().events.length} events</>}>
										<h5>Current node and execution status</h5>
										<pre>
											{JSON.stringify(
												{
													node: result().snapshot.node,
													execution: result().snapshot.execution,
													status: result().snapshot.status,
												},
												null,
												2,
											)}
										</pre>
										<h5>Output and activity results</h5>
										<pre>
											{JSON.stringify(
												{ outputs: result().snapshot.outputs, activity_outputs: result().snapshot.activity_outputs },
												null,
												2,
											)}
										</pre>
										<h5>Wait and subflow boundary</h5>
										<pre>
											{JSON.stringify(
												{
													wait_due_ms: result().snapshot.wait_due_ms,
													active_scope: result().snapshot.active_scope,
													parent: result().snapshot.parent,
													parent_fence: result().snapshot.parent_fence,
												},
												null,
												2,
											)}
										</pre>
										<RetainedCorrections scope={result().snapshot.active_scope} />
										<h5>Effects, failures and uncertainty</h5>
										<pre>{JSON.stringify(result().snapshot.effects, null, 2)}</pre>
										<h5>Recorded path events</h5>
										<pre aria-label="Recorded path events">{JSON.stringify(result().events, null, 2)}</pre>
										<Button
											disabled={result().events.length < 500}
											onClick={() => void props.state.perform(() => inspect(result().events.at(-1)?.sequence ?? 0))}
										>
											Next retained event page
										</Button>
									</Disclosure>
								</div>
							</section>
						)}
					</Match>
				</Switch>
			</div>
		</section>
	);
}
