import { invoke } from "../invoke";
import type { MergeStrategy } from "../stores/repoDefaults";
import type { BranchPrStatus } from "../types";
import { hasErrorCode } from "./errorCode";

const MERGE_METHODS = ["merge", "squash", "rebase"] as const;

/** Pick the merge method for a PR based on repo-allowed methods and user preference.
 *  Falls back to the first allowed method if preferred is not permitted.
 *  Note: merge_commit_allowed/squash_merge_allowed/rebase_merge_allowed reflect
 *  repo-level settings but may not account for branch protection rulesets —
 *  callers should handle 405 errors from GitHub as a signal to update the strategy. */
export function effectiveMergeMethod(pr: BranchPrStatus, preferred: MergeStrategy): MergeStrategy {
	const allowed: Record<string, boolean> = {
		merge: pr.merge_commit_allowed,
		squash: pr.squash_merge_allowed,
		rebase: pr.rebase_merge_allowed,
	};
	if (allowed[preferred]) return preferred;
	for (const method of ["squash", "rebase", "merge"] as const) {
		if (allowed[method]) return method;
	}
	return preferred; // all false shouldn't happen — send preferred anyway
}

/** Whether the Approve button should be shown for a PR.
 *  Hidden when: not open, draft, already approved overall, the viewer is the PR
 *  author (GitHub rejects self-approval with 422), or the viewer already approved
 *  (overall review_decision may still be REVIEW_REQUIRED for other reviewers). */
export function canApprovePr(pr: BranchPrStatus, viewerLogin: string | null): boolean {
	// Identity not yet resolved: hide the button rather than risk offering it on
	// the viewer's own PR (which GitHub rejects with a 422). `author !== null`
	// would otherwise be true and leak the button until viewerLogin loads.
	if (viewerLogin === null) return false;
	return (
		pr.state?.toUpperCase() === "OPEN" &&
		!pr.is_draft &&
		pr.review_decision !== "APPROVED" &&
		!pr.viewer_did_approve &&
		pr.author !== viewerLogin
	);
}

/** Whether GitHub refused the merge method (backend code `method_not_allowed`). */
export function isMergeMethodNotAllowed(error: unknown): boolean {
	return hasErrorCode(error, "method_not_allowed");
}

/** Whether the merge was refused because the PR head moved since the user reviewed it
 *  (backend code `head_changed`). Never retry: the new commits were not seen. */
export function isMergeHeadChanged(error: unknown): boolean {
	return hasErrorCode(error, "head_changed");
}

/** Whether GitHub says the PR was already merged (backend code `already_merged`). A 405 "not mergeable"
 *  or a 409 (conflict, head modified) is a refusal of an open PR, never a merged one. */
export function isAlreadyMerged(error: unknown): boolean {
	return hasErrorCode(error, "already_merged");
}

/** Try to merge a PR, automatically falling back through all merge methods on 405.
 *  Every attempt is pinned to `expectedHeadSha` (the head the user saw).
 *  Returns the method that succeeded. Throws on non-405 errors or if all methods fail. */
export async function mergeWithFallback(
	repoPath: string,
	prNumber: number,
	preferred: MergeStrategy,
	expectedHeadSha: string,
): Promise<MergeStrategy> {
	const methodOrder = [preferred, ...MERGE_METHODS.filter((m) => m !== preferred)];
	let lastError: unknown;
	for (const method of methodOrder) {
		try {
			await invoke("merge_pr_via_github", {
				repoPath,
				prNumber,
				mergeMethod: method,
				expectedHeadSha,
			});
			return method;
		} catch (e) {
			if (isMergeMethodNotAllowed(e)) {
				lastError = e;
				continue;
			}
			throw e;
		}
	}
	throw lastError;
}
