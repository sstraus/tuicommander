import { afterEach, describe, expect, it, vi } from "vitest";
import { mockInvoke } from "../mocks/tauri";
import "../mocks/tauri";

const { sendText } = vi.hoisted(() => ({ sendText: vi.fn(async () => {}) }));
vi.mock("../../utils/sendToActiveTerminal", () => ({ sendTextToSession: sendText }));

import { applyThreadSuggestion, sendThreadToAgent } from "../../components/GitPanel/prThreadActions";
import type { ReviewThread } from "../../components/PrDiffTab/reviewThreads";
import { terminalsStore } from "../../stores/terminals";

const thread: ReviewThread = {
	id: "T1",
	path: "src/a.rs",
	line: 12,
	startLine: 11,
	originalLine: 12,
	diffSide: "RIGHT",
	isResolved: false,
	isOutdated: false,
	diffHunk: "@@ -10,3 +10,3 @@\n a\n+b\n+c",
	finding: {
		tool: "generic",
		title: "t",
		severity: null,
		severityLabel: null,
		category: null,
		suggestion: "B\nC",
		agentPrompt: null,
		addressedIn: null,
		externalId: null,
	},
	comments: { pageInfo: { hasNextPage: false, endCursor: null }, nodes: [] },
};

describe("PR tab thread actions", () => {
	afterEach(() => {
		vi.restoreAllMocks();
		sendText.mockClear();
		mockInvoke.mockReset();
	});

	// Catches: review text pasted into a plain shell, where it would run as commands.
	it("refuses Send to agent when the focused terminal is not an agent", async () => {
		vi.spyOn(terminalsStore, "getActive").mockReturnValue({ sessionId: "s1", agentType: null, name: "zsh" } as never);
		await expect(sendThreadToAgent(thread)).rejects.toThrow("not an agent");
		expect(sendText).not.toHaveBeenCalled();
	});

	// Catches: the fenced prompt submitted with Enter instead of left for the user to review.
	it("pastes the backend-fenced prompt into the agent without Enter", async () => {
		vi.spyOn(terminalsStore, "getActive").mockReturnValue({
			sessionId: "s1",
			agentType: "claude",
			name: "Claude",
		} as never);
		mockInvoke.mockResolvedValueOnce("FENCED PROMPT");
		await sendThreadToAgent(thread);
		expect(mockInvoke).toHaveBeenCalledWith("pr_thread_agent_prompt", { thread });
		expect(sendText).toHaveBeenCalledWith("s1", "FENCED PROMPT", false);
	});

	// Catches: undo overwriting whatever is there instead of checking the applied lines first.
	it("undoes with the applied lines as the guard and the previous lines as the text", async () => {
		mockInvoke.mockResolvedValueOnce({
			path: "src/a.rs",
			startLine: 11,
			endLine: 12,
			previous: ["b", "c"],
			applied: ["B", "C"],
		});
		const undo = await applyThreadSuggestion("/wt", thread);
		expect(mockInvoke).toHaveBeenLastCalledWith("apply_review_suggestion", {
			edit: {
				root: "/wt",
				path: "src/a.rs",
				startLine: 11,
				endLine: 12,
				diffHunk: thread.diffHunk,
				replacement: "B\nC",
			},
		});
		mockInvoke.mockResolvedValueOnce({});
		await undo();
		expect(mockInvoke).toHaveBeenLastCalledWith("apply_review_suggestion", {
			edit: { root: "/wt", path: "src/a.rs", startLine: 11, endLine: 12, expected: ["B", "C"], replacement: "b\nc" },
		});
	});
});
