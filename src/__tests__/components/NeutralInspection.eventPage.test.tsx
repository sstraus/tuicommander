import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { beforeAll, expect, it, vi } from "vitest";
import { NeutralInspection } from "../../components/WorkflowDesigner/NeutralInspection";
import { useNeutralDraft } from "../../components/WorkflowDesigner/useNeutralDraft";
import { invoke } from "../../invoke";
import { workflowsUi } from "../../stores/workflowsUi";
import { subscribeEvents } from "../../transport";
import engine from "../fixtures/workflow/neutral-transport-engine.json";

vi.mock("../../invoke", () => ({ invoke: vi.fn(), listen: vi.fn(async () => () => {}) }));
vi.mock("../../transport", async (original) => ({
	...(await original<typeof import("../../transport")>()),
	subscribeEvents: vi.fn(async () => () => {}),
}));

const runId = engine.inspection.value.snapshot.run.id;
const event = engine.inspection.value.events[0];
// The engine pages retained events 500 at a time, after a sequence cursor.
const page = (after: number, count: number) =>
	Array.from({ length: count }, (_, i) => ({ ...event, sequence: after + i + 1 }));
const inspects: number[] = [];
beforeAll(() => {
	vi.mocked(invoke).mockImplementation(async (command, args) => {
		if (command !== "workflow_neutral_action") return [];
		const action = args?.action as Record<string, unknown>;
		switch (action.action) {
			case "list_runs":
				return { type: "runs", value: [] };
			case "catalog":
				return engine.catalog;
			case "list_drafts":
				return { type: "drafts", value: [] };
			case "inspect": {
				const after = Number(action.after_sequence);
				inspects.push(after);
				const events = after === 0 ? page(0, 500) : page(after, inspects.length === 2 ? 3 : 4);
				return { type: "inspection", value: { snapshot: engine.inspection.value.snapshot, events } };
			}
			default:
				throw new Error(`No recorded reply for ${action.action}`);
		}
	});
});

const shownSequences = () => {
	return (JSON.parse(screen.getByLabelText("Recorded path events").textContent ?? "[]") as { sequence: number }[]).map(
		(e) => e.sequence,
	);
};

// Catches: a run-event refresh that resets the page cursor and replaces the
// page the operator selected with the first 500 events.
it("keeps the selected event page when a run event refreshes the inspection", async () => {
	workflowsUi.openRun(engine.project, runId);
	let state: ReturnType<typeof useNeutralDraft> | undefined;
	render(() => {
		state = useNeutralDraft(() => engine.project);
		return <NeutralInspection state={state} project={engine.project} />;
	});
	await waitFor(() => expect(shownSequences()[0]).toBe(1));
	// The mount refresh holds the draft busy, and perform() declines while busy.
	await waitFor(() => expect(state?.busy()).toBe(false));
	fireEvent.click(screen.getByRole("button", { name: "Next retained event page" }));
	await waitFor(() => expect(shownSequences()).toEqual([501, 502, 503]));

	const handlers = vi.mocked(subscribeEvents).mock.calls[0][0] as Record<string, (payload: unknown) => void>;
	handlers["workflow-run-changed"]({ repo_path: engine.project, payload: { runId } });
	await waitFor(() => expect(inspects).toHaveLength(3));
	expect(inspects[2]).toBe(500);
	await waitFor(() => expect(shownSequences()).toEqual([501, 502, 503, 504]));
});

// Catches: one full 500-event read per run event instead of one trailing read for the burst.
it("reads the inspection once after a burst of run events", async () => {
	workflowsUi.openRun(engine.project, runId);
	render(() => {
		const state = useNeutralDraft(() => engine.project);
		return <NeutralInspection state={state} project={engine.project} />;
	});
	await waitFor(() => expect(shownSequences()[0]).toBe(1));
	await new Promise((resolve) => setTimeout(resolve, 250));
	const before = inspects.length;
	const handlers = vi.mocked(subscribeEvents).mock.calls.at(-1)?.[0] as Record<string, (payload: unknown) => void>;
	for (let i = 0; i < 20; i++) handlers["workflow-run-changed"]({ repo_path: engine.project, payload: { runId } });
	await new Promise((resolve) => setTimeout(resolve, 400));
	expect(inspects.length - before).toBe(1);
});
