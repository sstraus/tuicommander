import { createEffect, createResource, createSignal, For, onCleanup, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import type { AgentHealth } from "../../stores/waitingItems";
import { subscribeEvents } from "../../transport";
import { formatRelativeTime } from "../../utils/time";
import { runOutcome } from "../AutomationsDialog/runOutcome";
import { automationAdapter } from "../AutomationsDialog/transportAdapter";
import { Button } from "../ui/Button";
import s from "./ActivityDashboard.module.css";

/** A collapsed summary, not a second activity feed above the terminal list. */
export function ActivityAlerts(props: {
	active: boolean;
	revision?: number;
	agents: AgentHealth[];
	canOpenSession: (sessionId: string, connectionId: string | null) => boolean;
	onOpenSession: (sessionId: string, connectionId: string | null) => void;
	onOpenRun: (id: string) => void;
}) {
	const [expanded, setExpanded] = createSignal(false);
	const [runs, { refetch }] = createResource(
		() => props.active && (props.revision ?? 0) + 1,
		async () => {
			try {
				return await automationAdapter.activityAlerts();
			} catch (error) {
				appLogger.warn("panel", "Could not read automation alerts", error);
				return null;
			}
		},
	);
	createEffect(() => {
		if (!props.active) return;
		const reload = () => {
			void refetch();
		};
		const unlisten = subscribeEvents({ "automation-run-changed": reload }, { onResync: reload });
		onCleanup(() => {
			void unlisten.then((stop) => stop()).catch(() => undefined);
		});
	});
	const count = () => props.agents.length + (runs()?.length ?? 0);
	return (
		<>
			<Show when={count() > 0}>
				<section class={s.alertStrip} aria-label={t("activity.alerts", "Actionable alerts")}>
					<Button
						variant="ghost"
						class={s.alertToggle}
						aria-expanded={expanded()}
						onClick={() => setExpanded(!expanded())}
					>
						<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
							<path d="M7 2h2v7H7zm0 9h2v2H7z" />
						</svg>
						<span class={s.alertSummary}>
							<Show when={props.agents.length}>
								{props.agents.length === 1
									? t("activity.blockedAgent", "1 agent blocked")
									: t("activity.blockedAgents", "{count} agents blocked", { count: String(props.agents.length) })}
							</Show>
							<Show when={props.agents.length && runs()?.length}>{" · "}</Show>
							<Show when={runs()?.length}>
								{runs()?.length === 1
									? t("activity.failedRun24h", "1 automation failed · last 24h")
									: t("activity.failedRuns24h", "{count} automations failed · last 24h", {
											count: String(runs()?.length ?? 0),
										})}
							</Show>
						</span>
						<span class={s.alertChevron} aria-hidden="true">
							<svg width="12" height="12" viewBox="0 0 16 16" fill="currentColor">
								<path d={expanded() ? "m3 10 5-5 5 5-1 1-4-4-4 4z" : "m3 6 1-1 4 4 4-4 1 1-5 5z"} />
							</svg>
						</span>
					</Button>
					<Show when={expanded()}>
						<div class={s.alertDetails}>
							<For each={props.agents}>
								{(agent) => (
									<div class={s.alertLine}>
										<span class={s.alertText} title={agent.reason}>
											{agent.name} · {agent.kind} · {agent.reason}
										</span>
										<Show
											when={props.canOpenSession(agent.sessionId, agent.connectionId)}
											fallback={
												<span class={s.alertUnavailable}>
													{t("activity.sessionUnavailable", "Session unavailable")}
												</span>
											}
										>
											<Button size="compact" onClick={() => props.onOpenSession(agent.sessionId, agent.connectionId)}>
												{t("activity.goToSession", "Go to session")}
											</Button>
										</Show>
									</div>
								)}
							</For>
							<For each={runs()}>
								{(run) => (
									<div class={s.alertLine}>
										<span class={s.alertText} title={`${run.name} · ${runOutcome(run.status)}`}>
											{run.name} · {runOutcome(run.status)} · {formatRelativeTime(run.at_ms)}
										</span>
										<Button size="compact" onClick={() => props.onOpenRun(run.id)}>
											{t("activity.openRun", "Open run")}
										</Button>
									</div>
								)}
							</For>
						</div>
					</Show>
				</section>
			</Show>
			<Show when={runs() === null}>
				<div class={s.alertUnavailable} role="status">
					{t("activity.runsUnavailable", "Automation activity unavailable")}
				</div>
			</Show>
		</>
	);
}
