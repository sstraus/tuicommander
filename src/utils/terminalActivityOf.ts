import { rateLimitStore } from "../stores/ratelimit";
import { terminalsStore } from "../stores/terminals";
import { type TerminalActivity, terminalActivity } from "./terminalVisualState";

/** The shared projection of one live terminal; every agent-state surface reads this. */
export function terminalActivityOf(id: string): TerminalActivity {
	const t = terminalsStore.get(id);
	if (!t) return "default";
	return terminalActivity({
		agentType: t.agentType,
		agentState: t.agentState,
		shellState: t.shellState,
		backgroundWork: t.backgroundWork,
		stalled: t.stalled,
		awaitingInput: t.awaitingInput,
		rateLimited: t.sessionId != null && rateLimitStore.isRateLimited(t.sessionId),
		debouncedBusy: terminalsStore.isBusy(id),
	});
}
