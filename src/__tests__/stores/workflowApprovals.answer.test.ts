import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const call = vi.fn();
vi.mock("../../components/WorkflowDesigner/neutralClient", () => ({ neutralClient: () => call }));

import type { WorkflowApproval } from "../../stores/workflowApprovals";
import { answerWorkflowApproval } from "../../stores/workflowApprovals";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

function question(operatorRequest: unknown): WorkflowApproval {
	return {
		id: "p:r:k:1",
		project: "/repo",
		run: "run-1",
		name: "Workflow",
		sequence: 3,
		expiresAtClient: Date.now() + 60_000,
		approval: {
			key: { digest: "k" },
			operator_request: operatorRequest,
			question: { revision: 1, title: "Approve?", deadline_ms: 60_000 },
		} as unknown as WorkflowApproval["approval"],
	};
}

describe("answerWorkflowApproval in a non-secure context", () => {
	const original = globalThis.crypto.randomUUID;

	beforeEach(() => {
		call.mockReset();
		call.mockImplementation(async (request: { action: string }) =>
			request.action === "inspect" ? { snapshot: { sequence: 3 }, progress: { approvals: [] } } : {},
		);
		// Plain-http remote and mobile clients have no `crypto.randomUUID`.
		Object.defineProperty(globalThis.crypto, "randomUUID", { value: undefined, configurable: true });
	});

	afterEach(() => {
		Object.defineProperty(globalThis.crypto, "randomUUID", { value: original, configurable: true });
	});

	it.each([
		["answer", null],
		["operator_answer", { kind: "operator" }],
	])("sends the %s with a UUID command id", async (action, operatorRequest) => {
		await answerWorkflowApproval(question(operatorRequest), true);

		const sent = call.mock.calls.map(([request]) => request).find((request) => request.action === action);
		expect(sent?.command_id).toMatch(UUID);
	});
});
