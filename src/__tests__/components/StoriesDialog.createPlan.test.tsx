import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { StoriesDialog } from "../../components/StoriesDialog/StoriesDialog";
import { activityStore } from "../../stores/activityStore";
import recorded from "../fixtures/story-api/native-create-plan.json";
import { mockInvoke, registerTauriCommand } from "../mocks/tauri";

vi.mock("../../stores/modalStack", () => ({ registerModal: vi.fn() }));

beforeAll(async () => {
	mockInvoke.mockResolvedValueOnce(null);
	await activityStore.hydrate();
});
afterAll(() => activityStore._testCancelPendingSave());

// Catches: treating a link as a repository file or failing to select the plan returned by the write.
it("creates a link plan through native IPC and opens it after refresh", async () => {
	const { project, title } = recorded.create_plan.value;
	const link = "https://example.test/plan.md";
	const createdReply = { ...recorded.create_plan, value: { ...recorded.create_plan.value, source: link } };
	let created = false;
	const create = vi.fn((_args?: Record<string, unknown>) => {
		created = true;
		return createdReply;
	});
	registerTauriCommand("story_action_command", (args) => {
		const action = (args?.action as { action?: string } | undefined)?.action;
		switch (action) {
			case "backend_status":
				return recorded.backend_status;
			case "list_plans":
				return created ? { ...recorded.list_plans, value: [createdReply.value] } : recorded.list_plans;
			case "list_plan_sources":
				return { type: "plan_sources", value: [] };
			case "create_plan":
				return create(args);
			case "plan_view":
			case "filtered_plan_view":
				return { type: "plan_view", value: { stories: [], state: "draft", wontFixCount: 0, allCancelled: false } };
			default:
				throw new Error(`unexpected action ${action}`);
		}
	});

	render(() => <StoriesDialog project={project} onClose={() => {}} />);
	await screen.findByText("Create a plan to begin.");
	fireEvent.click(screen.getByRole("button", { name: "New plan" }));
	fireEvent.click(screen.getByText("Add from path or link"));
	fireEvent.input(screen.getByLabelText("Plan document or link"), { target: { value: link } });
	fireEvent.input(screen.getByLabelText("Title"), { target: { value: title } });
	fireEvent.click(screen.getByRole("button", { name: "Create plan" }));

	await waitFor(() =>
		expect(screen.getByRole("button", { name: new RegExp(title) })).toHaveAttribute("aria-current", "true"),
	);
	expect(create).toHaveBeenCalledExactlyOnceWith({ project, action: { action: "create_plan", title, source: link } });
});
