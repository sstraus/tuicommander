import { beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";
import { mockInvoke } from "../mocks/tauri";

const { mockRemoveBranch, mockBumpRevision, mockBumpGitRevision, mockGetBranches } = vi.hoisted(() => ({
	mockRemoveBranch: vi.fn(),
	mockBumpRevision: vi.fn(),
	mockBumpGitRevision: vi.fn(),
	mockGetBranches: vi.fn(),
}));

vi.mock("../../stores/repositories", () => ({
	repositoriesStore: {
		removeWorkspace: mockRemoveBranch,
		bumpRevision: mockBumpRevision,
		bumpGitRevision: mockBumpGitRevision,
		get: mockGetBranches,
	},
}));

vi.mock("../../stores/appLogger", () => ({
	appLogger: {
		info: vi.fn(),
		warn: vi.fn(),
		error: vi.fn(),
		debug: vi.fn(),
	},
}));

import { type CleanupConfig, executeCleanup } from "../../hooks/usePostMergeCleanup";

function makeConfig(overrides?: Partial<CleanupConfig>): CleanupConfig {
	return {
		repoPath: "/repo",
		// A linked worktree's id IS its branch, which is what these cases exercise;
		// the same-branch case is asserted separately below with a minted id.
		workspaceId: "feature/login",
		branchName: "feature/login",
		baseBranch: "main",
		steps: [
			{ id: "switch", checked: true },
			{ id: "pull", checked: true },
			{ id: "delete-local", checked: true },
			{ id: "delete-remote", checked: true },
		],
		onStepStart: vi.fn(),
		onStepDone: vi.fn(),
		closeTerminalsForBranch: vi.fn().mockResolvedValue(undefined),
		...overrides,
	};
}

describe("executeCleanup", () => {
	beforeEach(() => {
		vi.clearAllMocks();
		// Default: run_git_command returns { stdout, stderr }, other commands return undefined
		mockInvoke.mockImplementation((cmd: string) => {
			if (cmd === "run_git_command") return Promise.resolve({ stdout: "", stderr: "" });
			return Promise.resolve(undefined);
		});
		mockGetBranches.mockReturnValue({
			workspaces: { "feature/login": { terminals: [] } },
		});
	});

	it("calls steps in order: switch → pull → delete-local → delete-remote", async () => {
		const config = makeConfig();
		await executeCleanup(config);

		// Verify invoke call order
		const calls = mockInvoke.mock.calls.map((c: unknown[]) => c[0]);
		expect(calls).toEqual([
			"switch_branch",
			"run_git_command", // pull
			"delete_local_branch",
			"run_git_command", // push --delete
		]);
	});

	it("skips unchecked steps", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: true },
				{ id: "delete-remote", checked: false },
			],
		});
		await executeCleanup(config);

		const calls = mockInvoke.mock.calls.map((c: unknown[]) => c[0]);
		expect(calls).toEqual(["delete_local_branch"]);
	});

	it("calls switch_branch with stash: true", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: true },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
		});
		await executeCleanup(config);

		expect(mockInvoke).toHaveBeenCalledWith("switch_branch", {
			repoPath: "/repo",
			branchName: "main",
			force: false,
			stash: true,
		});
	});

	it("calls run_git_command with pull --ff-only", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: false },
				{ id: "pull", checked: true },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
		});
		await executeCleanup(config);

		expect(mockInvoke).toHaveBeenCalledWith("run_git_command", {
			path: "/repo",
			args: ["pull", "--ff-only"],
		});
	});

	it("calls closeTerminalsForBranch then delete_local_branch", async () => {
		const closeTerminals = vi.fn().mockResolvedValue(undefined);
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: true },
				{ id: "delete-remote", checked: false },
			],
			closeTerminalsForBranch: closeTerminals,
		});
		await executeCleanup(config);

		expect(closeTerminals).toHaveBeenCalledWith("/repo", "feature/login");
		expect(mockInvoke).toHaveBeenCalledWith("delete_local_branch", {
			repoPath: "/repo",
			branchName: "feature/login",
			workspaceId: "feature/login",
			keepWorktree: false,
		});
		// closeTerminals was called before delete
		const closeOrder = closeTerminals.mock.invocationCallOrder[0];
		const deleteOrder = mockInvoke.mock.invocationCallOrder[0];
		expect(closeOrder).toBeLessThan(deleteOrder);
	});

	it("calls run_git_command with push --delete for remote branch", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: true },
			],
		});
		await executeCleanup(config);

		expect(mockInvoke).toHaveBeenCalledWith("run_git_command", {
			path: "/repo",
			args: ["push", "origin", "--delete", "feature/login"],
		});
	});

	// Catches review #167: a fork PR's head name is a base-repo branch name; pushing the
	// delete to origin would remove an unrelated (possibly default) branch.
	it("never pushes a branch delete for a fork pull request", async () => {
		const config = makeConfig({
			isCrossRepository: true,
			steps: [{ id: "delete-remote", checked: true }],
		});
		expect(await executeCleanup(config)).toBe(true);
		expect(mockInvoke).not.toHaveBeenCalledWith(
			"run_git_command",
			expect.objectContaining({ args: expect.arrayContaining(["--delete"]) }),
		);
	});

	it("reports per-step status via callbacks", async () => {
		const onStepStart = vi.fn();
		const onStepDone = vi.fn();
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: true },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
			onStepStart,
			onStepDone,
		});
		await executeCleanup(config);

		expect(onStepStart).toHaveBeenCalledWith("switch");
		expect(onStepDone).toHaveBeenCalledWith("switch", "success", undefined);
	});

	it("reports error status when a step fails", async () => {
		mockInvoke.mockRejectedValueOnce(new Error("branch checkout conflict"));
		const onStepStart = vi.fn();
		const onStepDone = vi.fn();
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: true },
				{ id: "pull", checked: true },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
			onStepStart,
			onStepDone,
		});
		await executeCleanup(config);

		expect(onStepDone).toHaveBeenCalledWith("switch", "error", "branch checkout conflict");
		// pull should not have been attempted after switch error
		expect(onStepStart).not.toHaveBeenCalledWith("pull");
	});

	// Catches: callers cannot tell a failed cleanup from a clean one and close the dialog on the errors (review #86).
	it("resolves false when a step failed and true when every step succeeded", async () => {
		const steps = [
			{ id: "switch" as const, checked: true },
			{ id: "pull" as const, checked: false },
			{ id: "delete-local" as const, checked: false },
			{ id: "delete-remote" as const, checked: false },
		];
		expect(await executeCleanup(makeConfig({ steps }))).toBe(true);
		mockInvoke.mockRejectedValueOnce(new Error("branch checkout conflict"));
		expect(await executeCleanup(makeConfig({ steps }))).toBe(false);
	});

	it("handles 'remote ref does not exist' as success", async () => {
		mockInvoke
			.mockResolvedValueOnce(undefined) // switch
			.mockResolvedValueOnce({ stdout: "", stderr: "" }) // pull
			.mockResolvedValueOnce(undefined) // delete-local
			.mockRejectedValueOnce("error: remote ref does not exist"); // delete-remote

		const onStepDone = vi.fn();
		const config = makeConfig({ onStepDone });
		await executeCleanup(config);

		expect(onStepDone).toHaveBeenCalledWith("delete-remote", "success", undefined);
	});

	it("calls removeWorkspace and bumpRevision after local branch delete", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: true },
				{ id: "delete-remote", checked: false },
			],
		});
		await executeCleanup(config);

		expect(mockRemoveBranch).toHaveBeenCalledWith("/repo", "feature/login");
		expect(mockBumpGitRevision).toHaveBeenCalledWith("/repo");
	});

	it("runs stash pop after switch when unstash is true", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: true },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
			unstash: true,
		});
		await executeCleanup(config);

		const calls = mockInvoke.mock.calls.map((c: unknown[]) => c[0]);
		expect(calls).toEqual(["switch_branch", "run_git_command"]);
		expect(mockInvoke).toHaveBeenCalledWith("run_git_command", {
			path: "/repo",
			args: ["stash", "pop"],
		});
	});

	it("does not run stash pop when unstash is false", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: true },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
			unstash: false,
		});
		await executeCleanup(config);

		const calls = mockInvoke.mock.calls.map((c: unknown[]) => c[0]);
		expect(calls).toEqual(["switch_branch"]);
	});

	it("handles no remote tracking branch gracefully", async () => {
		mockInvoke.mockRejectedValueOnce("error: unable to delete 'feature/login': remote ref does not exist");

		const onStepDone = vi.fn();
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: true },
			],
			onStepDone,
		});
		await executeCleanup(config);

		expect(onStepDone).toHaveBeenCalledWith("delete-remote", "success", undefined);
	});

	it("calls finalize_merged_worktree for worktree step", async () => {
		const config = makeConfig({
			steps: [
				{ id: "worktree", checked: true },
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
			worktreeAction: "archive",
		});
		await executeCleanup(config);

		// A clean checkout does not need permission to discard dirty files.
		expect(mockInvoke).toHaveBeenCalledWith("finalize_merged_worktree", {
			repoPath: "/repo",
			workspaceId: "feature/login",
			action: "archive",
			force: false,
		});
	});

	it("passes force only when the worktree has dirty files", async () => {
		const config = makeConfig({
			steps: [{ id: "worktree", checked: true }],
			worktreeAction: "delete",
		});
		(config as CleanupConfig & { worktreeDirty: boolean }).worktreeDirty = true;
		(config as CleanupConfig & { worktreeFingerprint: string }).worktreeFingerprint = "confirmed-worktree";
		await executeCleanup(config);

		expect(mockInvoke).toHaveBeenCalledWith("finalize_merged_worktree", {
			repoPath: "/repo",
			workspaceId: "feature/login",
			action: "delete",
			force: true,
			expectedFingerprint: "confirmed-worktree",
		});
	});

	it("shows the branch-retained warning from forced cleanup", async () => {
		mockInvoke.mockResolvedValueOnce({
			action: "deleted",
			branch_delete_warning: "branch has unmerged commits",
		});
		const onStepNote = vi.fn();
		await executeCleanup(
			makeConfig({
				steps: [{ id: "worktree", checked: true }],
				worktreeAction: "delete",
				onStepNote,
			}),
		);

		expect(onStepNote).toHaveBeenCalledWith("worktree", expect.stringContaining("unmerged commits"));
	});

	it("does not delete a branch that worktree cleanup kept after proof failed", async () => {
		mockInvoke.mockResolvedValueOnce({ action: "deleted", branch_delete_warning: "branch has unmerged commits" });
		const onStepNote = vi.fn();
		const onStepDone = vi.fn();
		await executeCleanup(
			makeConfig({
				steps: [
					{ id: "worktree", checked: true },
					{ id: "delete-local", checked: true },
				],
				worktreeAction: "delete",
				onStepNote,
				onStepDone,
			}),
		);
		expect(mockInvoke).not.toHaveBeenCalledWith("delete_local_branch", expect.anything());
		expect(onStepNote).toHaveBeenCalledWith("delete-local", expect.stringContaining("Branch kept"));
		expect(onStepDone).toHaveBeenCalledWith("delete-local", "error", expect.stringContaining("Branch kept"));
	});

	it("stops cleanup when worktree state changes after confirmation", async () => {
		mockInvoke.mockResolvedValueOnce({ action: "needs_confirmation" });
		const onStepDone = vi.fn();
		await executeCleanup(
			makeConfig({
				steps: [
					{ id: "worktree", checked: true },
					{ id: "delete-local", checked: true },
				],
				worktreeAction: "delete",
				onStepDone,
			}),
		);
		expect(onStepDone).toHaveBeenCalledWith("worktree", "error", expect.stringContaining("changed"));
		expect(mockInvoke).not.toHaveBeenCalledWith("delete_local_branch", expect.anything());
	});

	it("calls finalize_merged_worktree with 'delete' action", async () => {
		const config = makeConfig({
			steps: [
				{ id: "worktree", checked: true },
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
			worktreeAction: "delete",
		});
		await executeCleanup(config);

		expect(mockInvoke).toHaveBeenCalledWith("finalize_merged_worktree", {
			repoPath: "/repo",
			workspaceId: "feature/login",
			action: "delete",
			force: false,
		});
	});

	it("skips worktree step when worktreeAction is not set", async () => {
		const config = makeConfig({
			steps: [
				{ id: "worktree", checked: true },
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
		});
		await executeCleanup(config);

		expect(mockInvoke).not.toHaveBeenCalledWith("finalize_merged_worktree", expect.anything());
	});

	/**
	 * Regression test for the "Keep worktree" bug.
	 *
	 * When the user unchecks the "Archive/Delete worktree" step in
	 * PostMergeCleanupDialog while leaving "Delete local branch" checked,
	 * executeCleanup must pass `keepWorktree: true` to the
	 * `delete_local_branch` command so the Rust side skips its cascade and
	 * preserves the worktree directory.
	 */
	it("passes keepWorktree: true when user unchecks the worktree step", async () => {
		const config = makeConfig({
			steps: [
				{ id: "worktree", checked: false }, // user KEEPS the worktree
				{ id: "switch", checked: false },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: true }, // still wants branch gone
				{ id: "delete-remote", checked: false },
			],
			worktreeAction: "archive",
		});
		await executeCleanup(config);

		expect(mockInvoke).toHaveBeenCalledWith("delete_local_branch", {
			repoPath: "/repo",
			branchName: "feature/login",
			workspaceId: "feature/login",
			keepWorktree: true,
		});
	});

	it("calls bumpRevision at the end even without local delete", async () => {
		const config = makeConfig({
			steps: [
				{ id: "switch", checked: true },
				{ id: "pull", checked: false },
				{ id: "delete-local", checked: false },
				{ id: "delete-remote", checked: false },
			],
		});
		await executeCleanup(config);

		expect(mockBumpGitRevision).toHaveBeenCalledWith("/repo");
	});
});
