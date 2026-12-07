import { terminalsStore } from "../stores/terminals";
import { type TerminalActivity, terminalActivity } from "./terminalVisualState";

/** The shared rendering of one live terminal; every agent-state surface reads this. */
export function terminalActivityOf(id: string): TerminalActivity {
	const t = terminalsStore.get(id);
	if (!t) return "default";
	return terminalActivity({
		agentType: t.agentType,
		activity: t.sessionActivity,
		debouncedBusy: terminalsStore.isBusy(id),
	});
}
