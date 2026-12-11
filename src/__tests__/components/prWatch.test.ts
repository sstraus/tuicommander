import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../mocks/tauri";

const { refresh } = vi.hoisted(() => ({ refresh: vi.fn(async () => {}) }));

vi.mock("../../components/PrDiffTab/useReviewSession", async () => {
	const { createSignal: signal } = await import("solid-js");
	const [list, setList] = signal<unknown[]>([]);
	(globalThis as Record<string, unknown>).__setWatchThreads = setList;
	return {
		createReviewSession: () => ({ threads: list, refresh, loading: () => false, error: () => null }),
	};
});

import { createPrWatch } from "../../components/GitPanel/prWatch";
import { buildPrStatus } from "../../dev/presets";
import { githubStore } from "../../stores/github";
import { prTabStore } from "../../stores/prTab";

const repoPath = "/watch/repo";
const branch = "feature/watch";
const setWatchThreads = (next: unknown[]) =>
	((globalThis as Record<string, unknown>).__setWatchThreads as (v: unknown[]) => void)(next);
const thread = (login: string, createdAt: string) => ({
	id: `${login}-${createdAt}`,
	isResolved: false,
	comments: { nodes: [{ id: "c", body: "x", author: { login, bot: false }, createdAt }] },
});
const status = (updated_at: string, unresolved_threads: number) =>
	githubStore.updateRepoData(repoPath, [
		buildPrStatus(branch, { number: 77, title: "Watch", state: "OPEN", updated_at, unresolved_threads }),
	]);

describe("PR tab watch", () => {
	beforeEach(() => {
		vi.useFakeTimers();
	});

	afterEach(async () => {
		prTabStore.unpin();
		refresh.mockClear();
		try {
			await vi.runOnlyPendingTimersAsync();
		} finally {
			vi.useRealTimers();
		}
	});

	// Catches: a thread read on every poll (API cost) or none after a real change (stale threads).
	it("re-reads threads only when the polled status of the shown PR changes", () => {
		prTabStore.open(repoPath, branch);
		status("2026-12-09T10:00:00Z", 1);
		const dispose = createRoot((dispose) => {
			createPrWatch({ repoPath: () => repoPath, fsRoot: () => repoPath, shown: () => false });
			return dispose;
		});
		expect(refresh).toHaveBeenCalledTimes(1);
		status("2026-12-09T10:00:00Z", 1); // same status, new poll
		expect(refresh).toHaveBeenCalledTimes(1);
		status("2026-12-09T10:05:00Z", 2);
		expect(refresh).toHaveBeenCalledTimes(2);
		dispose();
	});

	// Catches: the badge counting comments the tab already showed, or staying up while the tab is shown.
	it("counts comments newer than the last visit while the tab is not shown", () => {
		prTabStore.open(repoPath, branch);
		status("2026-12-09T11:00:00Z", 1);
		const [shown, setShown] = createSignal(true);
		const { watch, dispose } = createRoot((dispose) => ({
			watch: createPrWatch({ repoPath: () => repoPath, fsRoot: () => repoPath, shown }),
			dispose,
		}));
		setWatchThreads([thread("rev", "2026-01-01T00:00:00Z")]);
		setShown(false);
		expect(watch.badge()).toBe(0);
		const later = new Date(Date.now() + 60_000).toISOString();
		setWatchThreads([thread("rev", "2026-01-01T00:00:00Z"), thread("rev", later)]);
		expect(watch.badge()).toBe(1);
		setShown(true);
		expect(watch.badge()).toBe(0);
		dispose();
	});
});
