import "@testing-library/jest-dom/vitest";
import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("../../invoke", () => ({
	invoke: vi.fn(() => Promise.resolve(null)),
	listen: vi.fn(() => Promise.resolve(() => {})),
}));

import { Sidebar } from "../../components/Sidebar/Sidebar";
import { useAppShortcutHandlers } from "../../hooks/useAppShortcutHandlers";
import { agentsSection } from "../../stores/agentsSection";
import { repositoriesStore as repos } from "../../stores/repositories";
import { terminalsStore as terminals } from "../../stores/terminals";

import { makeTerminal } from "../helpers/store";

describe("Needs you", () => {
	afterEach(() => {
		agentsSection._testStopTracking();
		repos._testCancelPendingSave();
	});

	// Catches: the sidebar excludes errors while the header/repository/shortcut
	// use a second list, or stale legacy awaitingInput overrides backend activity.
	it("keeps_question_and_error_agents_in_the_same_sidebar_counts_and_jump_list", async () => {
		repos.add({ path: "/repo", displayName: "repo" });
		repos.setWorkspace("/repo", "main", { branchName: "main" });
		const question = terminals.add(makeTerminal({ name: "question-agent", agentType: "claude" }));
		const error = terminals.add(makeTerminal({ name: "error-agent", agentType: "claude" }));
		for (const id of [question, error]) repos.addTerminalToWorkspace("/repo", "main", id);
		terminals.update(question, { sessionActivity: "question", questionText: "Ship it?", lastActivityAt: 1000 });
		terminals.update(error, { sessionActivity: "error", lastActivityAt: 2000 });
		agentsSection.setCollapsed(false);
		repos.toggleExpanded("/repo");
		const noop = () => {};
		render(() => (
			<>
				<Sidebar
					onBranchSelect={noop}
					onAddTerminal={noop}
					onRemoveBranch={noop}
					onRenameBranch={noop}
					onAddWorktree={noop}
					onAddRepo={noop}
					onRepoSettings={noop}
					onRemoveRepo={noop}
					onOpenSettings={noop}
				/>
			</>
		));
		const needsYou = within(screen.getByTestId("agents-needs-you"));
		expect(needsYou.getByText("question-agent")).toBeInTheDocument();
		expect(needsYou.getByText("error-agent")).toBeInTheDocument();
		expect(within(screen.getByTestId("agents-active")).queryByText("error-agent")).toBeNull();
		expect(within(screen.getByTestId("agents-section-toggle")).getByTitle("Needs you")).toHaveTextContent("2");
		expect(needsYou.getByText("blocked")).toBeInTheDocument();
		expect(screen.getByTestId("repo-needs-you-count")).toHaveTextContent("2 need you");
		expect(screen.queryByTestId("needs-you-banner")).toBeNull();

		fireEvent.click(needsYou.getByText("error-agent"));
		expect(terminals.state.activeId).toBe(error);
		const handlers = useAppShortcutHandlers({
			terminalLifecycle: {},
			gitOps: {},
			splitPanes: {},
			quickSwitcher: {},
		} as Parameters<typeof useAppShortcutHandlers>[0]);
		handlers.jumpWaitingTerminal?.();
		expect(terminals.state.activeId).toBe(question);
		handlers.jumpWaitingTerminal?.();
		expect(terminals.state.activeId).toBe(error);

		// Clearing backend activity retracts every count even with legacy awaitingInput set.
		terminals.update(error, { sessionActivity: "idle", awaitingInput: "question" });
		expect(needsYou.queryByText("error-agent")).toBeNull();
		expect(within(screen.getByTestId("agents-section-toggle")).getByTitle("Needs you")).toHaveTextContent("1");
		expect(screen.getByTestId("repo-needs-you-count")).toHaveTextContent("1 need you");
		terminals.update(question, { sessionActivity: "idle" });
		expect(within(screen.getByTestId("agents-section-toggle")).queryByTitle("Needs you")).toBeNull();
		// The jump schedules the sidebar reveal for the next frame.
		await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
	});
});
