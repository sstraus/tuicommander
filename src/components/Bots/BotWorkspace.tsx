import { type Component, createEffect, createResource, createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { createVisibilityInterval } from "../../mobile/utils/visibilityInterval";
import { botsUi } from "../../stores/botsUi";
import { handTo } from "../../stores/handTo";
import { Button } from "../ui/Button";
import { BotForm } from "./BotForm";
import { BotsDialog } from "./BotsDialog";
import c from "./BotWorkspace.module.css";
import type { BotWorkspace as Workspace } from "./types";

const SETTING_LABELS: Record<string, () => string> = {
	workspaceRoot: () => t("bots.setting.workspaceRoot", "workspace"),
	executable: () => t("bots.setting.executable", "executable"),
	arguments: () => t("bots.setting.arguments", "arguments"),
	environment: () => t("bots.setting.environment", "environment"),
	model: () => t("bots.setting.model", "model"),
	engagement: () => t("bots.setting.engagement", "engagement (notes folder, boundary, contract)"),
};
const settingLabel = (name: string) => SETTING_LABELS[name]?.() ?? name;

export const BotWorkspace: Component<{ botId: string; visible?: () => boolean; onDeleted?: () => void }> = (props) => {
	createEffect(() => {
		if (props.visible?.() ?? true) botsUi.select(props.botId);
	});
	const [lastWorkspace, setLastWorkspace] = createSignal<Workspace>();
	let loadedBot = "";
	const [workspace, { refetch }] = createResource(
		() => props.botId,
		async (id) => {
			if (loadedBot !== id) {
				loadedBot = id;
				setLastWorkspace(undefined);
			}
			const view = await invoke<Workspace>("bot_workspace", { id });
			if (props.botId === id) setLastWorkspace(view);
			return view;
		},
	);
	const [panel, setPanel] = createSignal<"crew" | "info" | null>(null);
	const [editing, setEditing] = createSignal(false);
	createVisibilityInterval(() => {
		if ((props.visible?.() ?? true) && !workspace.loading) void refetch();
	}, 2000);
	const toggle = (value: "crew" | "info") => setPanel(panel() === value ? null : value);
	return (
		<div class={c.workspace}>
			<Show when={workspace.error}>
				<p role="alert">{String(workspace.error)}</p>
			</Show>
			<Show when={lastWorkspace()}>
				{(view) => (
					<>
						<BotsDialog
							botId={props.botId}
							visible={props.visible}
							onDeleted={props.onDeleted}
							gates={
								<For each={view().gates}>
									{(gate) => (
										<article class={c.gate} aria-label={t("bots.gate", "TUIC gate result")}>
											<strong>
												{t("bots.gate", "TUIC gate result")} · {gate.checkId}
											</strong>
											<pre>{gate.script}</pre>
											<p>
												{t("bots.exitCode", "Exit code")} · {gate.exitCode} · {gate.durationMs} ms
											</p>
											<small>{gate.runId}</small>
										</article>
									)}
								</For>
							}
							onClose={() => {}}
							header={
								<>
									<header class={c.header}>
										<strong class={c.title}>{view().bot.name}</strong>
										<Button variant="ghost" aria-expanded={panel() === "crew"} onClick={() => toggle("crew")}>
											{t("bots.crew", "Crew")} · {view().crew.length}
										</Button>
										<span class={c.chip}>
											{t("bots.triggers", "Triggers")} · {view().triggerHealth}
										</span>
										<span class={c.chip}>
											{t("bots.context", "Context")} · {view().context}
										</span>
										<Button
											variant="ghost"
											shape="icon"
											aria-label={t("bots.info", "Bot information")}
											aria-expanded={panel() === "info"}
											onClick={() => toggle("info")}
										>
											<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
												<path d="M11 10h2v7h-2zm0-4h2v2h-2z" />
												<path
													fill-rule="evenodd"
													d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20ZM4 12a8 8 0 1 1 16 0 8 8 0 0 1-16 0Z"
												/>
											</svg>
										</Button>
									</header>
									<Show when={handTo.state.focused?.botId === props.botId && handTo.state.focused}>
										{(receipt) => (
											<section class={c.popover} aria-label={t("bots.handReceipt", "Hand receipt")}>
												<strong>
													{receipt().reference.id} · {receipt().state}
												</strong>
												<p>{receipt().text}</p>
												<p>{receipt().sourceObject.target}</p>
												<Show when={receipt().sourceObject.error}>
													<p>{receipt().sourceObject.error}</p>
												</Show>
												<Button variant="ghost" onClick={handTo.closeReceipt}>
													{t("bots.closeReceipt", "Close receipt")}
												</Button>
											</section>
										)}
									</Show>
									<Show when={panel() === "info"}>
										<section class={c.popover} aria-label={t("bots.info", "Bot information")}>
											<dl>
												<dt>{t("bots.type", "Type")}</dt>
												<dd>{view().bot.botType}</dd>
												<dt>{t("bots.harness", "Harness")}</dt>
												<dd>{view().bot.harness}</dd>
												<dt>{t("bots.repos", "Repositories")}</dt>
												<dd>
													{view().bot.repositoryScope === "all_registered_read"
														? t("bots.readRepos", "All registered repositories · read")
														: t("bots.writeRepos", "All registered repositories · read and write")}
												</dd>
												<dt>{t("bots.boundary", "Boundary in words")}</dt>
												<dd>{view().bot.boundary || t("bots.noBoundary", "Uses the engagement contract")}</dd>
												<dt>{t("bots.notesFolder", "Notes folder")}</dt>
												<dd>{view().bot.notesFolder}</dd>
												<dt>{t("bots.triggers", "Triggers")}</dt>
												<dd>{view().triggerHealth}</dd>
											</dl>
											<Show when={view().settingsState?.hasLaunchSnapshot && view().settingsState}>
												{(settings) => (
													<Show
														when={settings().comparisonAvailable}
														fallback={
															<p role="status">
																{t(
																	"bots.settingsUnknown",
																	"Cannot compare the saved settings with the running bot. It keeps the settings it started with.",
																)}
															</p>
														}
													>
														<Show
															when={settings().pendingSettings.length > 0}
															fallback={
																<p role="status">
																	{t("bots.settingsCurrent", "The running bot uses the saved settings.")}
																</p>
															}
														>
															<p role="status">
																{t(
																	"bots.settingsPending",
																	"Saved but not active: {fields}. The running bot keeps the settings it started with.",
																	{ fields: settings().pendingSettings.map(settingLabel).join(", ") },
																)}
															</p>
														</Show>
													</Show>
												)}
											</Show>
											<Button onClick={() => setEditing(true)}>{t("common.edit", "Edit")}</Button>
										</section>
									</Show>
									<Show when={panel() === "crew"}>
										<section class={c.popover} aria-label={t("bots.crew", "Crew")}>
											<Show when={view().crew.length} fallback={<p>{t("bots.noCrew", "No child sessions.")}</p>}>
												<ul class={c.crew}>
													<For each={view().crew}>
														{(member) => (
															<li class={c.member}>
																<strong>{member.name}</strong> · {member.state}
																<Show when={member.lost}>
																	<span class={c.lost}> · {t("bots.lost", "lost")}</span>
																</Show>
																<p>{member.intent || t("bots.noIntent", "No intent reported")}</p>
																<Show when={member.workItem}>
																	<p>{member.workItem}</p>
																</Show>
															</li>
														)}
													</For>
												</ul>
											</Show>
											<h4>{t("bots.workflowRuns", "Workflow runs")}</h4>
											<Show when={view().workflowRuns.length} fallback={<p>{t("bots.noRuns", "No workflow runs.")}</p>}>
												<ul class={c.crew}>
													<For each={view().workflowRuns}>
														{(run) => (
															<li class={c.member}>
																{run.title} · {run.status}
																<p>{run.id}</p>
																<Show when={run.workItem}>
																	{(item) => (
																		<p>
																			{item().source} · {item().id}
																		</p>
																	)}
																</Show>
																<ul class={c.crew} aria-label={t("bots.implementers", "Implementers")}>
																	<For each={run.implementers}>
																		{(worker) => (
																			<li class={c.member}>
																				{worker.name} · {worker.status}
																			</li>
																		)}
																	</For>
																</ul>
															</li>
														)}
													</For>
												</ul>
											</Show>
										</section>
									</Show>
								</>
							}
						/>
						<Show when={editing()}>
							<BotForm
								bot={view().bot}
								launched={view().settingsState?.hasLaunchSnapshot}
								onClose={() => setEditing(false)}
								onSaved={() => void refetch()}
							/>
						</Show>
					</>
				)}
			</Show>
		</div>
	);
};
