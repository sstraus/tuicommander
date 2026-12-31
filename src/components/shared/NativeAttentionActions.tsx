import { createEffect, createResource, createSignal, Show, untrack } from "solid-js";
import { invoke } from "../../invoke";
import { acpClient } from "../../services/acpClient";
import { appLogger } from "../../stores/appLogger";
import { type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { isTauri } from "../../transport";
import type { AcpAnswerSource, AcpPendingInteraction } from "../../types/acp";
import { Interactions } from "../AIChatPanel/Interactions";

/** Render the source connection's native request without starting a global chat. */
export function NativeAttentionActions(props: {
	item: WaitingItem;
	source?: AcpAnswerSource;
	class?: string;
	/** The request was read and its card is in the page. */
	onShown?: () => void;
}) {
	const target = () => (props.item.target?.type === "acp" ? props.item.target : undefined);
	const [error, setError] = createSignal("");
	const [pending, setPending] = createSignal(false);
	/** An answered request is over, also while the waiting list that still names it cannot be read. */
	const [answered, setAnswered] = createSignal("");
	const [interactions] = createResource(target, async (binding) => {
		try {
			const requests = await invoke<AcpPendingInteraction[]>("acp_pending_interactions", {
				connectionId: binding.connectionId,
			});
			return requests.filter(
				(request) => request.sessionId === binding.sessionId && request.requestId === binding.requestId,
			);
		} catch (cause) {
			setError(String(cause));
			appLogger.error("app", "Cannot read native attention request", cause);
			return [];
		}
	});
	createEffect(() => {
		if (interactions()?.length) untrack(() => props.onShown?.());
	});
	async function answer(action: (connectionId: string, source: AcpAnswerSource) => Promise<void>) {
		const binding = target();
		if (!binding || pending()) return;
		setPending(true);
		setError("");
		try {
			await action(binding.connectionId, props.source ?? (isTauri() ? "desktop" : "browser"));
			setAnswered(binding.requestId);
			await waitingItemsStore.refresh();
		} catch (cause) {
			setError(String(cause));
			appLogger.error("app", "Cannot answer native attention request", cause);
		} finally {
			setPending(false);
		}
	}
	return (
		<Show when={target() && target()?.requestId !== answered()}>
			<div class={props.class} aria-busy={pending()}>
				<Interactions
					interactions={() => interactions() ?? []}
					onPermission={(id, option) =>
						void answer((connection, source) => acpClient.answerPermission(connection, id, option, source))
					}
					onPermissionDismissed={(id) =>
						void answer((connection, source) => acpClient.cancelPermission(connection, id, source))
					}
					onElicitationAccepted={(id, content) =>
						void answer((connection, source) =>
							acpClient.answerElicitation(connection, id, { action: "accept", content }, source),
						)
					}
					onElicitationDeclined={(id) =>
						void answer((connection, source) =>
							acpClient.answerElicitation(connection, id, { action: "decline" }, source),
						)
					}
					onElicitationCancelled={(id) =>
						void answer((connection, source) =>
							acpClient.answerElicitation(connection, id, { action: "cancel" }, source),
						)
					}
				/>
				<Show when={error()}>
					<p role="alert">{error()}</p>
				</Show>
			</div>
		</Show>
	);
}
