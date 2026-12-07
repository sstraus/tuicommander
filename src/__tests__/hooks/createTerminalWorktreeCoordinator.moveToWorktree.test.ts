import { afterEach, describe, expect, it, vi } from "vitest";
import { createTerminalWorktreeCoordinator } from "../../hooks/git/createTerminalWorktreeCoordinator";
import { activityStore } from "../../stores/activityStore";
import { terminalsStore } from "../../stores/terminals";
import { toastsStore } from "../../stores/toasts";

afterEach(() => {
	for (const toast of [...toastsStore.toasts]) toastsStore.remove(toast.id);
	activityStore._testCancelPendingSave();
});

function terminal(agentType: "claude" | null) {
	const id = terminalsStore.add({ name: "t", sessionId: "s-move", fontSize: 14, cwd: "/repo", awaitingInput: null });
	if (agentType) terminalsStore.update(id, { agentType });
	return id;
}

describe("moveTerminalToWorktree", () => {
	// Catches: the cd text is typed into a running agent's composer instead of a shell.
	it("does not write cd into a terminal that runs an agent, and tells the user why", async () => {
		const writePty = vi.fn().mockResolvedValue(undefined);
		const coordinator = createTerminalWorktreeCoordinator({ refreshBranches: vi.fn(), writePty });
		await coordinator.moveTerminalToWorktree(terminal("claude"), "/wt");
		expect(writePty).not.toHaveBeenCalled();
		expect(toastsStore.toasts.map((t) => `${t.title} ${t.message}`).join("\n")).toMatch(/agent/i);
	});

	// Catches: the guard also blocks plain shells.
	it("still writes cd into a plain shell", async () => {
		const writePty = vi.fn().mockResolvedValue(undefined);
		const coordinator = createTerminalWorktreeCoordinator({ refreshBranches: vi.fn(), writePty });
		await coordinator.moveTerminalToWorktree(terminal(null), "/wt");
		expect(writePty).toHaveBeenCalledWith("s-move", "cd '/wt'\n");
	});
});
