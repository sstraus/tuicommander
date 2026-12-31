import "../mocks/tauri";
import { afterEach, expect, it, vi } from "vitest";
import { githubStore } from "../../stores/github";
import { _mergedActivityAccumSize, _resetMergedActivityAccum } from "../../stores/mergedPrActivity";
import { userActivityStore } from "../../stores/userActivity";
import type { BranchPrStatus } from "../../types";
import { activePrStatus } from "../../utils/mergedPrGrace";

function mergedPr(number: number, branch = `merged-${number}`): BranchPrStatus {
	return {
		branch,
		number,
		title: "Merged PR",
		state: "MERGED",
		url: `https://github.com/org/repo/pull/${number}`,
		additions: 0,
		deletions: 0,
		checks: { passed: 0, failed: 0, pending: 0, total: 0 },
		check_details: [],
		author: "reviewer",
		commits: 1,
		mergeable: "MERGEABLE",
		merge_state_status: "CLEAN",
		review_decision: "",
		viewer_did_approve: false,
		labels: [],
		is_draft: false,
		base_ref_name: "main",
		is_cross_repository: false,
		head_ref_oid: "abc1234",
		conflict_state: "clear",
		created_at: "2026-01-01T00:00:00Z",
		updated_at: "2026-01-01T00:00:00Z",
		merge_readiness: "ready",
		merge_commit_allowed: true,
		squash_merge_allowed: true,
		rebase_merge_allowed: true,
		unresolved_threads: 0,
		unresolved_threads_truncated: false,
	};
}

afterEach(() => {
	_resetMergedActivityAccum();
	userActivityStore.reset();
	vi.useRealTimers();
});

// Catches: every historical PR keeping a grace entry after its inventory is replaced.
it("bounds grace entries to current inventories without restarting a present PR's expired grace", () => {
	vi.useFakeTimers();
	vi.setSystemTime(new Date("2026-01-01T00:00:00Z"));
	const repo = "/merged-grace-bounds";
	const otherRepo = `${repo}:other`;
	const pinned = mergedPr(1);
	const other = mergedPr(1);
	githubStore.updateRepoData(otherRepo, [other]);
	activePrStatus(otherRepo, other.branch);
	githubStore.updateRepoData(repo, [pinned]);
	activePrStatus(repo, pinned.branch);
	for (let tick = 0; tick < 60; tick++) {
		vi.advanceTimersByTime(5000);
		userActivityStore.recordActivity();
		activePrStatus(repo, pinned.branch);
	}
	expect(activePrStatus(repo, pinned.branch)).toBeNull();

	for (let number = 2; number <= 20; number++) {
		const current = mergedPr(number, "reused-branch");
		githubStore.updateRepoData(repo, [pinned, current]);
		expect(activePrStatus(repo, current.branch)?.number).toBe(number);
		expect(_mergedActivityAccumSize()).toBe(3);
		expect(activePrStatus(repo, pinned.branch)).toBeNull();
	}

	githubStore.updateRepoData(repo, []);
	expect(_mergedActivityAccumSize()).toBe(1);
	expect(activePrStatus(otherRepo, other.branch)?.number).toBe(1);
	githubStore.updateRepoData(otherRepo, []);
	expect(_mergedActivityAccumSize()).toBe(0);
});
