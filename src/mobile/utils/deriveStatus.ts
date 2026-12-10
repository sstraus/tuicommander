import { toSessionActivity } from "../../utils/terminalVisualState";
import type { SessionInfo } from "../useSessions";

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

/** Render the backend activity value. Unseen is a local read receipt. */
export function deriveStatus(session: SessionInfo): SessionStatus {
	const activity = toSessionActivity(session.state?.activity);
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
