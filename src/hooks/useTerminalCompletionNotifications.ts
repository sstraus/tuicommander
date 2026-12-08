import { onCleanup } from "solid-js";
import { listen } from "../invoke";
import { appLogger } from "../stores/appLogger";
import { notificationsStore } from "../stores/notifications";
import { terminalsStore } from "../stores/terminals";
import { onSessionCompletion } from "./useAgentPolling";

const WAKE_GRACE_MS = 15_000;

/** Delivers backend completion receipts: sound, unseen mark and wake suppression.
 *  The history row is written by the backend with the receipt (bell timeline). */
export function useTerminalCompletionNotifications(): void {
	let lastWakeAt = 0;

	let unlistenWake: (() => void) | undefined;
	listen<number>("system-wake", () => {
		lastWakeAt = Date.now();
		appLogger.debug("terminal", "[Notify] system-wake — suppressing completions for grace window");
	}).then((unlisten) => {
		unlistenWake = unlisten;
	});
	onCleanup(() => unlistenWake?.());

	// The backend decides what a completed work cycle is (#3281-3a0d); this hook
	// only delivers each receipt: not for the tab in view, not in the wake grace.
	const unsubscribeCompletion = onSessionCompletion((id, completion) => {
		if (terminalsStore.state.activeId === id) return;
		if (Date.now() - lastWakeAt < WAKE_GRACE_MS) {
			appLogger.debug("terminal", `[Notify] ${id} completion SUPPRESSED — within wake grace window`);
			return;
		}
		const terminal = terminalsStore.get(id);
		if (!terminal) return;
		const seconds = Math.round(completion.duration_ms / 1000);
		appLogger.info("terminal", `[Notify] ${id} completion — busy for ${seconds}s then idle`);
		terminalsStore.update(id, { activity: true, unseen: true });
		if (completion.muted) {
			appLogger.debug("terminal", `[Notify] ${id} completion chime muted — orchestrated (remote) session`);
		} else {
			notificationsStore.playCompletion(id);
		}
	});

	onCleanup(unsubscribeCompletion);
}
