import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import type { JSX } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { getActionEntries } from "../../actions/actionRegistry";
import { WorkflowsDialog } from "../../components/WorkflowsDialog/WorkflowsDialog";
import type { ShortcutHandlers } from "../../hooks/useKeyboardShortcuts";
import { revealWaitingItem } from "../../hooks/useWaitingItems";
import { invoke } from "../../invoke";
import { repositoriesStore } from "../../stores/repositories";
import { storiesUi } from "../../stores/storiesUi";
import type { WaitingItem } from "../../stores/waitingItems";
import { workflowsUi } from "../../stores/workflowsUi";

vi.mock("../../invoke", () => ({
	invoke: vi.fn(),
	listen: vi.fn(async () => () => {}),
	guardTauriUnlisten: (fn: () => void) => fn,
}));

vi.mock("../../components/WorkflowDesigner/NeutralDesigner", () => ({
	NeutralDesigner: (props: { project: string; actions?: JSX.Element }) => (
		<div>
			Designer for {props.project}
			{props.actions}
		</div>
	),
}));
afterEach(() => {
	cleanup();
	workflowsUi.close();
	storiesUi.close();
	repositoriesStore._testCancelPendingSave();
	vi.mocked(invoke).mockReset();
});

describe("Workflows space (Boss Q6=A)", () => {
	// Catches: Workflows requiring a selected plan, or the link to planning lost.
	it("opens the designer without a plan and links to Plans and stories", () => {
		workflowsUi.open("/repo");
		render(() => <WorkflowsDialog project="/repo" onClose={() => workflowsUi.close()} />);
		expect(screen.getByText("Designer for /repo")).toBeTruthy();
		fireEvent.click(screen.getByRole("button", { name: "Plans and stories" }));
		expect(workflowsUi.visible()).toBe(false);
		expect(storiesUi.visible()).toBe(true);
		expect(storiesUi.project()).toBe("/repo");
	});

	// Catches: a local or different-owner dialog consuming a remote check for the same project.
	it("opens a waiting manual check only on its recorded planning owner", () => {
		const base = { project: "/repo", planId: "plan-1", story: { id: "story-1" } } as WaitingItem;
		for (const connectionId of ["remote-a", "remote-b", null]) {
			revealWaitingItem({ ...base, id: "m1", kind: "manual_check", connectionId });
			expect(workflowsUi.visible()).toBe(false);
			expect(storiesUi.visible()).toBe(true);
			expect(storiesUi.location()).toEqual({ project: "/repo", connectionId });
			expect(storiesUi.takeTarget("/repo", connectionId === "remote-a" ? "remote-b" : "remote-a")).toBeNull();
			expect(storiesUi.takeTarget("/repo", connectionId)).toEqual({
				project: "/repo",
				connectionId,
				planId: "plan-1",
				storyId: "story-1",
			});
		}
	});

	// Catches: the palette reaching workflows only through planning.
	it("opens Workflows for the active repository from the palette", () => {
		vi.mocked(invoke).mockResolvedValue(undefined);
		const entry = getActionEntries({} as ShortcutHandlers).find((candidate) => candidate.id === "workflows");
		expect(entry?.label).toBe("Workflows");
		repositoriesStore.add({ path: "/repo-workflows", displayName: "Workflows Repo" });
		repositoriesStore.setActive("/repo-workflows");
		entry?.execute();
		expect(workflowsUi.visible()).toBe(true);
		expect(workflowsUi.project()).toBe("/repo-workflows");
	});
});
