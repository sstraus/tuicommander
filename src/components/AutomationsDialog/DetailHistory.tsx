import { createSignal, For, Show } from "solid-js";
import { t } from "../../i18n";
import type { AutomationsStore } from "../../stores/automations";
import { Button } from "../ui/Button";
import { Disclosure } from "../ui/Disclosure";
import s from "./AutomationsDialog.module.css";
import type { AutomationRun, RepairTarget } from "./contract";
import { RunRepairAction, RunRow } from "./RunRow";
import { focusAutomationRun, RunOutput } from "./RunsView";
import { runOutcome } from "./runOutcome";
import { zonedTime } from "./ScheduleFields";

export function DetailHistory(props: {
	store: AutomationsStore;
	connectionId?: string;
	onNavigate: () => void;
	onFix: (id: string, target: RepairTarget) => void;
}) {
	const [viewed, setSelected] = createSignal<AutomationRun>();
	const selected = () => {
		const run = viewed();
		return run && props.store.runs().some((item) => item.id === run.id) ? run : props.store.openedRun();
	};
	const view = (run: AutomationRun) => {
		if (focusAutomationRun(run, props.connectionId)) props.onNavigate();
		else {
			setSelected(run);
			void props.store
				.run(run.id)
				.then((whole) => setSelected((current) => (current?.id === run.id ? whole : current)))
				.catch(() => undefined);
		}
	};
	const incident = () => {
		const run = props.store.runs()[0];
		return run && ["failed", "timed_out", "needs_you", "interrupted", "unknown"].includes(run.status) ? run : undefined;
	};
	return (
		<section class={s.history} aria-label={t("automations.history", "Recent runs")}>
			<Show when={incident()}>
				{(run) => (
					<ol class={s.incidentList}>
						<RunRow run={run()} incident busy={props.store.busy()} onFix={props.onFix} onView={view}>
							<Disclosure summary={t("automations.technicalDetails", "Technical details")}>
								<RunOutput run={run()} />
							</Disclosure>
						</RunRow>
					</ol>
				)}
			</Show>
			<div class={s.row}>
				<h3>{t("automations.history", "Recent runs")}</h3>
				<Button type="button" disabled={props.store.historyLoading()} onClick={() => void props.store.loadHistory()}>
					{t("automations.refreshHistory", "Refresh history")}
				</Button>
			</div>
			<Show when={props.store.historyLoading()}>
				<p role="status">{t("automations.loadingHistory", "Loading history…")}</p>
			</Show>
			<Show when={!props.store.historyLoading() && props.store.runs().length === 0}>
				<p class={s.hint}>{t("automations.noRuns", "No recent runs.")}</p>
			</Show>
			<Show when={props.store.runs().length > 0}>
				<table class={s.runTable} aria-label={t("automations.history", "Recent runs")}>
					<tbody>
						<For each={props.store.runs()}>
							{(run) => (
								<tr aria-current={run.id === selected()?.id ? "true" : undefined} data-status={run.status}>
									<th scope="row">
										<strong class={s.historyRunName}>{run.definition.name}</strong>
										<span class={s.runStatus} data-status={run.status}>
											{runOutcome(run.status, false)}
										</span>
									</th>
									<td>{run.presentation?.cause}</td>
									<td>
										<time>{zonedTime(run.created_ms, run.definition.timezone)}</time>
									</td>
									<td>
										<div class={s.historyActions}>
											<RunRepairAction run={run} compact busy={props.store.busy()} onFix={props.onFix} onView={view} />
											<Button size="compact" variant="ghost" onClick={() => view(run)}>
												{t("automations.viewRun", "View run")}
											</Button>
										</div>
									</td>
								</tr>
							)}
						</For>
					</tbody>
				</table>
			</Show>
			<Show when={selected()}>
				<RunOutput run={selected()!} />
			</Show>
		</section>
	);
}
