/** A comment as the PR tab badge sees it. */
export interface BadgeComment {
	author: { login: string } | null;
	createdAt: string;
}

/**
 * Comments that arrived after the tab was last shown for this PR. Human and bot
 * comments count; the viewer's own never do. Nothing counts before the first visit:
 * an unseen PR has no baseline, and its whole history is not "new".
 */
export function countNewComments(
	comments: Iterable<BadgeComment>,
	lastSeenAt: number | null,
	viewer: string | null,
): number {
	if (lastSeenAt === null) return 0;
	let count = 0;
	for (const comment of comments) {
		if (viewer && comment.author?.login === viewer) continue;
		const at = Date.parse(comment.createdAt);
		if (Number.isFinite(at) && at > lastSeenAt) count++;
	}
	return count;
}

/** The polled PR fields that move when its threads change. A change triggers one thread read. */
export function prStatusKey(pr: {
	updated_at?: string | null;
	unresolved_threads?: number;
	unresolved_threads_truncated?: boolean;
}): string {
	return `${pr.updated_at ?? ""}|${pr.unresolved_threads ?? 0}|${pr.unresolved_threads_truncated ? 1 : 0}`;
}
