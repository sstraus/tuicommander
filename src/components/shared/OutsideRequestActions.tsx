import { createSignal } from "solid-js";
import { t } from "../../i18n";
import { appLogger } from "../../stores/appLogger";
import { toastsStore } from "../../stores/toasts";
import { answerOutsideRequest, type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { Button } from "../ui/Button";

/** The same answer path for desktop and mobile outside requests. */
export function OutsideRequestActions(props: {
	item: WaitingItem;
	class?: string;
	/** Buttons in the form size, for a finger. */
	inSheet?: boolean;
}) {
	const [answering, setAnswering] = createSignal(false);
	async function answer(decision: "accept" | "decline") {
		if (answering()) return;
		setAnswering(true);
		try {
			await answerOutsideRequest(props.item, decision);
			void waitingItemsStore.refresh();
		} catch (error) {
			appLogger.warn("panel", "Could not answer the outside request", error);
			toastsStore.add(
				t("agentsSection.answerFailed", "Could not answer the outside request"),
				props.item.title,
				"error",
				true,
			);
			setAnswering(false);
		}
	}
	return (
		<div class={props.class} role="group" aria-label={`Answer: ${props.item.title}`}>
			<Button size={props.inSheet ? "default" : "compact"} disabled={answering()} onClick={() => void answer("accept")}>
				{t("agentsSection.accept", "Accept")}
			</Button>
			<Button
				size={props.inSheet ? "default" : "compact"}
				disabled={answering()}
				onClick={() => void answer("decline")}
			>
				{t("agentsSection.decline", "Decline")}
			</Button>
		</div>
	);
}
