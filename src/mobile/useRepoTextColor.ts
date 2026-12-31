import { createSignal, onCleanup } from "solid-js";
import { invoke } from "../invoke";
import { settingsRefresh } from "../services/settingsRefresh";
import type { RepoGroup, RepositoryState } from "../stores/repositories";
import { migrateRepoWorkspaces } from "../stores/workspaceIdentity";
import { findRepoGroup, inheritRepoColor, shadeRepoTextColor } from "../utils/repoColorRule";
import { resolveRepoOwnerIn } from "../utils/repoOwnership";

interface RepositoryDocument {
	repos?: Record<string, RepositoryState>;
	groups?: Record<string, RepoGroup>;
}

interface RepoSettingsDocument {
	repos?: Record<string, { color?: string }>;
}

/**
 * The text color of the repository that owns a path, live with the desktop setting.
 *
 * Reads the two saved documents without `repositoriesStore.hydrate()`: that call
 * also replaces the backend's hot repository list with the repositories that have
 * a terminal tab in this client, and the phone has none.
 */
export function useRepoTextColor(): (path: string | null) => string | undefined {
	const [repositories, setRepositories] = createSignal<RepositoryDocument>({});
	const [settings, setSettings] = createSignal<RepoSettingsDocument>({});

	onCleanup(
		settingsRefresh.register({
			section: "repositories_registration",
			read: () => invoke<RepositoryDocument>("load_repositories"),
			apply: ({ repos = {}, groups }) => {
				for (const repo of Object.values(repos)) repo.workspaces = migrateRepoWorkspaces(repo);
				setRepositories({ repos, groups });
			},
		}),
	);
	onCleanup(
		settingsRefresh.register({
			section: "repositories",
			read: () => invoke<RepoSettingsDocument>("load_repo_settings"),
			apply: setSettings,
		}),
	);

	return (path) => {
		const { repos = {}, groups = {} } = repositories();
		const repoPath = resolveRepoOwnerIn(path, repos)?.repoPath ?? path;
		if (!repoPath) return undefined;
		return shadeRepoTextColor(
			inheritRepoColor(settings().repos?.[repoPath]?.color, findRepoGroup(repoPath, groups)?.color),
		);
	};
}
