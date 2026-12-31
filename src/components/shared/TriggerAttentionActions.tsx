import { createSignal, type JSX, Show } from "solid-js";
import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import { type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { formatRelativeTime } from "../../utils/time";
import { createAutomationAdapter } from "../AutomationsDialog/transportAdapter";
import { Button } from "../ui/Button";
import { CloseIcon } from "../ui/CloseIcon";
import s from "./TriggerAttentionActions.module.css";

/** A failed automation run, or a workflow run that ended badly, stays until Dismiss. */
export const isDismissible = (item: WaitingItem) =>
	item.target?.type === "automation" || item.options.some((option) => option.id === "dismiss");

/**
 * Actions of a failed automation run and of a workflow run that ended badly. Retry uses
 * Automations' existing Run Now path. On the desktop, Dismiss takes no space: the positioned
 * row that holds this component has `data-dismiss-row`, shows a small mark at rest and the
 * button while the pointer or the keyboard focus is on it.
 */
export function TriggerAttentionActions(props: {
	item: WaitingItem;
	class?: string;
	/** Shown beside the buttons instead of the last success. */
	meta?: JSX.Element;
	/** Buttons in the form size and a permanent Dismiss mark, for a finger. */
	inSheet?: boolean;
}) {
	const [running, setRunning] = createSignal(false);
	async function retry() {
		const target = props.item.target;
		if (target?.type !== "automation" || running()) return;
		setRunning(true);
		try {
			await createAutomationAdapter(props.item.connectionId ?? undefined).runNow(target.automationId);
			await waitingItemsStore.refresh();
		} catch (error) {
			appLogger.warn("panel", "Could not retry the trigger", error);
			toastsStore.add(t("agentsSection.retryFailed", "Could not retry the trigger"), props.item.title, "error", true);
		} finally {
			setRunning(false);
		}
	}
	async function dismiss() {
		const target = props.item.target;
		if ((target?.type !== "automation" && target?.type !== "workflow") || running()) return;
		setRunning(true);
		try {
			if (target.type === "automation")
				await createAutomationAdapter(props.item.connectionId ?? undefined).dismissFailure(target.runId);
			else
				await invoke("workflow_neutral_action", {
					project: props.item.project,
					action: { action: "dismiss_ended_run", run_id: target.runId },
				});
			await waitingItemsStore.refresh();
		} catch (error) {
			appLogger.warn("panel", "Could not dismiss the trigger failure", error);
			toastsStore.add(
				t("agentsSection.dismissFailed", "Could not dismiss the failure"),
				props.item.title,
				"error",
				true,
			);
		} finally {
			setRunning(false);
		}
	}
	const target = () => props.item.target;
	const automation = () => target()?.type === "automation";
	const lastSuccess = () => {
		const value = target();
		return value?.type === "automation" ? value.lastSuccessMs : undefined;
	};
	const dismissLabel = () => t("agentsSection.dismissNamed", "Dismiss {name}", { name: props.item.title });
	return (
		<Show when={isDismissible(props.item)}>
			<Show when={!props.inSheet}>
				<span class={s.dismiss}>
					<span class={s.mark}>
						<CloseIcon size={10} />
					</span>
					<span class={s.word}>
						<Button size="compact" disabled={running()} aria-label={dismissLabel()} onClick={() => void dismiss()}>
							{t("agentsSection.dismiss", "Dismiss")}
						</Button>
					</span>
				</span>
			</Show>
			<Show when={automation() || props.inSheet}>
				<div class={props.class}>
					<div class={s.row}>
						<Show
							when={props.meta}
							fallback={
								<span
									class={s.meta}
									data-tooltip={lastSuccess() ? new Date(lastSuccess()!).toLocaleString() : undefined}
								>
									{t("agentsSection.lastSuccess", "Last success")}:{" "}
									{lastSuccess() ? formatRelativeTime(lastSuccess()) : t("agentsSection.never", "Never")}
								</span>
							}
						>
							{props.meta}
						</Show>
						<Show when={automation()}>
							<Button
								size={props.inSheet ? "default" : "compact"}
								disabled={running()}
								aria-label={t("agentsSection.retryNamed", "Retry {name}", { name: props.item.title })}
								onClick={() => void retry()}
							>
								{t("agentsSection.retry", "Retry")}
							</Button>
						</Show>
						<Show when={props.inSheet}>
							<span class={s.touch}>
								<Button
									shape="icon"
									variant="ghost"
									disabled={running()}
									aria-label={dismissLabel()}
									onClick={() => void dismiss()}
								>
									<CloseIcon size={12} />
								</Button>
							</span>
						</Show>
					</div>
				</div>
			</Show>
		</Show>
	);
}
