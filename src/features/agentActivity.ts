/**
 * Built-in ticker: how many agent sessions are working and how many are idle.
 * Counts come from the per-session agent state TUIC already tracks. While the sidebar,
 * and with it Needs you, is hidden, it also tells how many items wait for an answer.
 */

import { createEffect, createRoot } from "solid-js";
import { t } from "../i18n";
import { inboxStore } from "../stores/inbox";
import { openInboxTab } from "../stores/inboxTab";
import { statusBarTicker } from "../stores/statusBarTicker";
import { terminalsStore } from "../stores/terminals";
import { uiStore } from "../stores/ui";
import { terminalActivityOf } from "../utils/terminalActivityOf";
import { isWorkingActivity, type TerminalActivity } from "../utils/terminalVisualState";

const FEATURE_ID = "agent-activity";
const TICKER_ID = "counts";
/** Normal tier: rotates or sits beside the others, never pins. */
const TICKER_PRIORITY = 20;

export interface AgentCounts {
	working: number;
	idle: number;
}

/** Counts come from the shared terminal projection. A question, an error and a
 * stall are neither working nor idle. */
export function countAgentSessions(
	sessions: ReadonlyArray<{ agentType: unknown; activity: TerminalActivity }>,
): AgentCounts {
	const counts: AgentCounts = { working: 0, idle: 0 };
	for (const session of sessions) {
		if (!session.agentType) continue;
		if (isWorkingActivity(session.activity)) counts.working++;
		else if (session.activity === "idle") counts.idle++;
	}
	return counts;
}

export function formatAgentCounts({ working, idle }: AgentCounts): string {
	return `${working} working · ${idle} idle`;
}

let dispose: (() => void) | null = null;

export function initAgentActivity(): void {
	if (dispose) return;
	dispose = createRoot((disposeRoot) => {
		createEffect(() => {
			const sessions = terminalsStore.getIds().flatMap((id) => {
				const term = terminalsStore.get(id);
				return term ? [{ agentType: term.agentType, activity: terminalActivityOf(id) }] : [];
			});
			const counts = countAgentSessions(sessions);
			const toAnswer = uiStore.state.sidebarVisible ? 0 : inboxStore.answerCount();
			if (counts.working + counts.idle + toAnswer === 0) {
				statusBarTicker.removeMessage(TICKER_ID, FEATURE_ID);
				return;
			}
			statusBarTicker.addMessage({
				id: TICKER_ID,
				pluginId: FEATURE_ID,
				label: "Agents",
				text: formatAgentCounts(counts),
				attention: toAnswer > 0 ? t("statusBar.toAnswer", "{count} to answer", { count: String(toAnswer) }) : undefined,
				priority: TICKER_PRIORITY,
				ttlMs: 0,
				onClick: () => openInboxTab(toAnswer > 0 ? "inbox" : "agents"),
			});
		});
		return disposeRoot;
	});
}

export function destroyAgentActivity(): void {
	dispose?.();
	dispose = null;
	statusBarTicker.removeMessage(TICKER_ID, FEATURE_ID);
}
