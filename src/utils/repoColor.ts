import { repoSettingsStore } from "../stores/repoSettings";
import { repositoriesStore, resolveRepoPathFor } from "../stores/repositories";
import { inheritRepoColor, shadeRepoTextColor } from "./repoColorRule";

/** The color set for a repo or its group: swatches and fills. */
export function getRepoColor(repoPath: string): string | undefined {
	return inheritRepoColor(repoSettingsStore.get(repoPath)?.color, repositoriesStore.getGroupForRepo(repoPath)?.color);
}

/** The same color for a repo name; see `shadeRepoTextColor`. */
export function getRepoTextColor(repoPath: string): string | undefined {
	return shadeRepoTextColor(getRepoColor(resolveRepoPathFor(repoPath) ?? repoPath));
}
