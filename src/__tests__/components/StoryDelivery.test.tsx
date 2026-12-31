// @vitest-environment jsdom
import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, expect, it } from "vitest";
import { StoryDelivery } from "../../components/StoriesDialog/StoryDelivery";
import { registerTauriCommand } from "../mocks/tauri";

afterEach(cleanup);

// Catches: a stopped delivery that shows only Blocked, so its reason stays in Run history.
it("shows why a delivery is blocked, and no line without a reason", async () => {
	const status = { type: "completed", outcome: "blocked" };
	registerTauriCommand("list_local_branches", () => ["main"]);
	registerTauriCommand("workflow_neutral_action", (args) => {
		const { action } = (args as { action: { action: string } }).action;
		return action === "delivery_runs"
			? {
					type: "delivery_runs",
					value: [
						{
							run_id: "run-with",
							key: "b",
							status,
							bound: false,
							reason: "the delivery conflicts with main in alpha.txt",
						},
						{ run_id: "run-none", key: "a", status, bound: false, reason: null },
					],
				}
			: {
					type: "delivery_limit",
					value: { bot_id: null, limit: null, publication: null, allowed: false, commands: {} },
				};
	});
	render(() => <StoryDelivery project="/repo" storyId="story" />);
	await screen.findAllByText("Blocked");
	expect(screen.getAllByRole("listitem").map((run) => run.textContent)).toEqual([
		"run-withBlockedthe delivery conflicts with main in alpha.txt",
		"run-noneBlocked",
	]);
});
