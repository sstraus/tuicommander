import { describe, expect, it } from "vitest";
import type { SessionInfo, SessionState } from "../useSessions";
import { deriveStatus } from "../utils/deriveStatus";

function session(state?: Partial<SessionState>, unseen?: boolean): SessionInfo {
	return {
		session_id: "test",
		cwd: "/tmp",
		worktree_path: null,
		worktree_branch: null,
		state: state && { awaiting_input: false, rate_limited: false, last_activity_ms: 0, ...state },
		unseen,
	};
}

describe("deriveStatus", () => {
	it("renders background work, a stall and a question from the provided activity", () => {
		expect(deriveStatus(session({ activity: "background" }, true))).toBe("background");
		expect(deriveStatus(session({ activity: "stalled", shell_state: "busy" }))).toBe("stalled");
		expect(deriveStatus(session({ activity: "question", last_error: "old error" }))).toBe("question");
	});

	it("renders completion as Finished until this phone has seen it", () => {
		expect(deriveStatus(session({ activity: "completed" }))).toBe("unseen");
		expect(deriveStatus(session({ activity: "completed" }, false))).toBe("idle");
	});

	it("does not infer a status from a missing snapshot or unknown activity", () => {
		expect(deriveStatus(session())).toBe("idle");
		expect(deriveStatus(session({ activity: "unknown", shell_state: "busy" }))).toBe("idle");
	});
});
