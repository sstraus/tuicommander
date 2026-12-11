import { createEffect, createResource, For, onCleanup, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { automationsUi } from "../../stores/automations";
import { subscribeEvents } from "../../transport";
import { runOutcome } from "../AutomationsDialog/runOutcome";
import { automationAdapter } from "../AutomationsDialog/transportAdapter";
import { Button } from "../ui/Button";
import layout from "./ActivityDashboard.module.css";
import s from "./AgentHealthView.module.css";

export function AutomationActivity(props: {
	active: boolean;
	revision?: number;
	onOpenRun?: (id: string) => void;
	onHasRows?: (visible: boolean) => void;
}) {
	const [runs, { refetch }] = createResource(
		() => props.active && (props.revision ?? 0) + 1,
		async () => {
			try {
				return await automationAdapter.history(undefined, 0, 10);
			} catch (error) {
				appLogger.warn("panel", "Could not read recent runs", error);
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
	createEffect(() => props.onHasRows?.(Boolean(runs()?.length) || runs() === null));
	const open = (id: string) => {
		if (props.onOpenRun) props.onOpenRun(id);
		else automationsUi.openRun(id, { connectionId: undefined });
	};
	return (
		<Show when={runs() === null || runs()?.length}>
			<section class={s.health} aria-label={t("activity.automationRuns", "Recent automation runs")}>
				<div class={s.heading}>
					<h4>{t("activity.automationRuns", "Recent automation runs")}</h4>
				</div>
				<Show when={runs() === null}>
					<p>{t("activity.runsUnavailable", "Automation activity unavailable")}</p>
				</Show>
				<For each={runs()}>
					{(run) => (
						<article class={s.item}>
							<strong>{run.definition.name}</strong>
							<p>
								{run.trigger.kind === "scheduled"
									? t("activity.scheduledRun", "Scheduled automation")
									: t("activity.manualRun", "Manually started automation")}{" "}
								· {runOutcome(run.status)}
							</p>
							<Show when={run.reason && run.status !== "completed"}>
								<p>{run.reason}</p>
							</Show>
							<div class={layout.continueRow}>
								<Button size="compact" onClick={() => open(run.id)}>
									{t("activity.continueHere", "Continue here")}
								</Button>
							</div>
						</article>
					)}
				</For>
			</section>
		</Show>
	);
}
