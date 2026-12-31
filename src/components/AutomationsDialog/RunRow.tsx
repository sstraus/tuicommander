import { type JSX, Show } from "solid-js";
import { t } from "../../i18n";
import { Button } from "../ui/Button";
import s from "./AutomationsDialog.module.css";
import type { AutomationRun, RepairTarget } from "./contract";
import { runOutcome } from "./runOutcome";
import { zonedTime } from "./ScheduleFields";

/** A single run presentation for definition history and the all-runs view. */
export function RunRow(props: {
	run: AutomationRun;
	selected?: boolean;
	incident?: boolean;
	busy: boolean;
	onFix: (id: string, target: RepairTarget) => void;
	onView: (run: AutomationRun) => void;
	children?: JSX.Element;
}) {
	const fix = () => repairTarget(props.run);
	return (
		<li class={s.runRow} data-incident={props.incident || undefined} aria-current={props.selected ? "true" : undefined}>
			<div class={s.runIdentity}>
				<strong>{props.run.definition.name}</strong>
				<time>{zonedTime(props.run.created_ms, props.run.definition.timezone)}</time>
				<span class={s.runStatus} data-status={props.run.status}>
					{runOutcome(props.run.status, false)}
				</span>
			</div>
			<span class={s.hint}>{props.run.definition.repository}</span>
			<Show when={props.run.presentation?.cause}>
				<p>{props.run.presentation?.cause}</p>
			</Show>
			<Show when={props.run.presentation?.definition_available === false}>
				<span class={s.hint}>{t("automations.deletedLabel", "Deleted automation · saved history")}</span>
			</Show>
			<Show when={(props.run.failure_count ?? 1) > 1}>
				<span>
					{t("automations.failureCount", "Occurrences")}: {props.run.failure_count}
				</span>
			</Show>
			<div class={s.row}>
				<RunRepairAction {...props} />
				<Show when={fix() !== "output" && fix() !== "session"}>
					<Button type="button" onClick={() => props.onView(props.run)}>
						{t("automations.viewRun", "View run")}
					</Button>
				</Show>
				{props.children}
			</div>
		</li>
	);
}

function repairTarget(run: AutomationRun) {
	return run.presentation?.definition_available === false ? null : run.presentation?.fix;
}

const FIX_TARGET_TEXTS: Record<RepairTarget, () => string> = {
	run_config: () => t("automations.fixTarget.run_config", "Choose an existing run configuration"),
	duration: () => t("automations.fixTarget.duration", "Review the maximum run duration"),
	precheck: () => t("automations.fixTarget.precheck", "Review the prerequisite check"),
	schedule: () => t("automations.fixTarget.schedule", "Review the schedule and catch-up window"),
	output: () => t("automations.fixTarget.output", "Inspect the saved run error and output"),
	session: () => t("automations.fixTarget.session", "Open the owning session or saved output"),
	repository: () => t("automations.fixTarget.repository", "Review the repository and workspace settings"),
};

/** Undefined for a target of a newer daemon that this client does not know. */
function fixTargetText(target: string): string | undefined {
	return Object.hasOwn(FIX_TARGET_TEXTS, target) ? FIX_TARGET_TEXTS[target as RepairTarget]() : undefined;
}

/** Keep cause-targeted repair routing identical in cards and compact history. */
export function RunRepairAction(props: {
	run: AutomationRun;
	busy: boolean;
	compact?: boolean;
	onFix: (id: string, target: RepairTarget) => void;
	onView: (run: AutomationRun) => void;
}) {
	const fix = () => repairTarget(props.run);
	return (
		<Show when={fix()}>
			{(target) => (
				<Button
					type="button"
					variant="primary"
					size={props.compact ? "compact" : "default"}
					wrap
					disabled={props.busy}
					title={fixTargetText(target()) ?? t("automations.fixTarget", "Inspect this failure")}
					onClick={() =>
						target() === "output" || target() === "session"
							? props.onView(props.run)
							: props.onFix(props.run.definition.id, target())
					}
				>
					<svg width="14" height="14" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
						<path d="M10 1a5 5 0 0 0-4.7 6.7L1 12a2.1 2.1 0 0 0 3 3l4.3-4.3A5 5 0 0 0 15 6l-3 3-3-3 3-3V1z" />
					</svg>
					{props.compact ? t("automations.fix", "Fix") : (fixTargetText(target()) ?? t("automations.fix", "Fix"))}
				</Button>
			)}
		</Show>
	);
}
