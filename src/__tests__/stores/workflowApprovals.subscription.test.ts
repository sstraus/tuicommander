import { beforeEach, describe, expect, it, vi } from "vitest";

const { call, invoke, removeItem, active, handlers } = vi.hoisted(() => ({
	call: vi.fn(),
	invoke: vi.fn(),
	removeItem: vi.fn(),
	active: [] as { id: string }[],
	handlers: {} as Record<string, (raw: unknown) => void>,
}));

vi.mock("../../components/WorkflowDesigner/neutralClient", () => ({ neutralClient: () => call }));
vi.mock("../../invoke", () => ({ invoke }));
vi.mock("../../transport", () => ({
	subscribeEvents: async (events: Record<string, (raw: unknown) => void>) => {
		Object.assign(handlers, events);
		return () => {};
	},
}));
vi.mock("../../stores/activityStore", () => ({
	activityStore: {
		hydrate: async () => {},
		getActive: () => active,
		removeItem,
		addItem: vi.fn(),
	},
}));
vi.mock("../../stores/toasts", () => ({ toastsStore: { add: vi.fn(), removeGroup: vi.fn() } }));
vi.mock("../../stores/notifications", () => ({ notificationsStore: { play: async () => {} } }));

import { subscribeWorkflowApprovals } from "../../stores/workflowApprovals";

const EMPTY = { snapshot: { sequence: 1 }, progress: { approvals: [] } };
const settle = async () => {
	for (let i = 0; i < 5; i++) await new Promise((resolve) => setTimeout(resolve, 0));
};

beforeEach(() => {
	call.mockReset();
	invoke.mockReset();
	removeItem.mockReset();
	active.length = 0;
	for (const key of Object.keys(handlers)) delete handlers[key];
});

describe("workflow approval subscription", () => {
	it("clears a persisted approval whose project is no longer registered", async () => {
		// catches: a non-dismissible approval item that outlives its removed project forever
		active.push({ id: "workflow-approval:/gone:run-1:k:1" }, { id: "workflow-approval:/repo:run-2:k:1" });
		invoke.mockResolvedValue({ repos: { "/repo": {} } });
		call.mockImplementation(async (request: { action: string }) =>
			request.action === "list_runs" ? [{ id: "run-2", waiting_on_approval: true }] : EMPTY,
		);

		const stop = await subscribeWorkflowApprovals();
		await settle();

		expect(removeItem).toHaveBeenCalledWith("workflow-approval:/gone:run-1:k:1");
		stop();
	});

	it("clears a persisted approval whose run no longer exists", async () => {
		// catches: an approval of a purged run that is re-inspected, fails, and stays
		active.push({ id: "workflow-approval:/repo:purged:k:1" });
		invoke.mockResolvedValue({ repos: { "/repo": {} } });
		call.mockImplementation(async (request: { action: string }) => {
			if (request.action === "list_runs") return [];
			throw new Error("run not found");
		});

		const stop = await subscribeWorkflowApprovals();
		await settle();

		expect(removeItem).toHaveBeenCalledWith("workflow-approval:/repo:purged:k:1");
		stop();
	});

	it("coalesces a burst of run events into one call plus one trailing call", async () => {
		// catches: one full inspect RPC per run transition
		invoke.mockResolvedValue({ repos: {} });
		const stop = await subscribeWorkflowApprovals();
		await settle();
		let release: () => void = () => {};
		call.mockReset();
		call.mockImplementation(
			() =>
				new Promise((resolve) => {
					release = () => resolve(EMPTY);
				}),
		);

		for (let i = 0; i < 5; i++) handlers["workflow-run-changed"]({ repo_path: "/repo", payload: { runId: "run-1" } });
		release();
		await settle();
		release();
		await settle();

		expect(call).toHaveBeenCalledTimes(2);
		stop();
	});
});
