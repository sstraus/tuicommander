import { createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import { createReviewSession, type ReviewSession } from "../components/PrDiffTab/useReviewSession";
import { githubStore } from "./github";
import { repositoriesStore } from "./repositories";
import { uiStore } from "./ui";

/** Clean thread sessions kept for recently shown PRs; unfinished review work is not evicted. */
const MAX_CACHED_SESSIONS = 8;
const sessions = new Map<string, ReviewSession>();

/** The PR a surface asked the git panel PR tab to show. */
export interface PrTabTarget {
	repoPath: string;
	branch: string;
}

/** Per-PR bookkeeping of the tab: when it was last shown and which polled status was last read. */
interface PrTrack {
	lastSeenAt: number | null;
	readKey: string | null;
}

const [target, setTarget] = createSignal<PrTabTarget | null>(null);
/** Unsent comment drafts per PR, kept in memory across worktree switches. */
const [drafts, setDrafts] = createStore<Record<string, string | undefined>>({});
/** The running or failed send of a PR's comment; absent when nothing runs and the last send succeeded. */
type PrSend = { busy: true } | { error: string };
const [sends, setSends] = createStore<Record<string, PrSend | undefined>>({});
const [tracks, setTracks] = createStore<Record<string, PrTrack | undefined>>({});
const prKey = (repoPath: string, prNumber: number) => `${repoPath}#${prNumber}`;

/** The branch checked out in the focused worktree. */
export function focusedBranch(repoPath: string, fsRoot: string | null | undefined): string | null {
	const checkout = githubStore.getRemoteStatus(fsRoot || repoPath)?.current_branch;
	if (checkout) return checkout;
	const repo = repositoriesStore.get(repoPath);
	if (!repo) return null;
	const workspaces = Object.values(repo.workspaces);
	const byRoot = fsRoot && fsRoot !== repoPath ? workspaces.find((w) => w.worktreePath === fsRoot) : undefined;
	const active = repo.activeWorkspaceId ? repo.workspaces[repo.activeWorkspaceId] : undefined;
	const mainCheckouts = workspaces.filter((w) => !w.worktreePath);
	const main = mainCheckouts.length === 1 ? mainCheckouts[0] : undefined;
	return (byRoot ?? active ?? main)?.branchName ?? null;
}

/**
 * Which PR the git panel PR tab shows. Without a target the tab follows the
 * focused worktree; `open` pins it to one branch until the focus moves.
 */
export const prTabStore = {
	target,
	/** Open the git panel on the PR tab for `branch` of `repoPath`. Every PR entry point uses this. */
	open(repoPath: string, branch: string): void {
		setTarget({ repoPath, branch });
		uiStore.openGitPanelOnTab("pr");
	},
	/** Drop the pin: the tab follows the focused worktree again. */
	unpin(): void {
		setTarget(null);
	},
	/** The branch the tab shows for this focus: the pin, else the focused worktree's branch. */
	resolve(repoPath: string | null, fsRoot: string | null | undefined): PrTabTarget | null {
		if (!repoPath) return null;
		const pinned = target();
		if (pinned) return pinned;
		const branch = focusedBranch(repoPath, fsRoot);
		return branch ? { repoPath, branch } : null;
	},
	/** The review-thread session of one PR, cached per PR number (least recently used dropped first). */
	sessionFor(repoPath: string, prNumber: number): ReviewSession {
		const key = prKey(repoPath, prNumber);
		let session = sessions.get(key);
		if (session) sessions.delete(key);
		else {
			session = createReviewSession(repoPath, prNumber);
			// An evicted session no longer holds the threads covered by its read claim.
			setTracks(key, (track) => ({ lastSeenAt: track?.lastSeenAt ?? null, readKey: null }));
		}
		sessions.set(key, session);
		for (const old of sessions.keys()) {
			if (sessions.size <= MAX_CACHED_SESSIONS) break;
			const stale = sessions.get(old)!;
			if (old === key || stale.drafts().length || stale.submitting() || stale.busyThreads().size) continue;
			sessions.delete(old);
			setTracks(old, undefined);
		}
		return session;
	},
	/** The unsent comment of the PR's composer. */
	draft(repoPath: string, prNumber: number): string {
		return drafts[prKey(repoPath, prNumber)] ?? "";
	},
	setDraft(repoPath: string, prNumber: number, text: string): void {
		setDrafts(prKey(repoPath, prNumber), text.length ? text : undefined);
	},
	/** True while the PR's comment is being sent. */
	sending(repoPath: string, prNumber: number): boolean {
		const send = sends[prKey(repoPath, prNumber)];
		return !!send && "busy" in send;
	},
	/** Why the PR's last comment was not sent; empty when there is no failure. */
	sendError(repoPath: string, prNumber: number): string {
		const send = sends[prKey(repoPath, prNumber)];
		return send && "error" in send ? send.error : "";
	},
	setSend(repoPath: string, prNumber: number, send: PrSend | undefined): void {
		const key = prKey(repoPath, prNumber);
		// Drop the old state first: a store write merges objects.
		setSends(key, undefined);
		if (send) setSends(key, send);
	},
	/** When the PR tab last showed this PR; null before the first visit. */
	lastSeenAt(repoPath: string, prNumber: number): number | null {
		return tracks[prKey(repoPath, prNumber)]?.lastSeenAt ?? null;
	},
	markSeen(repoPath: string, prNumber: number, at = Date.now()): void {
		setTracks(prKey(repoPath, prNumber), (track) => ({ readKey: track?.readKey ?? null, lastSeenAt: at }));
	},
	/**
	 * Record `statusKey` as read and return true when it differs from the last read:
	 * the caller re-reads the threads only then.
	 */
	claimRead(repoPath: string, prNumber: number, statusKey: string): boolean {
		const key = prKey(repoPath, prNumber);
		if (tracks[key]?.readKey === statusKey) return false;
		setTracks(key, (track) => ({ lastSeenAt: track?.lastSeenAt ?? null, readKey: statusKey }));
		return true;
	},
};

/** Read-only retained-entry counts for bounded-state regression tests. */
export function _prTabCacheSizes(): { sessions: number; tracks: number; drafts: number } {
	return { sessions: sessions.size, tracks: Object.keys(tracks).length, drafts: Object.keys(drafts).length };
}
