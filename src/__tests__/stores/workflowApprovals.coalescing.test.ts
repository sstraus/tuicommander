import { beforeEach, describe, expect, it, vi } from "vitest";

const { call } = vi.hoisted(() => ({ call: vi.fn() }));

vi.mock("../../components/WorkflowDesigner/neutralClient", () => ({ neutralClient: () => call }));
vi.mock("../../invoke", () => ({ invoke: vi.fn() }));
vi.mock("../../transport", () => ({ subscribeEvents: async () => () => {} }));
vi.mock("../../stores/activityStore", () => ({
	activityStore: { hydrate: async () => {}, getActive: () => [], removeItem: vi.fn(), addItem: vi.fn() },
}));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: vi.fn(), removeGroup: vi.fn() } }));
vi.mock("../../stores/notifications", () => ({ notificationsStore: { play: async () => {} } }));

import { answerWorkflowApproval, refreshWorkflowApproval, workflowApprovals } from "../../stores/workflowApprovals";

const approval = (sequence: number) => ({
	snapshot: { sequence },
	progress: {
		name: "W",
		server_now_ms: 0,
		approvals: [{ key: { digest: "k" }, question: { revision: 1, title: "Approve?", deadline_ms: 60_000 } }],
	},
});
const EMPTY = { snapshot: { sequence: 9 }, progress: { approvals: [] } };
const settle = async () => {
	for (let i = 0; i < 5; i++) await new Promise((resolve) => setTimeout(resolve, 0));
};

beforeEach(async () => {
	call.mockReset();
	call.mockResolvedValue(EMPTY);
	await refreshWorkflowApproval("/repo", "run-1"); // drains any entry a failed test left behind
	await settle();
	call.mockReset();
});

describe("workflow approval refresh coalescing under failure", () => {
	it("still runs the trailing inspect after the in-flight one fails", async () => {
		// catches: an event-driven inspect that fails while an answer waits, so the answered
		// approval is never re-inspected and stays on screen (non-dismissible) until the next event
		let fail: (cause: Error) => void = () => {};
		call.mockImplementationOnce(() => new Promise((_resolve, reject) => (fail = reject)));
		call.mockResolvedValue(EMPTY);
		const inFlight = refreshWorkflowApproval("/repo", "run-1").catch(() => {});
		const later = refreshWorkflowApproval("/repo", "run-1");
		fail(new Error("transient"));
		await inFlight;
		await expect(later).resolves.toBeUndefined();
		expect(call).toHaveBeenCalledTimes(2);
	});

	it("does not fail an answer that was accepted because an earlier inspect failed", async () => {
		// catches: answerWorkflowApproval rejecting after a successful answer
		let fail: (cause: Error) => void = () => {};
		call.mockImplementationOnce(() => new Promise((_resolve, reject) => (fail = reject)));
		call.mockResolvedValue(EMPTY);
		const inFlight = refreshWorkflowApproval("/repo", "run-1").catch(() => {});
		const answered = answerWorkflowApproval(
			{
				id: "i",
				project: "/repo",
				run: "run-1",
				name: "W",
				sequence: 1,
				expiresAtClient: 0,
				approval: { key: { digest: "k" }, question: { revision: 1 } } as never,
			},
			true,
		);
		await settle();
		fail(new Error("transient"));
		await inFlight;
		await expect(answered).resolves.toBeUndefined();
	});

	it("accepts a new refresh after a failed one", async () => {
		// catches: a failed refresh leaving its run key coalescing into a settled promise forever
		call.mockRejectedValueOnce(new Error("down"));
		await refreshWorkflowApproval("/repo", "run-1").catch(() => {});
		call.mockResolvedValue(approval(2));
		await refreshWorkflowApproval("/repo", "run-1");
		expect(workflowApprovals.pending().map((q) => q.run)).toContain("run-1");
	});
});
