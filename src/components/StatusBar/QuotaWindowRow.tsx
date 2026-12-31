import { createMemo, Show } from "solid-js";
import { t } from "../../i18n";
import { type QuotaWindowReading, quotaWindowPace } from "../../stores/providerQuota";
import { formatUsageTime } from "../../utils/sessionUsageFormatting";
import { formatTimeUntil } from "../../utils/time";
import s from "./StatusBar.module.css";

/** One quota row presenter for the desktop inventory and the phone session menu. */
export function QuotaWindowRow(props: { window: QuotaWindowReading; label: string; now: number }) {
	const reading = createMemo(() => quotaWindowPace(props.window, props.now));
	const resetAt = () => (props.window.resets_at ? Date.parse(props.window.resets_at) : Number.NaN);
	const absolute = () => (props.window.resets_at ? formatUsageTime(props.window.resets_at) : null);
	const tooltip = () => {
		const value = reading();
		if (value.left === null) return undefined;
		const left = t("statusBar.quotaLeft", "{percent}% left", { percent: String(Math.round(value.left)) });
		if (value.pace === null) return left;
		const forecast =
			value.pace <= 1
				? t("statusBar.quotaPaceLasts", "At this pace it lasts until the reset")
				: t("statusBar.quotaPaceRunsOut", "At this pace it runs out in {time}, {early} before the reset", {
						time: formatTimeUntil(value.runsOutInMs ?? 0),
						early: formatTimeUntil(value.beforeResetMs ?? 0),
					});
		return `${left}\n${forecast}`;
	};
	const until = () => {
		if (!Number.isFinite(resetAt())) return "";
		const delta = resetAt() - props.now;
		return delta < 0
			? t("statusBar.quotaResetPassed", "reset {time} ago", { time: formatTimeUntil(-delta) })
			: t("statusBar.quotaResetIn", "in {time}", { time: formatTimeUntil(delta) });
	};
	return (
		<div class={s.quotaWindow} data-level={reading().level}>
			<span class={s.quotaLabel} title={props.label}>
				{props.label}
			</span>
			<div class={s.quotaTrack} aria-hidden="true">
				<span class={s.quotaFill} style={{ width: `${reading().left ?? 0}%` }} />
				<Show when={reading().idealLeft !== null}>
					<span class={s.quotaTick} style={{ left: `${reading().idealLeft}%` }} />
				</Show>
			</div>
			<span class={s.quotaPercent} title={tooltip()} aria-label={tooltip()}>
				{reading().left === null ? "—" : `${Math.round(reading().left ?? 0)}%`}
			</span>
			<span
				class={s.quotaUntil}
				title={absolute() ? t("statusBar.quotaReset", "Resets {time}", { time: absolute()! }) : undefined}
			>
				{until()}
			</span>
		</div>
	);
}
