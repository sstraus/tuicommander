import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it } from "vitest";
import { waitingSessions } from "../components/QuestionBanner";
import { TerminalKeybar } from "../components/TerminalKeybar";
import type { SessionInfo, SessionState } from "../useSessions";
import { deriveStatus, phonePresentation } from "../utils/deriveStatus";

afterEach(cleanup);

function session(shell: string, declared?: boolean): SessionInfo {
	const state: SessionState = {
		activity: "question",
		shell_state: shell,
		awaiting_input: true,
		question_text: "Proceed?",
		question_confident: true,
		question_is_declared: declared,
		rate_limited: false,
		last_activity_ms: 0,
	};
	return { session_id: "question", cwd: null, worktree_path: null, worktree_branch: null, state };
}

describe("phone question presentation", () => {
	it.each([
		["busy declared", "busy", true, "busy", false],
		["idle declared", "idle", true, "question", true],
		["busy native", "busy", undefined, "question", true],
	] as const)("%s preserves status, answer keys and Needs you", (_name, shell, declared, status, keys) => {
		const current = session(shell, declared);
		const presentation = phonePresentation(current.state);
		render(() => <TerminalKeybar sessionId="question" awaitingInput={presentation.awaitingInput} />);
		expect({
			status: deriveStatus(current),
			yes: !!screen.queryByRole("button", { name: /^Yes$/ }),
			no: !!screen.queryByRole("button", { name: /^No$/ }),
			needsYou: waitingSessions([current]).map((s) => s.session_id),
		}).toEqual({ status, yes: keys, no: keys, needsYou: ["question"] });
	});
});
