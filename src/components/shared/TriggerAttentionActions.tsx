import { createSignal, Show } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import { type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { createAutomationAdapter } from "../AutomationsDialog/transportAdapter";
import { Button } from "../ui/Button";
import s from "./TriggerAttentionActions.module.css";

/** Retry uses Automations' existing Run Now path, on both desktop and phone. */
export function TriggerAttentionActions(props: { item: WaitingItem; class?: string }) {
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
		if (target?.type !== "automation" || running()) return;
		setRunning(true);
		try {
			await createAutomationAdapter(props.item.connectionId ?? undefined).dismissFailure(target.runId);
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
	return (
		<Show when={target()?.type === "automation"}>
			<div class={props.class}>
				<div class={s.row}>
					<span class={s.meta}>
						{t("agentsSection.lastSuccess", "Last success")}: {(() => {
							const value = target();
							return value?.type === "automation" && value.lastSuccessMs != null
								? new Date(value.lastSuccessMs).toLocaleString()
								: t("agentsSection.never", "Never");
						})()}
					</span>
					<span class={s.buttons}>
						<Button
							size="compact"
							disabled={running()}
							aria-label={t("agentsSection.retryNamed", "Retry {name}", { name: props.item.title })}
							onClick={() => void retry()}
						>
							{t("agentsSection.retry", "Retry")}
						</Button>
						<Button
							size="compact"
							variant="ghost"
							disabled={running()}
							aria-label={t("agentsSection.dismissNamed", "Dismiss {name}", { name: props.item.title })}
							onClick={() => void dismiss()}
						>
							{t("agentsSection.dismiss", "Dismiss")}
						</Button>
					</span>
				</div>
			</div>
		</Show>
	);
}
