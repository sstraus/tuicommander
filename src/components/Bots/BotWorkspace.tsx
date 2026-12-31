import { type Component, createEffect, createResource, createSignal, For, type JSX, onCleanup, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { MobileBotHeader } from "../../mobile/components/MobileBotHeader";
import { createVisibilityInterval } from "../../mobile/utils/visibilityInterval";
import { botsUi } from "../../stores/botsUi";
import { handTo } from "../../stores/handTo";
import { waitingItemsStore } from "../../stores/waitingItems";
import chatStyles from "../AIChatPanel/AIChatPanel.module.css";
import { Button } from "../ui/Button";
import { BotForm } from "./BotForm";
import { BotsDialog } from "./BotsDialog";
import c from "./BotWorkspace.module.css";
import { HandReceipt } from "./HandReceipt";
import type { BotProblem, BotWorkspace as Workspace } from "./types";

const SETTING_LABELS: Record<string, () => string> = {
	agent: () => t("bots.harness", "Harness"),
	workspaceRoot: () => t("bots.setting.workspaceRoot", "working folder"),
	executable: () => t("bots.setting.executable", "executable"),
	arguments: () => t("bots.setting.arguments", "arguments"),
	environment: () => t("bots.setting.environment", "environment"),
	model: () => t("bots.setting.model", "model"),
	permissionMode: () => t("bots.setting.permissionMode", "permissions"),
	engagement: () => t("bots.setting.engagement", "engagement (notes folder, boundary, contract)"),
};
const settingLabel = (name: string) => SETTING_LABELS[name]?.() ?? name;
/** These always change with the harness, so its own text covers them. */
const PROGRAM_SETTINGS = ["agent", "executable", "arguments", "environment", "model"];
const pendingText = (pending: string[], paused: boolean) => {
	const labels = (names: string[]) => names.map(settingLabel).join(", ");
	if (!pending.includes("agent"))
		return t(
			"bots.settingsPending",
			"Saved but not active: {fields}. Changes apply at the next bot process start, including after a TUIC restart. The conversation resumes.",
			{ fields: labels(pending) },
		);
	const others = pending.filter((name) => !PROGRAM_SETTINGS.includes(name));
	if (others.length) {
		const fields = { fields: labels(["agent", ...others]) };
		return paused
			? t(
					"bots.programAndSettingsPendingPaused",
					"Saved but not active: {fields}. When you resume the bot, it starts a new session with the new program.",
					fields,
				)
			: t(
					"bots.programAndSettingsPending",
					"Saved but not active: {fields}. When the current turn ends, the bot starts a new session with the new program.",
					fields,
				);
	}
	return paused
		? t("bots.programPendingPaused", "When you resume the bot, it starts a new session with the new program.")
		: t("bots.programPending", "When the current turn ends, the bot starts a new session with the new program.");
};

/** The short state in the header; the conversation shows the reason. */
const problemLabel = (problem: BotProblem) =>
	problem.missing ? t("bots.cannotStart", "Cannot start") : t("agentsSection.waiting.bot", "needs attention");

export const BotWorkspace: Component<{
	botId: string;
	visible?: () => boolean;
	onDeleted?: () => void;
	onMobileBack?: () => void;
	/** The Needs you chip of the phone header. */
	mobileNeedsYou?: JSX.Element;
}> = (props) => {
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
	if (props.onMobileBack) onCleanup(waitingItemsStore.retain());
	const status = () => waitingItemsStore.snapshot()?.bots?.find((row) => row.id === props.botId)?.status;
	const [panel, setPanel] = createSignal<"crew" | "info" | null>(null);
	const [editing, setEditing] = createSignal(false);
	createVisibilityInterval(() => {
		if ((props.visible?.() ?? true) && !workspace.loading) void refetch();
	}, 2000);
	const toggle = (value: "crew" | "info") => setPanel(panel() === value ? null : value);
	return (
		<div class={c.workspace}>
			<Show when={props.onMobileBack && !lastWorkspace()}>
				<MobileBotHeader
					status={status()}
					onBack={() => props.onMobileBack?.()}
					onInfo={() => {}}
					needsYou={props.mobileNeedsYou}
				/>
			</Show>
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
							onSettings={() => setEditing(true)}
							compactMenu={
								props.onMobileBack
									? {
											items: [
												{ id: "info", label: t("bots.info", "Bot information") },
												{ id: "crew", label: `${t("bots.crew", "Crew")} · ${view().crew.length}` },
												{
													id: "trigger-state",
													label: `${t("bots.triggers", "Triggers")} · ${view().triggerHealth}`,
													disabled: true,
												},
												{ id: "context", label: `${t("bots.context", "Context")} · ${view().context}`, disabled: true },
											],
											onSelect: (id) => {
												if (id === "info" || id === "crew") toggle(id);
											},
										}
									: undefined
							}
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
							header={(menu) => (
								<>
									<Show
										when={props.onMobileBack}
										fallback={
											<header
												class={chatStyles.tidyHeader}
												data-toast-placement={(props.visible?.() ?? true) ? "below-header" : undefined}
											>
												<strong class={c.title}>{view().bot.name}</strong>
												<span class={c.facts}>
													{view().bot.botType === "architect"
														? t("bots.architect", "Architect")
														: t("bots.orchestrator", "Orchestrator")}{" "}
													·{" "}
													<Show
														when={view().problem}
														fallback={
															<>
																{t("bots.triggers", "Triggers")} · {view().triggerHealth} ·{" "}
																{t("bots.context", "Context")} · {view().context}
															</>
														}
													>
														{(problem) => problemLabel(problem())}
													</Show>
												</span>
												<Button
													variant="ghost"
													aria-label={`${t("bots.crew", "Crew")} · ${view().crew.length}`}
													title={t("bots.crew", "Crew")}
													aria-expanded={panel() === "crew"}
													onClick={() => toggle("crew")}
												>
													<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
														<path d="M6 2a3 3 0 1 0 0 6 3 3 0 0 0 0-6Zm5 1a2 2 0 1 0 0 4 2 2 0 0 0 0-4ZM1 13a5 5 0 0 1 10 0v1H1v-1Zm11.5 1v-1a6.5 6.5 0 0 0-1.1-3.6A4 4 0 0 1 15 13v1h-2.5Z" />
													</svg>
													{view().crew.length}
												</Button>
												{menu}
												<Button
													variant="ghost"
													shape="icon"
													aria-label={t("bots.info", "Bot information")}
													aria-expanded={panel() === "info"}
													onClick={() => toggle("info")}
												>
													<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
														<path d="M11 10h2v7h-2zm0-4h2v2h-2z" />
														<path
															fill-rule="evenodd"
															d="M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20ZM4 12a8 8 0 1 1 16 0 8 8 0 0 1-16 0Z"
														/>
													</svg>
												</Button>
											</header>
										}
									>
										<MobileBotHeader
											view={view()}
											status={status()}
											onBack={() => props.onMobileBack?.()}
											onInfo={() => toggle("info")}
											menu={menu}
											needsYou={props.mobileNeedsYou}
										/>
									</Show>
									<div class={c.decisions}>
										<Show when={view().pendingHands.length > 0}>
											<div class={c.pendingHands} aria-label={t("bots.pendingHands", "Unfinished hands")}>
												<span>{t("bots.pendingHands", "Unfinished hands")}</span>
												<For each={view().pendingHands}>
													{(receipt) => (
														<Button size="compact" variant="ghost" onClick={() => handTo.open(receipt)}>
															{receipt.reference.id} · {receipt.state}
															<Show when={receipt.sourceObject.error}>{(reason) => <> · {reason()}</>}</Show>
														</Button>
													)}
												</For>
											</div>
										</Show>
										<Show when={handTo.state.focused?.botId === props.botId && handTo.state.focused}>
											{(receipt) => <HandReceipt receipt={receipt()} revision={view()} />}
										</Show>
									</div>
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
															<p role="status">{pendingText(settings().pendingSettings, view().bot.triggersPaused)}</p>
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
							)}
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
