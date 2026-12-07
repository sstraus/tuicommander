import { render, waitFor } from "@solidjs/testing-library";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { NeutralInspection } from "../../components/WorkflowDesigner/NeutralInspection";
import { useNeutralDraft } from "../../components/WorkflowDesigner/useNeutralDraft";
import { workflowsUi } from "../../stores/workflowsUi";
import captured from "../fixtures/workflow/neutral-native-catalog.json";

vi.mock("../../transport", async (original) => ({
	...(await original<typeof import("../../transport")>()),
	subscribeEvents: vi.fn(async () => () => {}),
}));

const requests: Record<string, unknown>[] = [];
beforeAll(() => {
	vi.stubGlobal("__TAURI_SHIM__", true);
	vi.stubGlobal("fetch", async (_input: RequestInfo | URL, init?: RequestInit) => {
		if (init?.method === "GET") return Response.json([]);
		const action = JSON.parse(String(init?.body)) as Record<string, unknown>;
		requests.push(action);
		switch (action.action) {
			case "catalog":
				return Response.json(captured.catalog);
			case "list_drafts":
				return Response.json({ type: "drafts", value: [] });
			case "list_runs":
				return Response.json({ type: "runs", value: [] });
			default:
				return new Response("unsupported in this test", { status: 500 });
		}
	});
});
afterAll(() => vi.unstubAllGlobals());

describe("NeutralInspection opening a run from another surface", () => {
	// Catches: the requested run id being consumed while perform() returns early on busy, so the run was never loaded (review #90).
	it("loads the requested run even when perform() declines to run because the draft is busy", async () => {
		function Sample() {
			const state = useNeutralDraft(() => captured.project);
			// A busy draft state makes the real perform() return without running the work.
			return <NeutralInspection state={{ ...state, perform: async () => {} }} project={captured.project} />;
		}
		workflowsUi.openRun(captured.project, "run-42");
		render(() => <Sample />);
		await waitFor(() =>
			expect(requests).toContainEqual(expect.objectContaining({ action: "inspect", run_id: "run-42" })),
		);
	});
});
