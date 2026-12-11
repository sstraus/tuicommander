import { storiesUi } from "../stores/storiesUi";
import { isFabbricaId, openFabbricaConsole, type WaitingItem } from "../stores/waitingItems";

/** Open the item's source: the story for a manual check, the Fabbrica console for a Fabbrica item. */
export function revealWaitingItem(item: WaitingItem): void {
	if (isFabbricaId(item.id)) {
		openFabbricaConsole();
		return;
	}
	storiesUi.reveal({
		project: item.project,
		...(item.connectionId === undefined ? {} : { connectionId: item.connectionId }),
		planId: item.planId,
		storyId: item.story?.id ?? null,
	});
}
