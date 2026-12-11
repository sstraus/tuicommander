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
	const upcoming = () => props.item.upcoming_run_ms ?? (props.item.next_run_ms == null ? [] : [props.item.next_run_ms]);
	const last = () => props.item.last_run;
	const status = () => last()?.status ?? props.item.last_status;
	const hasRunError = () => status() === "failed" || status() === "timed_out" || status() === "interrupted";
	const runForDetails = () => (hasRunError() ? last()?.id : undefined);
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
				<Show when={definition().once_local == null && scheduleLabel(definition().cron) !== definition().cron}>
					<code class={s.cron}>{definition().cron}</code>
				</Show>
				<Show
					when={upcoming().length}
					fallback={
						<span>
							{definition().enabled
								? t("automations.noUpcoming", "No upcoming run")
								: t("automations.schedulePaused", "Schedule paused")}
						</span>
					}
				>
					<For each={upcoming()}>
						{(instant, index) => (
							<time dateTime={new Date(instant).toISOString()}>
								{index() === 0
									? t("automations.nextRunAt", "Next: {time}", { time: zonedTime(instant, definition().timezone) })
									: t("automations.thenRunAt", "Then: {time}", { time: zonedTime(instant, definition().timezone) })}
							</time>
						)}
					</For>
				</Show>
				<span>
					{definition().timezone} · {t("automations.outputDestination", "Output: saved run")}
				</span>
				<Show when={status()} fallback={<span>{t("automations.neverRun", "No run recorded")}</span>}>
					{(current) => (
						<strong>
							{t("automations.lastOutcome", "Last:")}{" "}
							{last() ? `${zonedTime(last()!.at_ms, definition().timezone)} · ` : ""}
							{runOutcome(current())}
						</strong>
					)}
				</Show>
				<Show when={hasRunError() && !last()?.reason}>
					<span>{t("automations.reasonUnavailable", "No reason recorded")}</span>
				</Show>
				<Show when={hasRunError() && !runForDetails()}>
					<span>{t("automations.runUnavailable", "Saved run unavailable")}</span>
				</Show>
				<Show when={last()?.reason && last()?.status !== "completed"}>
					<span>{last()?.reason}</span>
				</Show>
				<Show when={last()?.channels.length}>
					<span>
						{t("automations.notifiedVia", "Notified via: {channels}", {
							channels:
								last()
									?.channels.map((channel) =>
										channel === "telegram"
											? "Telegram"
											: channel === "push"
												? t("automations.mobilePush", "Mobile push")
												: t("automations.bell", "In-app bell"),
									)
									.join(", ") ?? "",
						})}
					</span>
				</Show>
			</button>
			<Show when={runForDetails()}>
				{(id) => (
					<Button type="button" disabled={props.disabled} onClick={() => props.onOpenRun(id())}>
						{t("automations.openRun", "Open run")}
					</Button>
				)}
			</Show>
		</div>
	);
}
