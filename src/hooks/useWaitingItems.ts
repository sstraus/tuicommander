import { aiChatRequestNavigation } from "../stores/aiChatRequestNavigation";
import { automationsUi } from "../stores/automations";
import { storiesUi } from "../stores/storiesUi";
import { isFabbricaId, openFabbricaConsole, type WaitingItem } from "../stores/waitingItems";
import { workflowsUi } from "../stores/workflowsUi";

/** Open the item's source: the story for a manual check, the Fabbrica console for a Fabbrica item. */
export function revealWaitingItem(item: WaitingItem, options: { mobile?: boolean } = {}): void {
	const target = item.target;
	if (target?.type === "question") return;
	if (target?.type === "acp") {
		if (options.mobile) {
			location.assign(`/mobile?${new URLSearchParams({ session: target.sessionId, request: target.requestId })}`);
		} else aiChatRequestNavigation.open(target.sessionId, target.requestId);
		return;
	}
	if (target?.type === "workflow") {
		workflowsUi.openRun(item.project, target.runId);
		return;
	}
	if (target?.type === "automation") {
		automationsUi.openRun(target.runId);
		return;
	}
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
