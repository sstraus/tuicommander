import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRepositoryRefreshCoordinator } from "../../hooks/git/createRepositoryRefreshCoordinator";
import { repoSettingsStore } from "../../stores/repoSettings";
import { repositoriesStore } from "../../stores/repositories";

describe("refresh coordinator: orphan review dialog", () => {
	const removeOrphanWorktree = vi.fn();
	let answer!: (confirmed: boolean) => void;
	const confirmOrphanCleanup = vi.fn(() => new Promise<boolean>((resolve) => (answer = resolve)));
	let refresh: (repoPath?: string) => Promise<void>;

	beforeEach(() => {
		for (const path of repositoriesStore.getPaths()) repositoriesStore.remove(path);
		for (const s of repoSettingsStore.getAll()) repoSettingsStore.remove(s.path);
		removeOrphanWorktree.mockReset().mockResolvedValue(undefined);
		confirmOrphanCleanup.mockClear();
		const repo = {
			getInfo: vi.fn(async () => ({ branch: "main", is_git_repo: true })),
			getRepoStructure: vi.fn(async () => ({
				worktree_paths: { main: { branch: "main", path: "/repo", kind: "main" } },
				merged_branches: [],
			})),
			getRepoDiffStats: vi.fn().mockResolvedValue({ diff_stats: {}, last_commit_ts: {}, workspace_statuses: {} }),
			detectOrphanWorktrees: vi.fn().mockResolvedValue([]),
			assessOrphanCleanup: vi.fn(async () => [
				{ path: "/wt/dirty", safe: false, live_sessions: [], dirty_fingerprint: "f1" },
			]),
			beginOrphanCleanup: vi.fn().mockResolvedValue(undefined),
			pendingOrphanCleanupAnswer: vi.fn().mockResolvedValue(null),
			clearOrphanCleanup: vi.fn().mockResolvedValue(undefined),
			removeOrphanWorktree,
			getWorkspaceLifecycle: vi.fn(),
			finalizeMergedWorktree: vi.fn(),
		};
		const c = createRepositoryRefreshCoordinator({
			repo,
			dialogs: { confirmOrphanCleanup },
			closeTerminal: vi.fn(),
			closeTerminalsInWorktree: vi.fn().mockResolvedValue(undefined),
			setStatusInfo: vi.fn(),
		} as unknown as Parameters<typeof createRepositoryRefreshCoordinator>[0]);
		refresh = c.refreshAllBranchStats;
		repositoriesStore.add({ path: "/repo", displayName: "Repo" });
		repositoriesStore.setWorkspace("/repo", "main", { worktreePath: "/repo" });
		repoSettingsStore.getOrCreate("/repo", "Repo");
		repoSettingsStore.update("/repo", { orphanCleanup: "ask" });
	});

	afterEach(() => {
		repositoriesStore._testCancelPendingSave();
	});

	// Catches: the no-timeout review dialog awaited inside the per-repo single-flight refresh, so
	// add-repo and branch switch (which await the refresh) hang until the user answers.
	it("settles the refresh while the review dialog is still open, then removes on confirmation", async () => {
		await refresh("/repo");
		await vi.waitFor(() => expect(confirmOrphanCleanup).toHaveBeenCalledTimes(1));
		expect(removeOrphanWorktree).not.toHaveBeenCalled();

		answer(true);
		await vi.waitFor(() => expect(removeOrphanWorktree).toHaveBeenCalledTimes(1));
	});
});
