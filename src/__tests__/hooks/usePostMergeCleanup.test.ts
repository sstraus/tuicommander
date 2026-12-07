import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";
import { mockInvoke } from "../mocks/tauri";

const { bump, remove } = vi.hoisted(() => ({ bump: vi.fn(), remove: vi.fn() }));
vi.mock("../../stores/repositories", () => ({ repositoriesStore: { bumpGitRevision: bump } }));
vi.mock("../../stores/terminalOwnership", () => ({ removeWorktreeWorkspace: remove, closeWorktreeTerminals: vi.fn() }));

import { type CleanupConfig, executeCleanup, usePostMergeCleanup } from "../../hooks/usePostMergeCleanup";

const config = (overrides: Partial<CleanupConfig> = {}): CleanupConfig => ({
	repoPath: "/repo",
	workspaceId: "checkout-id",
	branchName: "feature",
	baseBranch: "main",
	steps: [
		{ id: "switch", checked: true },
		{ id: "delete-local", checked: true },
	],
	onStepStart: vi.fn(),
	onStepDone: vi.fn(),
	onStepNote: vi.fn(),
	...overrides,
});

beforeEach(() => {
	vi.clearAllMocks();
});

describe("backend post-merge cleanup report", () => {
	// Catches: the client reconstructs raw Git commands or loses the exact workspace identity.
	it("submits one typed request and renders the backend report", async () => {
		mockInvoke.mockResolvedValue([
			{ id: "switch", error: null, note: null },
			{ id: "delete-local", error: null, note: null },
		]);
		const request = config();
		expect(await executeCleanup(request)).toBe(true);
		expect(mockInvoke).toHaveBeenCalledExactlyOnceWith("post_merge_cleanup", {
			request: {
				repoPath: "/repo",
				workspaceId: "checkout-id",
				branchName: "feature",
				baseBranch: "main",
				steps: ["switch", "delete-local"],
				keepWorktree: false,
				isCrossRepository: false,
				worktreeAction: undefined,
				worktreeDirty: false,
				worktreeFingerprint: undefined,
				unstash: false,
			},
		});
		expect(request.onStepDone).toHaveBeenCalledWith("delete-local", "success", undefined);
		expect(remove).toHaveBeenCalledWith("/repo", "checkout-id");
		expect(bump).toHaveBeenCalledWith("/repo");
	});

	// Catches: deleting the row when the unchecked worktree must remain as a detached checkout.
	it("preserves an unchecked worktree and forwards force proof without interpreting it", async () => {
		mockInvoke.mockResolvedValue([{ id: "delete-local", error: null, note: "Worktree kept" }]);
		const request = config({
			steps: [
				{ id: "worktree", checked: false },
				{ id: "delete-local", checked: true },
			],
			worktreeDirty: true,
			worktreeFingerprint: "confirmed-state",
		});
		expect(await executeCleanup(request)).toBe(true);
		expect(mockInvoke.mock.calls[0][1].request).toMatchObject({
			keepWorktree: true,
			worktreeDirty: true,
			worktreeFingerprint: "confirmed-state",
		});
		expect(request.onStepNote).toHaveBeenCalledWith("delete-local", "Worktree kept");
		expect(remove).not.toHaveBeenCalled();
	});

	// Catches: a shortened failure report is treated as complete and the error dialog disappears.
	it("keeps the dialog open when the backend stops at a failed step", async () => {
		mockInvoke.mockResolvedValue([{ id: "switch", error: "missing base", note: null }]);
		const request = config();
		expect(await executeCleanup(request)).toBe(false);
		expect(request.onStepDone).toHaveBeenCalledWith("switch", "error", "missing base");
		expect(remove).not.toHaveBeenCalled();
	});

	// Catches: a failed cleanup leaves the controller executing or dismisses its error dialog.
	it("finishes executing but preserves the failed-step report and dialog", async () => {
		mockInvoke.mockResolvedValue([{ id: "switch", error: "cannot switch", note: "checkout stays" }]);
		let dispose = () => {};
		const dismiss = vi.fn();
		const controller = createRoot((cleanup) => {
			dispose = cleanup;
			return usePostMergeCleanup(() => config(), dismiss);
		});
		try {
			await controller.execute(config().steps.map((step) => ({ ...step, label: step.id })));
			expect(controller.executing()).toBe(false);
			expect(controller.stepStatuses().switch).toBe("error");
			expect(controller.stepStatuses()["delete-local"]).toBeUndefined();
			expect(controller.stepErrors().switch).toBe("cannot switch");
			expect(controller.stepNotes().switch).toBe("checkout stays");
			expect(dismiss).not.toHaveBeenCalled();
		} finally {
			dispose();
		}
	});
});
