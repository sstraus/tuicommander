/**
 * Each mounted repository registers how to open its GitHub panel on one PR. A surface
 * outside the repository tree (the Agents section) opens a PR there instead of in a
 * popover far from the click.
 */
type Opener = (branch: string) => boolean;

const openers = new Map<string, Opener>();

export const githubPanelOpeners = {
	/** Returns the unregister function. */
	register(repoPath: string, opener: Opener): () => void {
		openers.set(repoPath, opener);
		return () => {
			if (openers.get(repoPath) === opener) openers.delete(repoPath);
		};
	},
	/** False when the repository is not mounted or its panel does not list the PR. */
	open(repoPath: string, branch: string): boolean {
		return openers.get(repoPath)?.(branch) ?? false;
	},
};
