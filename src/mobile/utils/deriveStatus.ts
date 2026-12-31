import { toSessionActivity } from "../../utils/terminalVisualState";
import type { SessionInfo, SessionState } from "../useSessions";

export const SESSION_STATUS_LABELS = {
	idle: "Idle",
	busy: "Working",
	background: "Background",
	question: "Awaiting",
	stalled: "Stalled",
	error: "Error",
	unseen: "Finished",
} as const;

export type SessionStatus = keyof typeof SESSION_STATUS_LABELS;

/** Phone controls follow physical work; the open question still belongs in Needs you. */
export function phonePresentation(state?: SessionState) {
	const busyDeclared = state?.shell_state === "busy" && state.question_is_declared === true;
	const activity = toSessionActivity(state?.activity);
	return {
		activity: busyDeclared && activity === "question" ? ("busy" as const) : activity,
		awaitingInput: !!state?.awaiting_input && !busyDeclared,
		needsYou: !!state?.awaiting_input,
	};
}

/** Render the backend activity value. Unseen is a local read receipt. */
export function deriveStatus(session: SessionInfo): SessionStatus {
	const { activity } = phonePresentation(session.state);
	switch (activity) {
		case "completed":
			return session.unseen === false ? "idle" : "unseen";
		case "busy":
		case "background":
		case "stalled":
		case "error":
		case "question":
			return activity;
		default:
			return "idle";
	}
}
