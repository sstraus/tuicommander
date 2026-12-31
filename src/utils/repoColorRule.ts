import type { RepoGroup } from "../stores/repositories";

/** The repository color rule, free of the desktop stores: the phone reads the same
 *  saved documents and must not pull the settings store into its entry graph. */

/** Color inheritance: repo color > group color > undefined */
export function inheritRepoColor(repoColor?: string, groupColor?: string): string | undefined {
	return repoColor || groupColor || undefined;
}

/** The repo color for text: a repo name drawn in it. The user picks the color
 *  against a dark UI, so a light theme shades it by `--repo-text-shade`
 *  (foreground-tokens.css) to keep it readable; on other themes it is the color as
 *  picked. Swatches and fills keep using the picked color. */
export function shadeRepoTextColor(color: string | undefined): string | undefined {
	return color ? `color-mix(in oklab, ${color}, #000 var(--repo-text-shade, 0%))` : undefined;
}

/** Find which group a repo belongs to (or undefined if ungrouped) */
export function findRepoGroup(repoPath: string, groups: Record<string, RepoGroup>): RepoGroup | undefined {
	return Object.values(groups).find((group) => group.repoOrder.includes(repoPath));
}
