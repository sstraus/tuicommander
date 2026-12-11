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

/** The backend's one activity value per session (Rust `SessionActivity`,
 * #3281-3a0d). Every screen renders it; none derives it from the raw atoms. */
export type SessionActivity =
	| "error"
	| "question"
	| "stalled"
	| "busy"
	| "background"
	| "completed"
	| "idle"
	| "unknown";

const SESSION_ACTIVITIES: ReadonlySet<string> = new Set<SessionActivity>([
	"error",
	"question",
	"stalled",
	"busy",
	"background",
	"completed",
	"idle",
	"unknown",
]);

/** Validate the wire value; an absent or unknown value is no decision. */
export function toSessionActivity(value: unknown): SessionActivity | null {
	return typeof value === "string" && SESSION_ACTIVITIES.has(value) ? (value as SessionActivity) : null;
}

/** What a terminal is doing, as every surface shows it (#3159-eee1): status-bar
 * counts, repo header, sidebar pill and dot. `busy` and `background` are the
 * working classes; `stalled`, `question` and `error` are neither working nor idle. */
/** Plain-shell presentation hold shared by desktop and mobile. */
export const BUSY_HOLD_MS = 2000;

export type TerminalActivity = "error" | "question" | "stalled" | "busy" | "background" | "idle" | "default";

export interface TerminalActivityInput {
	agentType: unknown;
	/** Backend `activity` of the last snapshot. */
	activity: SessionActivity | null | undefined;
	/** Presentation hold of a plain shell's busy (no agent): keeps the dot calm
	 * between output bursts. It never applies to an agent terminal. */
	debouncedBusy?: boolean;
}

/** Render the backend activity value onto a terminal. The server decides; this
 * only maps a completed turn to the idle dot and holds a plain shell's busy. */
export function terminalActivity(t: TerminalActivityInput): TerminalActivity {
	switch (t.activity) {
		case "error":
		case "question":
		case "stalled":
		case "busy":
		case "background":
			return t.activity;
	}
	if (!t.agentType && t.debouncedBusy) return "busy";
	if (t.activity === "idle" || t.activity === "completed") return "idle";
	return "default";
}

/** The working classes: counted as working by the status bar and the repo header. */
export function isWorkingActivity(activity: TerminalActivity | SessionActivity | null | undefined): boolean {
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
