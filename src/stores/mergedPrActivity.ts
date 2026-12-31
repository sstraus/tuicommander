import type { BranchPrStatus } from "../types";

/** Accumulated activity time (ms) per merged PR, keyed by `repoPath:branch:prNumber`.
 *  Tracks how long the user has been active since the merged PR was first seen. */
export const mergedActivityAccum = new Map<string, { repoPath: string; ms: number; lastCheck: number }>();

/** Reset merged activity accumulators (for testing) */
export function _resetMergedActivityAccum(): void {
	mergedActivityAccum.clear();
}

/** Keep expiry markers only for PRs that are still in the latest repo inventory. */
export function pruneMergedPrGrace(repoPath: string, prs: BranchPrStatus[]): void {
	const current = new Set(prs.map((pr) => `${repoPath}:${pr.branch}:${pr.number}`));
	for (const [key, entry] of mergedActivityAccum) {
		if (entry.repoPath === repoPath && !current.has(key)) mergedActivityAccum.delete(key);
	}
}

/** Read-only retained-entry count for bounded-state regression tests. */
export function _mergedActivityAccumSize(): number {
	return mergedActivityAccum.size;
}
