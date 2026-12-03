/** Visual priority shared by desktop terminal dots and mobile session badges. */
export type TerminalVisualState =
	| "error"
	| "question"
	| "stalled"
	| "busy"
	| "background"
	| "unseen"
	| "idle"
	| "default";

/** A ready composer can coexist with work owned by the agent. */
export function showsBackgroundWork(shellState: string | null | undefined, backgroundWork?: boolean): boolean {
	return shellState === "idle" && backgroundWork === true;
}

/** What a terminal is doing, as every surface shows it (#3159-eee1): status-bar
 * counts, repo header, sidebar pill and dot. `busy` and `background` are the
 * working classes; `stalled`, `question` and `error` are neither working nor idle. */
export type TerminalActivity = "error" | "question" | "stalled" | "busy" | "background" | "idle" | "default";

export interface TerminalActivityInput {
	agentType: unknown;
	/** Backend `agent_state`; authoritative for agent terminals. */
	agentState: string | null | undefined;
	/** For agent terminals this is the backend's normalized `shell_state`. */
	shellState: string | null | undefined;
	backgroundWork?: boolean;
	stalled?: boolean;
	awaitingInput: string | null | undefined;
	rateLimited?: boolean;
	/** Debounced shell busy; used only for terminals that run no agent. */
	debouncedBusy?: boolean;
}

/** The one projection of the backend session snapshot onto a terminal. An
 * agent terminal is classified from `agent_state` plus `stalled`, never from the
 * raw shell atom, so no surface can show a state the server does not report. */
export function terminalActivity(t: TerminalActivityInput): TerminalActivity {
	if (t.awaitingInput === "error" || t.agentState === "error") return "error";
	if (t.awaitingInput === "question" || t.agentState === "awaiting_input") return "question";
	if (t.stalled) return "stalled";
	// Before the first snapshot an agent terminal has only its shell state. A
	// snapshot is authoritative: a rate limit recorded on an idle agent does not
	// make it work; the rate-limit indicator shows that separately.
	if (t.agentType && t.agentState) {
		if (t.agentState === "working" || t.agentState === "starting") {
			return showsBackgroundWork(t.shellState, t.backgroundWork) ? "background" : "busy";
		}
		if (t.agentState === "idle" || t.agentState === "completed") return "idle";
		return "default";
	}
	if (t.rateLimited || t.debouncedBusy) return "busy";
	if (t.shellState === "idle") return "idle";
	return "default";
}

/** The working classes: counted as working by the status bar and the repo header. */
export function isWorkingActivity(activity: TerminalActivity): boolean {
	return activity === "busy" || activity === "background";
}

export function terminalVisualState(state: {
	error?: boolean;
	question?: boolean;
	/** Backend stall flag: a silent "working" agent must not render as busy. */
	stalled?: boolean;
	busy?: boolean;
	background?: boolean;
	unseen?: boolean;
	idle?: boolean;
}): TerminalVisualState {
	if (state.error) return "error";
	if (state.question) return "question";
	if (state.stalled) return "stalled";
	if (state.busy) return "busy";
	if (state.background) return "background";
	if (state.unseen) return "unseen";
	if (state.idle) return "idle";
	return "default";
}
