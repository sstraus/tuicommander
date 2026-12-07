import { toSessionActivity } from "../../utils/terminalVisualState";
import type { SessionStatus } from "../components/StatusBadge";
import type { SessionInfo } from "../useSessions";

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
