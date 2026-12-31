import { aiChatRequestNavigation } from "../stores/aiChatRequestNavigation";
import { automationsUi } from "../stores/automations";
import { mdTabsStore } from "../stores/mdTabs";
import { progressStore } from "../stores/progress";
import { storiesUi } from "../stores/storiesUi";
import { terminalsStore } from "../stores/terminals";
import { isFabbricaId, openFabbricaConsole, type WaitingItem } from "../stores/waitingItems";
import { workflowApprovals } from "../stores/workflowApprovals";
import { workflowsUi } from "../stores/workflowsUi";
import { navigateToTerminal } from "../utils/navigateToTerminal";

export function openBot(id: string, name: string, options: { mobile?: boolean } = {}): void {
	if (options.mobile) location.assign(`/mobile?bot=${encodeURIComponent(id)}`);
	else mdTabsStore.addBot(id, name);
}

/** The bot whose conversation answers the item. A new item kind must decide this here. */
function answeringBot(item: WaitingItem, mobile = false): { id: string; name: string } | undefined {
	switch (item.kind) {
		case "bot":
			return item.bot;
		case "acp_permission":
			// The bot's page shows the permission card. The phone keeps its link to the request.
			return mobile ? undefined : item.bot;
		case "question_ticket":
			// A delivery permission is given in the story's Delivery workflow section.
			return item.target?.type === "question" && !item.target.ticket.delivery
				? { id: item.target.ticket.botId, name: item.bot?.name ?? item.title }
				: undefined;
		case "manual_check":
		case "help":
		case "approval":
		case "outside_request":
		case "acp_question":
		case "workflow":
		case "delivery_blocked":
		case "trigger_error":
		case "run_failed":
		case "run_timed_out":
		case "lost_worker":
		case "terminal_question":
		case "progress_question":
			return undefined;
		default:
			// A newer daemon can send a kind that this page does not know.
			item.kind satisfies never;
			return undefined;
	}
}

/** Open the item's source: the bot for its request, the story for a manual check, the Fabbrica console for a Fabbrica item. */
export function revealWaitingItem(item: WaitingItem, options: { mobile?: boolean } = {}): void {
	const bot = answeringBot(item, options.mobile);
	if (bot) {
		openBot(bot.id, bot.name, options);
		return;
	}
	const target = item.target;
	if (target?.type === "progress") {
		progressStore.open(item.project, null, item.connectionId, target.entryId);
		return;
	}
	if (target?.type === "terminal") {
		if (target.entryId !== null) progressStore.open(item.project, target.sessionId, item.connectionId, target.entryId);
		else if (options.mobile) location.assign(`/mobile/session/${encodeURIComponent(target.sessionId)}`);
		else {
			const terminal = terminalsStore
				.getIds()
				.find(
					(id) =>
						terminalsStore.get(id)?.sessionId === target.sessionId &&
						(terminalsStore.get(id)?.connectionId ?? null) === (item.connectionId ?? null),
				);
			if (terminal) navigateToTerminal(terminal);
		}
		return;
	}
	if (target?.type === "acp") {
		if (options.mobile) {
			location.assign(`/mobile?${new URLSearchParams({ session: target.sessionId, request: target.requestId })}`);
		} else aiChatRequestNavigation.open(target.sessionId, target.requestId);
		return;
	}
	if (target?.type === "workflow") {
		// A run without a pending approval, for example a failed one, has only its inspection.
		if (!workflowApprovals.open({ project: item.project, run: target.runId }) && !options.mobile)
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
