import { For, Show } from "solid-js";
import { t } from "../../i18n";
import { pathBasename } from "../../utils/pathUtils";
import { Button } from "../ui/Button";
import s from "./AutomationsDialog.module.css";
import type { AutomationListItem } from "./contract";
import { runOutcome } from "./runOutcome";
import { zonedTime } from "./ScheduleFields";
import { scheduleLabel } from "./scheduleLabel";

export function AutomationCard(props: {
	item: AutomationListItem;
	selected: boolean;
	disabled: boolean;
	onSelect: () => void;
	onOpenRun: (id: string) => void;
}) {
	const definition = () => props.item.definition;
	return (
		<div class={s.itemGroup}>
			<button
				data-control-layout="card"
				type="button"
				disabled={props.disabled}
				class={s.item}
				aria-pressed={props.selected}
				onClick={props.onSelect}
			>
				<span class={s.itemTitle}>
					<span>{definition().name}</span>
					<small class={s.badge} data-enabled={definition().enabled}>
						{definition().enabled ? t("automations.active", "Active") : t("automations.paused", "Paused")}
					</small>
				</span>
				<span class={s.repository} title={definition().repository}>
					{pathBasename(definition().repository.replace(/[\\/]+$/, "")) || definition().repository}
				</span>
				<span class={s.schedule}>
					{definition().once_local != null
						? `${t("automations.once", "Once")} ${definition().once_local}`
						: scheduleLabel(definition().cron)}
				</span>
				<Show when={props.item.next_run_ms != null}>
					<time>
						{t("automations.nextRunAt", "Next: {time}", {
							time: zonedTime(props.item.next_run_ms!, definition().timezone),
						})}
					</time>
				</Show>
				<Show when={props.item.run_config_error}>
					<span class={s.error}>{t("automations.configUnavailable", "Saved run configuration unavailable")}</span>
				</Show>
				<Show when={props.item.last_run?.presentation?.cause}>
					<span>{props.item.last_run?.presentation?.cause}</span>
				</Show>
				<div
					class={s.outcomeStrip}
					aria-label={t("automations.recentOutcomes", "Last seven recorded outcomes, newest first")}
				>
					<For each={props.item.recent_statuses ?? []}>
						{(status) => (
							<span
								data-status={status}
								role="img"
								aria-label={runOutcome(status, false)}
								title={runOutcome(status, false)}
							/>
						)}
					</For>
				</div>
				<Show when={!props.item.last_status}>
					<span>{t("automations.neverRun", "No run recorded")}</span>
				</Show>
			</button>
			<Show when={props.item.last_run && (props.item.health === "attention" || props.item.health === "overdue")}>
				<Button type="button" disabled={props.disabled} onClick={() => props.onOpenRun(props.item.last_run!.id)}>
					{t("automations.openRun", "Open run")}
				</Button>
			</Show>
		</div>
	);
}
