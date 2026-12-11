import { type Accessor, createEffect, createMemo } from "solid-js";
import { githubStore } from "../../stores/github";
import { prTabStore } from "../../stores/prTab";
import { countNewComments, prStatusKey } from "./prBadge";

export interface PrWatchOptions {
	/** Canonical repo path; null while the git panel is hidden. */
	repoPath: Accessor<string | null>;
	fsRoot: Accessor<string | null | undefined>;
	/** True while the PR tab is the visible tab. */
	shown: Accessor<boolean>;
}

/**
 * Keeps the threads of the PR the tab shows current and counts what is new for the badge.
 * Threads are read only for that one PR, and only when its polled status changed since
 * the last read (the poller already pays for the status; a read per poll would not scale).
 */
export function createPrWatch(opts: PrWatchOptions): { badge: Accessor<number> } {
	const pr = createMemo(() => {
		const target = prTabStore.resolve(opts.repoPath(), opts.fsRoot());
		const data = target ? githubStore.getBranchPrData(target.repoPath, target.branch) : null;
		return target && data ? { repoPath: target.repoPath, data } : null;
	});
	const session = createMemo(() => {
		const current = pr();
		return current ? prTabStore.sessionFor(current.repoPath, current.data.number) : null;
	});

	createEffect(() => {
		const current = pr();
		const threads = session();
		if (!current || !threads) return;
		if (prTabStore.claimRead(current.repoPath, current.data.number, prStatusKey(current.data))) {
			void threads.refresh();
		}
	});

	// While the tab is visible, everything it shows counts as seen, including threads read meanwhile.
	createEffect(() => {
		const current = pr();
		const threads = session();
		if (!current || !threads || !opts.shown()) return;
		threads.threads();
		prTabStore.markSeen(current.repoPath, current.data.number);
	});

	const badge = () => {
		const current = pr();
		const threads = session();
		if (!current || !threads || opts.shown()) return 0;
		return countNewComments(
			threads.threads().flatMap((thread) => thread.comments.nodes),
			prTabStore.lastSeenAt(current.repoPath, current.data.number),
			githubStore.state.viewerLogin,
		);
	};
	return { badge };
}
