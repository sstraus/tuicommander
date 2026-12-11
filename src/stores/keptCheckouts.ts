import { invoke } from "../invoke";
import { appLogger } from "./appLogger";
import { repositoriesStore } from "./repositories";

/** Read-only sidebar projection. The backend owns the fingerprint and expiry. */
export const keptCheckoutsStore = {
	isKept(repoPath: string, branch: string): boolean {
		const id = repositoriesStore.workspaceIdOnBranch(repoPath, branch);
		return id != null && repositoriesStore.get(repoPath)?.workspaces[id]?.cleanupKept === true;
	},
	async reset(repoPath: string, branch: string): Promise<void> {
		const workspaceId = repositoriesStore.workspaceIdOnBranch(repoPath, branch);
		if (!workspaceId) return;
		try {
			await invoke("workspace_cleanup_keep", { repoPath, workspaceId, kept: false });
			repositoriesStore.setWorkspace(repoPath, workspaceId, { cleanupKept: false });
			repositoriesStore.bumpGitRevision(repoPath);
		} catch (error) {
			appLogger.error("git", "Could not reset worktree Keep", error);
		}
	},
};
