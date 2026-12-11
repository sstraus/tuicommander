import type { ReviewThread } from "../PrDiffTab/reviewThreads";

/** Thread list filters of the PR tab. "mine" = open threads waiting on the viewer. */
export type ThreadFilter = "unresolved" | "mine" | "all";

const lastAuthor = (thread: ReviewThread) => thread.comments.nodes.at(-1)?.author?.login ?? null;

/**
 * An open thread waits on the viewer when someone else spoke last and the
 * viewer owns the PR or already took part in the thread.
 */
export function waitsOnViewer(thread: ReviewThread, viewer: string | null, prAuthor: string | null): boolean {
	if (!viewer || thread.isResolved) return false;
	const last = lastAuthor(thread);
	if (!last || last === viewer) return false;
	return prAuthor === viewer || thread.comments.nodes.some((c) => c.author?.login === viewer);
}

export interface ThreadGroups {
	/** Open threads that pass the filter, in GitHub order. */
	open: ReviewThread[];
	/** Resolved threads, listed collapsed after the open ones; empty under "mine". */
	resolved: ReviewThread[];
}

export function groupThreads(
	threads: ReviewThread[],
	filter: ThreadFilter,
	viewer: string | null,
	prAuthor: string | null,
): ThreadGroups {
	const open = threads.filter((t) => !t.isResolved);
	return {
		open: filter === "mine" ? open.filter((t) => waitsOnViewer(t, viewer, prAuthor)) : open,
		resolved: filter === "mine" ? [] : threads.filter((t) => t.isResolved),
	};
}
