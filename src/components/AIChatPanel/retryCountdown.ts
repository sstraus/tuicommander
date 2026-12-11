import { type Accessor, createEffect, createSignal, onCleanup } from "solid-js";
import type { AcpProviderRetry } from "../../stores/acpTranscript";

/** The status line, built from the structured wait so a reworded provider text cannot break the countdown. */
function statusLine(status: AcpProviderRetry, seconds: number): string {
	if (status.attempt === undefined || status.cause === undefined) return status.text;
	const reason = status.capacity ? "provider at capacity" : "connection problem";
	const when = seconds > 0 ? `retrying in ${seconds}s` : "retrying now";
	const attempt = status.limit === undefined ? `${status.attempt}` : `${status.attempt}/${status.limit}`;
	return `${status.cause} — ${reason}, ${when} (attempt ${attempt})`;
}

/** One presentation timer for the selected conversation, owned by the panel. */
export function createRetryCountdown(retry: Accessor<AcpProviderRetry | null>): Accessor<string | null> {
	const [text, setText] = createSignal<string | null>(null);
	createEffect(() => {
		const status = retry();
		if (!status || status.retryAt === undefined) {
			setText(status?.text ?? null);
			return;
		}
		const deadline = status.retryAt;
		const update = () => {
			const seconds = Math.max(0, Math.ceil((deadline - Date.now()) / 1000));
			setText(statusLine(status, seconds));
			return seconds;
		};
		if (update() === 0) return;
		const timer = setInterval(() => {
			if (update() === 0) clearInterval(timer);
		}, 1000);
		onCleanup(() => clearInterval(timer));
	});
	return text;
}
