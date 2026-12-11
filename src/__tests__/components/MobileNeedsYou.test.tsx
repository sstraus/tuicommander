import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterAll, afterEach, beforeAll, expect, it, vi } from "vitest";
import { NeedsYou } from "../../mobile/components/NeedsYou";
import { activityStore } from "../../stores/activityStore";
import { storiesUi } from "../../stores/storiesUi";
import { type WaitingItem, waitingItemsStore } from "../../stores/waitingItems";
import { nativeBackendStatusReply } from "../fixtures/nativeBackendStatus";
import { mockInvoke, registerTauriCommand, registerVoidTauriCommands } from "../mocks/tauri";

beforeAll(async () => {
	registerTauriCommand("load_activity", () => null);
	await activityStore.hydrate();
});
afterAll(() => activityStore._testCancelPendingSave());

const story = {
	id: "check-1",
	planId: "plan-1",
	title: "Verify the release screenshots",
	status: "qa",
	criteria: ["[HUMAN] Compare the Store screenshots with the current app", "[MANUAL] Check the review notes"],
	checked: [false, false],
	dependencies: [],
	priority: 2,
	revision: 1,
	origin: { type: "native" },
	fileScope: [],
	claimSession: null,
	archived: false,
	problem: "The published images must match the release.",
};
const manual: WaitingItem = {
	id: "story:check-1",
	kind: "manual_check",
	title: story.title,
	detail: "Manual checks are waiting.",
	project: "/projects/ReleaseApp",
	planId: "plan-1",
	story: { id: story.id, title: story.title, status: "qa" },
	options: [],
};

afterEach(() => {
	cleanup();
	waitingItemsStore._resetForTest();
	storiesUi.close();
	vi.restoreAllMocks();
});

it("opens mobile checks with exact criteria and shared actions — catches inert rows, duplicate titles and missing outside answers", async () => {
	const outside: WaitingItem = {
		...manual,
		id: "fabbrica:outside:request-1",
		kind: "outside_request",
		title: "Review an outside request",
		project: "",
		story: null,
	};
	registerTauriCommand("boss_attention", () => ({
		items: [manual, outside],
		health: [],
		warnings: [],
		fabbrica: { state: "ready", console: "https://console.example.test/" },
	}));
	registerTauriCommand("story_capabilities", () => ({ backend: "native", operations: {} }));
	registerVoidTauriCommands("answer_outside_request", "open_default_app");
	registerTauriCommand("story_action_command", (args) => {
		const action = (args as { action: { action: string } }).action;
		switch (action.action) {
			case "backend_status":
				return nativeBackendStatusReply;
			case "list_plans":
				return { type: "plans", value: [{ id: "plan-1", title: "Release plan", project: manual.project }] };
			case "filtered_plan_view":
			case "plan_view":
				return {
					type: "plan_view",
					value: { stories: [story], state: "active", wontFixCount: 0, allCancelled: false },
				};
			case "get_story":
				return { type: "story", value: story };
			case "list_notes":
				return { type: "notes", value: [] };
			case "transition_history":
				return { type: "transitions", value: [] };
			case "available_transitions":
				return { type: "available_transitions", value: { revision: 1, moves: [] } };
			default:
				throw new Error(`Unexpected story action ${action.action}`);
		}
	});
	render(() => <NeedsYou sessions={[]} onNavigate={() => {}} />);
	fireEvent.click(await screen.findByRole("button", { name: "Needs you (2)" }));
	const row = screen.getByRole("button", { name: `${story.title} ReleaseApp` });
	expect(within(row).getAllByText(story.title)).toHaveLength(1);
	fireEvent.click(row);
	const dialog = within(await screen.findByRole("dialog", { name: "Plans and Stories" }));
	await dialog.findByRole("heading", { name: story.title });
	expect(
		within(dialog.getByRole("region", { name: "Story details" })).getByText(story.id, { exact: false }),
	).toBeInTheDocument();
	for (const criterion of story.criteria) expect(dialog.getByRole("checkbox", { name: criterion })).toBeEnabled();
	fireEvent.click(dialog.getByRole("button", { name: "Close Plans and Stories" }));
	fireEvent.click(screen.getByRole("button", { name: "Review an outside request Fabbrica" }));
	expect(mockInvoke).toHaveBeenCalledWith("open_default_app", {
		target: "https://console.example.test/",
		kind: "url",
	});
	fireEvent.click(screen.getByRole("button", { name: "Accept" }));
	await waitFor(() =>
		expect(mockInvoke).toHaveBeenCalledWith("answer_outside_request", { requestId: "request-1", decision: "accept" }),
	);
});
