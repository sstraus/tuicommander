import { batch } from "solid-js";
import { invoke } from "../../invoke";
import { appLogger } from "../../stores/appLogger";
import { repoDefaultsStore } from "../../stores/repoDefaults";
import { repoSettingsStore } from "../../stores/repoSettings";
import { type RepositoryState, repositoriesStore } from "../../stores/repositories";
import { closeWorktreeTerminals, removeWorktreeWorkspace } from "../../stores/terminalOwnership";
import { terminalsStore } from "../../stores/terminals";
import { timeBatch } from "../../utils/perfTrace";

/** The backend's removal verdict for one detached checkout. `live_sessions` lists the sessions
 *  still working inside it; a checkout with any is never `safe`. */
export interface OrphanAssessment {
	path: string;
	safe: boolean;
	reason?: string;
	/** The checkout's status + HEAD fingerprint; absent when it is gone or unreadable. */
	dirty_fingerprint?: string;
	live_sessions?: Array<{ session_id: string; name: string }>;
}

interface WorkspaceLifecycleResponse {
	dirty_files: number | null;
	commit_status: import("../../stores/workspaceIdentity").WorkspaceCommitStatus;
	removal_safety: import("../../stores/workspaceIdentity").WorkspaceRemovalSafety;
	error?: string;
}

export interface PendingCreation {
	repoPath: string;
	displayName: string;
	result: {
		name: string;
		path: string;
		workspace_id: string;
		branch: string;
		base_repo: string;
		kind?: "worktree";
	};
}

interface RepositoryRefreshCoordinatorDeps {
	repo: {
		getInfo: (path: string) => Promise<{ branch: string; is_git_repo: boolean }>;
		getRepoStructure: (repoPath: string) => Promise<{
			worktree_paths: Record<string, import("../useRepository").WorkspaceWorktree>;
			detached_worktrees?: import("../useRepository").DetachedWorktree[];
			worktree_diagnostics?: import("../useRepository").WorktreeDiagnostic[];
			merged_branches: string[];
			cleanup_keeps?: Record<string, boolean>;
			archive_refusals?: Record<string, string>;
		}>;
		getRepoDiffStats: (repoPath: string) => Promise<{
			diff_stats: Record<string, { additions: number; deletions: number }>;
			last_commit_ts: Record<string, number | null>;
			workspace_statuses: Record<string, WorkspaceLifecycleResponse>;
		}>;
		assessOrphanCleanup: (repoPath: string) => Promise<OrphanAssessment[]>;
		beginOrphanCleanup: (repoPath: string, paths: string[]) => Promise<string>;
		pendingOrphanCleanupAnswer: (repoPath: string, generation: string) => Promise<boolean | null>;
		clearOrphanCleanup: (repoPath: string, generation: string, kept: boolean) => Promise<void>;
		removeOrphanWorktree: (
			repoPath: string,
			worktreePath: string,
			safeOnly?: boolean,
			confirmedSessions?: string[],
			expectedFingerprint?: string,
		) => Promise<void>;
		getWorkspaceLifecycle: (
			repoPath: string,
			workspaceId: string,
		) => Promise<import("../../stores/workspaceIdentity").WorkspaceLifecycleStatus>;
		finalizeMergedWorktree: (
			repoPath: string,
			workspaceId: string,
			action: "archive" | "delete" | "archive_and_drop_branch",
			force?: boolean,
			expectedFingerprint?: string,
		) => Promise<{ merged: boolean; action: string; archive_path: string | null }>;
	};
	dialogs: {
		confirmOrphanCleanup?: (
			repoPath: string,
			assessments: Array<{ path: string; safe: boolean; reason?: string }>,
			countdownSeconds: number,
		) => Promise<boolean>;
		answerOrphanCleanup?: (repoPath: string, remove: boolean) => void;
	};
	closeTerminal: (id: string, skipConfirm?: boolean) => Promise<void>;
	closeTerminalsInWorktree: (worktreePath: string) => Promise<void>;
	setStatusInfo: (message: string) => void;
}

/** Owns two-phase repository refresh, stale-write guards, cleanup, and creation grace. */
export function createRepositoryRefreshCoordinator(deps: RepositoryRefreshCoordinatorDeps) {
	/** Transition a repo from git to shell mode (e.g. .git was removed) */
	const transitionToShell = (repoPath: string, currentRepo: RepositoryState) => {
		batch(() => {
			// Migrate all terminals to a shell branch. Removal is by KEY: a record's
			// `branchName` is not necessarily its key, and removing by the wrong one
			// leaves the row behind with its terminals already re-homed.
			const allTerminals: string[] = [];
			for (const [workspaceId, workspace] of Object.entries(currentRepo.workspaces)) {
				allTerminals.push(...workspace.terminals);
				repositoriesStore.removeWorkspace(repoPath, workspaceId);
			}
			repositoriesStore.setIsGitRepo(repoPath, false);
			const shellBranch = "shell";
			repositoriesStore.setWorkspace(repoPath, shellBranch, {
				worktreePath: repoPath,
				isMain: true,
				isShell: true,
			});
			for (const termId of allTerminals) {
				repositoriesStore.addTerminalToWorkspace(repoPath, shellBranch, termId);
			}
			repositoriesStore.setActiveWorkspace(repoPath, shellBranch);
		});
	};

	// Branch removals processed recently, keyed by `${repoPath}::${branchName}`.
	// FSEvents fires multiple repo-changed bursts when a worktree is deleted
	// (one for .git/worktrees/<name>, one for the worktree directory itself),
	// which can schedule overlapping refresh cycles. Without dedup, the same
	// terminals would be force-closed twice and the same branch removed twice,
	// racing store subscribers and causing visible UI thrash. Entries expire
	// after PROCESS_DEDUP_WINDOW_MS so a legitimate later re-creation is not
	// blocked indefinitely.
	const recentlyProcessedBranches = new Map<string, number>();
	const PROCESS_DEDUP_WINDOW_MS = 2000;

	// Grace period: branches just created via setupNewWorktree are protected from
	// refresh-triggered removal for CREATION_GRACE_WINDOW_MS. This guards against
	// the race where git hasn't fully registered the new worktree by the time the
	// first repo-changed refresh fires (idempotent dir-exists path, slow FS, etc.).
	const recentlyCreatedBranches = new Map<string, number>();
	// Bumped from 5s → 60s to cover the worst-case background stale-recovery
	// flow (large checkout, LFS, slow FS). 5s was shorter than the typical
	// recreate window, so the failure path silently removed the placeholder
	// before the grace expired.
	const CREATION_GRACE_WINDOW_MS = 60_000;
	const markRecentlyCreated = (repoPath: string, branchName: string): void => {
		const now = Date.now();
		for (const [k, ts] of recentlyCreatedBranches) {
			if (now - ts > CREATION_GRACE_WINDOW_MS) recentlyCreatedBranches.delete(k);
		}
		recentlyCreatedBranches.set(`${repoPath}::${branchName}`, now);
	};
	const creationDeadline = (repoPath: string, branchName: string): number => {
		const key = `${repoPath}::${branchName}`;
		const ts = recentlyCreatedBranches.get(key);
		if (ts === undefined) return Number.NEGATIVE_INFINITY;
		if (Date.now() - ts > CREATION_GRACE_WINDOW_MS) {
			recentlyCreatedBranches.delete(key);
			return Number.NEGATIVE_INFINITY;
		}
		return ts + CREATION_GRACE_WINDOW_MS + 1;
	};

	const alreadyProcessed = (repoPath: string, branchName: string): boolean => {
		const key = `${repoPath}::${branchName}`;
		const ts = recentlyProcessedBranches.get(key);
		if (ts === undefined) return false;
		if (Date.now() - ts > PROCESS_DEDUP_WINDOW_MS) {
			recentlyProcessedBranches.delete(key);
			return false;
		}
		return true;
	};
	const markProcessed = (repoPath: string, branchName: string): void => {
		const now = Date.now();
		// Sweep expired entries on every write so the map stays bounded by the
		// number of branches removed within PROCESS_DEDUP_WINDOW_MS — without
		// this, branches removed and never re-queried leak forever.
		for (const [k, ts] of recentlyProcessedBranches) {
			if (now - ts > PROCESS_DEDUP_WINDOW_MS) recentlyProcessedBranches.delete(k);
		}
		recentlyProcessedBranches.set(`${repoPath}::${branchName}`, now);
	};

	// When each workspace key was first seen by a refresh of its repo, keyed by
	// repoPath. The backend coalesces and caches worktree_paths (GIT_CACHE_TTL,
	// 60s), so a snapshot requested after a worktree was created can still have
	// been computed before it. Protect unconfirmed additions until the grace
	// expires. Persisted rows and rows confirmed in the local inventory are
	// eligible for reconciliation on the next change. (#1317)
	const workspaceFirstSeen = new Map<string, Map<string, number>>();
	const trackFirstSeen = (repoPath: string, keys: Iterable<string>, now: number): Map<string, number> => {
		const known = workspaceFirstSeen.get(repoPath);
		const next = new Map<string, number>();
		for (const key of keys) next.set(key, known ? (known.get(key) ?? now) : Number.NEGATIVE_INFINITY);
		workspaceFirstSeen.set(repoPath, next);
		return next;
	};

	// A probe that never settles (dead mount, stuck git status) would hold
	// refreshInFlight forever, so it is bounded; timeout and error both mean "not gone".
	const CHECKOUT_PROBE_TIMEOUT_MS = 5_000;
	const isCheckoutGone = async (worktreePath: string): Promise<boolean> => {
		let timer: ReturnType<typeof setTimeout> | undefined;
		try {
			// One settled result instead of a race whose losing timeout promise
			// stays pending after its timer has been cleared.
			return await new Promise<boolean>((resolve) => {
				timer = setTimeout(() => resolve(false), CHECKOUT_PROBE_TIMEOUT_MS);
				deps.repo
					.getInfo(worktreePath)
					.then((info) => resolve(!info.is_git_repo))
					.catch(() => resolve(false));
			});
		} catch {
			return false;
		} finally {
			clearTimeout(timer);
		}
	};

	// A removal may be the last event. Re-read only the affected repo at the
	// earliest outstanding grace deadline. Each fresh inventory supersedes it.
	const graceTimers = new Map<string, ReturnType<typeof setTimeout>>();
	const refreshRepoOnce = async (repoPath: string) => {
		const repo = repositoriesStore.get(repoPath);
		if (!repo) return;
		const connectionId = repositoriesStore.getConnectionId(repoPath);
		const stillCurrent = () =>
			repositoriesStore.get(repoPath) === repo && repositoriesStore.getConnectionId(repoPath) === connectionId;
		// A checkout can move or be recreated with the same ID and path while
		// the inventory, a checkout probe or terminal closure is in flight.
		const priorWorkspaces = new Map(
			Object.entries(repo.workspaces).map(([id, row]) => [id, { row, path: row.worktreePath }]),
		);
		const sameWorkspace = (id: string) => {
			const prior = priorWorkspaces.get(id);
			return prior !== undefined && prior.row === repo.workspaces[id] && prior.path === prior.row.worktreePath;
		};
		const requestedAt = Date.now();
		const firstSeen = trackFirstSeen(repoPath, priorWorkspaces.keys(), requestedAt);
		// Non-git directories: check if they became a git repo
		if (repo.isGitRepo === false) {
			try {
				const info = await deps.repo.getInfo(repoPath);
				if (info.is_git_repo && info.branch) {
					// Directory gained .git — transition to git mode. Carry the shell
					// branch's terminals (and its last-active) into the new git branch:
					// otherwise `git init` removes the shell branch and creates an empty
					// git branch, orphaning the open terminals so they vanish from the
					// view until a later branch-select re-adopts them by cwd.
					batch(() => {
						const carriedTerminals: string[] = [];
						let carriedActive: string | null = null;
						for (const [workspaceId, workspace] of Object.entries(repo.workspaces)) {
							carriedTerminals.push(...workspace.terminals);
							if (workspace.lastActiveTerminal) carriedActive = workspace.lastActiveTerminal;
							repositoriesStore.removeWorkspace(repoPath, workspaceId);
						}
						repositoriesStore.setIsGitRepo(repoPath, true);
						repositoriesStore.setWorkspace(repoPath, info.branch, {
							worktreePath: repoPath,
							lastActiveTerminal: carriedActive,
						});
						// addTerminalToWorkspace (not setWorkspace terminals) keeps the
						// terminalToRepo inverse index consistent.
						for (const tid of carriedTerminals) {
							repositoriesStore.addTerminalToWorkspace(repoPath, info.branch, tid);
						}
						repositoriesStore.setActiveWorkspace(repoPath, info.branch);
					});
					// Restart the repo watcher so it registers the now-present .git
					// sub-watches (HEAD/refs/worktrees). On macOS/Windows the recursive
					// root watch already covers .git, but Linux uses targeted watches
					// that were skipped while the directory was non-git.
					invoke("stop_repo_watcher", { repoPath })
						.then(() => invoke("start_repo_watcher", { repoPath }))
						.catch((e) =>
							appLogger.debug("git", "Watcher restart after git-init failed", { repoPath, error: String(e) }),
						);
				}
			} catch (e) {
				appLogger.debug("git", "Repo probe failed — staying in shell mode", { repoPath, error: String(e) });
			}
			return;
		}

		// === PHASE 1: Structure (fast) ===
		// Returns worktree_paths + merged_branches only — no expensive diff stats.
		const structure = await deps.repo.getRepoStructure(repoPath);

		const worktreePaths = structure.worktree_paths;
		const mergedSet = new Set(structure.merged_branches);

		const currentRepo = repositoriesStore.get(repoPath);
		if (!currentRepo || !stillCurrent()) return;
		repositoriesStore.setDetachedWorktrees(repoPath, structure.detached_worktrees ?? []);
		repositoriesStore.setWorktreeDiagnostics(repoPath, structure.worktree_diagnostics ?? []);

		if (Object.keys(worktreePaths).length === 0) {
			// Worktrees came back empty — either a transient backend error or the
			// repo is no longer a git repo. Probe to find out.
			try {
				const info = await deps.repo.getInfo(repoPath);
				if (!info.is_git_repo) {
					transitionToShell(repoPath, currentRepo);
					return;
				}
			} catch (e) {
				appLogger.debug("git", "getInfo failed — preserving UI state", { repoPath, error: String(e) });
			}
			// Still a git repo but no worktrees returned — skip to avoid
			// destroying existing branch state on a transient error.
			if (Object.keys(currentRepo.workspaces).length > 0) return;
		}

		// Compute the target set of branches to keep, then apply all
		// mutations in a single batch to prevent intermediate renders
		// (which caused the sidebar to flash/jump during refresh).
		const storeIds = new Set(terminalsStore.getIds());
		const toRemove: string[] = [];
		const worktreesToClose: string[] = [];
		const probeCandidates: Array<{ branchName: string; worktreePath: string; terminals: string[] }> = [];

		const active = currentRepo.activeWorkspaceId;
		// A branch switch changes the workspace id, not the checkout directory.
		// Re-home sessions for every changed worktree, including inactive rows.
		const replacementByPath = new Map(Object.entries(worktreePaths).map(([id, wt]) => [wt.path, id]));
		const replacements = new Map<string, string>();
		let retryAt = Number.POSITIVE_INFINITY;

		for (const branchName of Object.keys(currentRepo.workspaces)) {
			if (!(branchName in worktreePaths)) {
				// Skip branches that a concurrent/recent refresh already handled.
				// The store removal may not have settled yet (batch scheduled), so
				// we'd otherwise re-enqueue the same close+remove.
				if (alreadyProcessed(repoPath, branchName)) continue;
				// The structure snapshot was requested before this workspace entered the
				// store, so its absence says nothing about the checkout: a worktree created
				// while the fetch was in flight (MCP worktree_create has no creation grace)
				// would otherwise be read as deleted and its terminals killed. The next
				// refresh sees it with a snapshot that postdates it.
				if (!sameWorkspace(branchName)) {
					const seen = Date.now();
					firstSeen.set(branchName, seen);
					retryAt = Math.min(retryAt, seen + CREATION_GRACE_WINDOW_MS);
					appLogger.info("git", `refreshAllBranchStats: SNAPSHOT PREDATES "${branchName}" — not judging it deleted`, {
						repoPath,
					});
					continue;
				}
				// Skip branches just created — git may not have fully registered the
				// worktree by the time the first repo-changed refresh fires.
				const deadline = creationDeadline(repoPath, branchName);
				if (requestedAt < deadline) {
					retryAt = Math.min(retryAt, deadline);
					appLogger.info("git", `refreshAllBranchStats: CREATION GRACE skipping "${branchName}" (just created)`, {
						repoPath,
					});
					continue;
				}
				const replacement = replacementByPath.get(currentRepo.workspaces[branchName]?.worktreePath ?? "");
				if (replacement) {
					appLogger.info(
						"terminal",
						`refreshAllBranchStats: workspace "${branchName}" replaced by "${replacement}" at the same path`,
					);
					replacements.set(branchName, replacement);
					toRemove.push(branchName);
					markProcessed(repoPath, branchName);
					continue;
				}
				// The snapshot was requested after the workspace entered the store, but
				// it may still be a cached/coalesced answer older than the checkout.
				const graceEnds = (firstSeen.get(branchName) ?? requestedAt) + CREATION_GRACE_WINDOW_MS;
				if (requestedAt < graceEnds) {
					retryAt = Math.min(retryAt, graceEnds + 1);
					appLogger.info(
						"git",
						`refreshAllBranchStats: SNAPSHOT MAY PREDATE "${branchName}" — not judging it deleted`,
						{
							repoPath,
						},
					);
					continue;
				}
				// Branch has live terminals — only keep it if the worktree path
				// is the main repo checkout (HEAD switched away). If the worktree
				// directory was deleted externally, close the orphaned terminals
				// so the stale branch can be cleaned up.
				const branchState = currentRepo.workspaces[branchName];
				const hasLiveTerminals = branchState?.terminals.some((id) => storeIds.has(id));
				if (hasLiveTerminals) {
					const linkedPath = branchState.worktreePath !== repoPath ? branchState.worktreePath : null;
					if (linkedPath) {
						// A snapshot that omits the worktree is not proof it is gone: the backend
						// serves coalesced/cached worktree_paths and concurrent runs can judge it
						// with different snapshots. Closing a session is irreversible, so the
						// directory is probed after the loop (concurrently). (#1317)
						probeCandidates.push({
							branchName,
							worktreePath: linkedPath,
							terminals: branchState.terminals,
						});
					} else {
						appLogger.info("terminal", `refreshAllBranchStats: keeping "${branchName}" — has live terminals`, {
							terminals: branchState.terminals,
						});
					}
					continue;
				}
				toRemove.push(branchName);
				markProcessed(repoPath, branchName);
			}
		}

		clearTimeout(graceTimers.get(repoPath));
		graceTimers.delete(repoPath);
		// Remote sync owns its grace retry and checks that the daemon is still connected.
		if (connectionId === undefined && Number.isFinite(retryAt)) {
			const timer = setTimeout(
				() => {
					graceTimers.delete(repoPath);
					if (stillCurrent()) void refreshRepo(repoPath, false);
				},
				Math.max(0, retryAt - Date.now()),
			);
			graceTimers.set(repoPath, timer);
		}

		const gone = await Promise.all(probeCandidates.map((c) => isCheckoutGone(c.worktreePath)));
		if (!stillCurrent()) return;
		probeCandidates.forEach(({ branchName, worktreePath, terminals }, i) => {
			if (!sameWorkspace(branchName)) return;
			if (!gone[i]) {
				// Keep the row too: its terminals are filed under it.
				appLogger.info(
					"terminal",
					`refreshAllBranchStats: keeping "${branchName}" — snapshot omits it but its checkout is still on disk`,
					{ worktreePath },
				);
				return;
			}
			// Linked worktree was removed externally — close its terminals
			appLogger.info("terminal", `refreshAllBranchStats: closing terminals for deleted worktree "${branchName}"`, {
				terminals,
				worktreePath,
			});
			worktreesToClose.push(worktreePath);
			toRemove.push(branchName);
			markProcessed(repoPath, branchName);
		});

		if (toRemove.length > 0) {
			appLogger.info("terminal", `refreshAllBranchStats removing branches from ${repoPath}`, {
				toRemove,
				worktreePathKeys: Object.keys(worktreePaths),
				existingBranches: Object.keys(currentRepo.workspaces),
			});
		}

		// Close terminals for deleted worktrees before mutating store state.
		// Best-effort: a PTY may already be dead; log and continue so the
		// branch removal in the batch below is not blocked.
		await Promise.allSettled(
			worktreesToClose.map(async (worktreePath) => {
				try {
					await closeWorktreeTerminals(worktreePath, deps.closeTerminal);
				} catch (err) {
					appLogger.warn("terminal", `refreshAllBranchStats: failed to close terminals in ${worktreePath}`, err);
				}
			}),
		);

		if (!stillCurrent()) return;
		// Freeze-investigation: split the structural batch into body (our
		// setState loop) vs reactive flush (dependent effects/memos waking).
		timeBatch(
			`git.refreshBatch:${repoPath}`,
			(markBodyEnd) =>
				batch(() => {
					// Guard against race: if a branch was present before our async ops
					// but is now gone from the live store, the user deleted it while we
					// were in-flight. Don't resurrect it via stale worktreePaths data.
					// Create new worktree branches first so mergeWorkspaceState has a target
					for (const [workspaceId, wt] of Object.entries(worktreePaths)) {
						if (priorWorkspaces.has(workspaceId) && !sameWorkspace(workspaceId)) {
							appLogger.info("git", `refreshAllBranchStats: RACE GUARD blocked resurrection of "${workspaceId}"`, {
								repoPath,
								worktreePath: wt.path,
							});
							continue;
						}
						// `mergedSet` holds BRANCH names, so it is queried with the
						// record's branch — never the key, which is a workspace id and
						// only equals the branch under the identity migration.
						const update: Partial<import("../../stores/repositories").WorkspaceState> = {
							worktreePath: wt.path,
							branchName: wt.branch,
							kind: wt.path === repoPath ? "main" : wt.kind,
							isMerged: mergedSet.has(wt.branch),
						};
						repositoriesStore.setWorkspace(repoPath, workspaceId, update);
						// A remote hint can race the daemon's cached inventory. Preserve
						// its creation grace until remoteRepositorySync reconciles it.
						if (connectionId === undefined) {
							firstSeen.set(workspaceId, Number.NEGATIVE_INFINITY);
							recentlyCreatedBranches.delete(`${repoPath}::${workspaceId}`);
						}
					}
					for (const [source, target] of replacements) {
						if (!sameWorkspace(source)) continue;
						repositoriesStore.mergeWorkspaceState(repoPath, source, target);
						if (source === active) repositoriesStore.setActiveWorkspace(repoPath, target);
					}
					for (const branchName of toRemove) {
						if (sameWorkspace(branchName)) removeWorktreeWorkspace(repoPath, branchName);
					}
					markBodyEnd();
				}),
			// DEFERRED (2026-10-16) — real-stall replay needs captured consumer state;
			// counts and byte size alone cannot reconstruct the reactive graph.
			() => ({
				repo_count: repositoriesStore.getActivePaths().length,
				worktree_count: Object.keys(worktreePaths).length,
				store_worktree_count: Object.keys(currentRepo.workspaces).length,
				// Diagnostic-only: serialize only after a slow batch, never per normal refresh.
				response_bytes: new TextEncoder().encode(JSON.stringify(structure)).byteLength,
			}),
		);

		for (const workspaceId of Object.keys(repositoriesStore.get(repoPath)?.workspaces ?? {})) {
			repositoriesStore.setWorkspace(repoPath, workspaceId, {
				cleanupKept: structure.cleanup_keeps?.[workspaceId] ?? false,
			});
		}
		const updatedRepo = repositoriesStore.get(repoPath);
		if (!updatedRepo) return;

		// Side effects that only need structure data — run before Phase 2
		await handleOrphanCleanup(repoPath);

		// === PHASE 2: Stats (slow) ===
		// Per-worktree diff stats + last-commit timestamps.
		// Non-fatal: if this fails, UI shows rows from Phase 1 with stale/zero stats.
		try {
			const stats = await deps.repo.getRepoDiffStats(repoPath);

			const currentRepoForStats = repositoriesStore.get(repoPath);
			if (!currentRepoForStats) return;

			// Freeze-investigation: same body-vs-flush split for the stats batch.
			timeBatch(`git.statsBatch:${repoPath}`, (markBodyEnd) =>
				batch(() => {
					// Diff stats are keyed by checkout directory, last-commit timestamps
					// by branch, and store writes by workspace id.
					for (const [workspaceId, workspace] of Object.entries(currentRepoForStats.workspaces)) {
						if (!workspace.worktreePath) continue;
						const ds = stats.diff_stats[workspace.worktreePath];
						if (ds) {
							repositoriesStore.updateWorkspaceStats(repoPath, workspaceId, ds.additions, ds.deletions);
						}
						const ts = stats.last_commit_ts?.[workspace.branchName];
						const lifecycle = stats.workspace_statuses?.[workspaceId];
						const archiveRefusal = structure.archive_refusals?.[workspaceId];
						if (lifecycle) {
							repositoriesStore.setWorkspace(repoPath, workspaceId, {
								isMerged: lifecycle.commit_status === "merged",
								lifecycleStatus: {
									dirtyFiles: lifecycle.dirty_files,
									commitStatus: lifecycle.commit_status,
									removalSafety: lifecycle.removal_safety,
									cleanupDecision: archiveRefusal
										? { eligible: false, reason: "archive-refused", detail: archiveRefusal }
										: undefined,
									error: lifecycle.error,
								},
							});
						}
						if (ts !== undefined) {
							// Rust emits Unix seconds (%ct); JS Date.now() uses milliseconds
							repositoriesStore.setWorkspace(repoPath, workspaceId, {
								lastCommitTs: ts !== null ? ts * 1000 : null,
							});
						}
					}
					markBodyEnd();
				}),
			);
		} catch (err) {
			appLogger.warn("git", `Phase 2 diff stats failed for ${repoPath}`, err);
		}
	};

	// Per-repo single-flight with one trailing rerun. The former generation
	// cancellation made structure reconciliation starvation-prone: a sustained
	// repo-changed stream could obsolete every in-flight Phase 1 before it pruned
	// deleted worktrees, leaving persisted ghost rows in the sidebar forever.
	// Automatic starts are at least 5s apart per repo. Explicit UI operations
	// can wake a trailing wait, but still join any active backend pass.
	const refreshInFlight = new Map<string, Promise<void>>();
	const refreshQueued = new Set<string>();
	const refreshStartedAt = new Map<string, number>();
	const MIN_REFRESH_INTERVAL_MS = 5_000;
	const refreshImmediate = new Set<string>();
	const wakeRefresh = new Map<string, () => void>();
	const refreshRepo = async (repoPath: string, immediate: boolean): Promise<void> => {
		const connectionId = repositoriesStore.getConnectionId(repoPath);
		if (immediate) {
			refreshImmediate.add(repoPath);
			wakeRefresh.get(repoPath)?.();
		}
		const existing = refreshInFlight.get(repoPath);
		if (existing) {
			refreshQueued.add(repoPath);
			await existing;
			return;
		}

		const run = (async () => {
			do {
				const now = Date.now();
				const startedAt = refreshStartedAt.get(repoPath);
				// A start stamped in the future means the clock went back: refresh now rather
				// than wait out the whole skew.
				const sinceStart = startedAt === undefined ? Number.POSITIVE_INFINITY : now - startedAt;
				const remaining = sinceStart < 0 ? 0 : MIN_REFRESH_INTERVAL_MS - sinceStart;
				if (remaining > 0 && !refreshImmediate.has(repoPath)) {
					await new Promise<void>((resolve) => {
						const timer = setTimeout(resolve, remaining);
						wakeRefresh.set(repoPath, () => {
							clearTimeout(timer);
							resolve();
						});
					});
					wakeRefresh.delete(repoPath);
				}
				refreshImmediate.delete(repoPath);
				// Requests received while waiting belong to this pass, not another rerun.
				refreshQueued.delete(repoPath);
				// A repo may have been removed, parked or assigned to another host
				// during the wait. A remote hint must never become local git work.
				if (
					!repositoriesStore.getActivePaths().includes(repoPath) ||
					repositoriesStore.getConnectionId(repoPath) !== connectionId
				)
					break;
				const start = Date.now();
				refreshStartedAt.set(repoPath, start);
				try {
					await refreshRepoOnce(repoPath);
				} catch (err) {
					appLogger.warn("git", `Repository refresh failed for ${repoPath}`, err);
				}
			} while (refreshQueued.delete(repoPath));
		})();
		refreshInFlight.set(repoPath, run);
		try {
			await run;
		} finally {
			if (refreshInFlight.get(repoPath) === run) refreshInFlight.delete(repoPath);
		}
	};

	// `scopeRepoPath` limits the refresh to a single repo. A `repo-changed`
	// event carries the one repo that changed, so scoping avoids re-scanning
	// every open repo in unison on each filesystem event. Called with no arg
	// (init, branch ops) it refreshes all active repos as before.
	const refreshReposCapped = async (paths: string[], maxConcurrent: number, immediate: boolean): Promise<void> => {
		let nextIndex = 0;
		const worker = async () => {
			while (nextIndex < paths.length) {
				const path = paths[nextIndex++];
				await refreshRepo(path, immediate);
			}
		};
		await Promise.all(Array.from({ length: Math.min(maxConcurrent, paths.length) }, worker));
	};

	const refreshAllBranchStats = async (scopeRepoPath?: string, options: { immediate?: boolean } = {}) => {
		// Skip parked repos — they should stay dormant. (#1358-caf5)
		const activePaths = repositoriesStore.getActivePaths();
		const paths = scopeRepoPath ? activePaths.filter((p) => p === scopeRepoPath) : [...activePaths];
		const activeRepoPath = repositoriesStore.state.activeRepoPath;
		if (activeRepoPath && paths.includes(activeRepoPath)) {
			paths.splice(paths.indexOf(activeRepoPath), 1);
			paths.unshift(activeRepoPath);
		}
		await refreshReposCapped(paths, 4, options.immediate === true);
	};

	/** Detect orphaned linked worktrees and act based on the orphanCleanup setting. */
	let orphanDialogOpen = false;
	const failedOrphans = new Map<string, string | undefined>();
	const orphanKey = (repoPath: string, entry: OrphanAssessment) =>
		JSON.stringify([repositoriesStore.getConnectionId(repoPath), repoPath, entry.path]);
	/** Remove one orphan, then close its terminals. Resolves with how many terminals could not be closed. The backend verdict comes first: a session
	 *  that started after the assessment makes the backend refuse, and its terminal must survive.
	 *  A review-confirmed entry carries the session ids the user saw; the backend refuses if
	 *  another one appeared since. */
	const removeOrphan = async (repoPath: string, entry: OrphanAssessment): Promise<number> => {
		if (entry.safe) {
			await deps.repo.removeOrphanWorktree(repoPath, entry.path, true);
		} else {
			// The fingerprint does not track dirty file contents or entries inside an ignored directory.
			// The final check and Git removal are not atomic.
			const seen = (entry.live_sessions ?? []).map((session) => session.session_id);
			await deps.repo.removeOrphanWorktree(
				repoPath,
				entry.path,
				false,
				seen,
				...(entry.dirty_fingerprint === undefined ? [] : [entry.dirty_fingerprint]),
			);
		}
		// The checkout is gone: a terminal that will not close must not turn that into a failed removal.
		try {
			await deps.closeTerminalsInWorktree(entry.path);
			return 0;
		} catch (err) {
			appLogger.warn("git", `Removed orphan worktree ${entry.path} but could not close its terminals`, err);
			return err instanceof AggregateError ? err.errors.length : 1;
		}
	};
	interface OrphanRemovalTally {
		removed: number;
		unclosedTerminals: number;
		failures: string[];
	}
	/** Remove the orphans concurrently and add the outcome to `tally` once all settled: each task
	 *  returns its own count, so concurrent removals cannot overwrite one another's. */
	const removeOrphans = async (
		repoPath: string,
		entries: OrphanAssessment[],
		failure: string,
		tally: OrphanRemovalTally,
	) => {
		const results = await Promise.allSettled(
			entries.map(async (entry) => {
				try {
					return await removeOrphan(repoPath, entry);
				} catch (err) {
					appLogger.warn("git", `${failure} ${entry.path}`, err);
					if (!entry.safe) {
						failedOrphans.set(orphanKey(repoPath, entry), entry.dirty_fingerprint);
						tally.failures.push(`${failure} ${entry.path}: ${err instanceof Error ? err.message : String(err)}`);
					}
					return null;
				}
			}),
		);
		for (const result of results) {
			if (result.status !== "fulfilled" || result.value === null) continue;
			tally.removed++;
			tally.unclosedTerminals += result.value;
		}
	};
	/** One status line for a sweep or a review, whichever phase removed the checkouts. */
	const reportOrphanTally = (tally: OrphanRemovalTally) => {
		if (tally.removed > 0 || tally.failures.length > 0) {
			const unclosed =
				tally.unclosedTerminals > 0 ? `; ${tally.unclosedTerminals} terminal(s) could not be closed` : "";
			const removed = tally.removed > 0 ? `Removed ${tally.removed} orphaned worktree(s)${unclosed}` : "";
			deps.setStatusInfo([removed, ...tally.failures].filter(Boolean).join("; "));
		}
	};
	/** Auto-remove the safe orphans inside the refresh pass. The review dialog has no timeout, so it
	 *  runs detached: awaiting it here would hold the repo's single-flight refresh, and every caller
	 *  that awaits it (add-repo, branch switch), until the user answers. */
	const handleOrphanCleanup = async (repoPath: string) => {
		const tally: OrphanRemovalTally = { removed: 0, unclosedTerminals: 0, failures: [] };
		let pending: OrphanAssessment[] = [];
		try {
			pending = await sweepOrphans(repoPath, tally);
		} finally {
			reportOrphanTally(tally);
		}
		const reportedOutcomes = tally.removed + tally.failures.length;
		if (pending.length === 0 || orphanDialogOpen) return; // No duplicate dialogs from concurrent refreshes
		orphanDialogOpen = true;
		// The review adds to the same tally, so the last status line sums both phases.
		void reviewOrphans(repoPath, pending, tally)
			.catch((err) => {
				appLogger.warn("git", `Orphan cleanup review failed for ${repoPath}`, err);
				tally.failures.push(
					`Orphan cleanup was not confirmed: ${err instanceof Error ? err.message : String(err)}. Refresh the repository to retry.`,
				);
			})
			.finally(() => {
				if (tally.removed + tally.failures.length !== reportedOutcomes) reportOrphanTally(tally);
			});
	};
	/** Remove the backend-safe orphans; return the unsafe ones that still need the user's review. */
	const sweepOrphans = async (repoPath: string, tally: OrphanRemovalTally): Promise<OrphanAssessment[]> => {
		const orphanCleanup = repoSettingsStore.getEffective(repoPath)?.orphanCleanup ?? "ask";
		if (orphanCleanup === "off") return [];

		let assessments: OrphanAssessment[];
		try {
			assessments = await deps.repo.assessOrphanCleanup(repoPath);
		} catch {
			return []; // Detection failure is non-fatal
		}
		if (assessments.length === 0) return [];

		// A checkout the backend judged safe (clean, reachable from a branch, no live
		// session) is removed without asking, in both modes: the same rule as any
		// merged clean worktree. Whatever else is left waits for the review below;
		// in "on" mode only a checkout a session still works in does.
		await removeOrphans(
			repoPath,
			assessments.filter((entry) => entry.safe),
			"Failed to auto-remove orphan worktree",
			tally,
		);
		const unsafe = assessments.filter((entry) => !entry.safe);
		const reviewable =
			orphanCleanup === "on" ? unsafe.filter((entry) => (entry.live_sessions?.length ?? 0) > 0) : unsafe;

		return reviewable.filter((entry) => {
			const key = orphanKey(repoPath, entry);
			return !(failedOrphans.has(key) && failedOrphans.get(key) === entry.dirty_fingerprint);
		});
	};
	/** Ask the user about `pending` orphans and remove the confirmed ones. Owns `orphanDialogOpen`. */
	const reviewOrphans = async (repoPath: string, pending: OrphanAssessment[], tally: OrphanRemovalTally) => {
		let confirmed = false;
		let poll: ReturnType<typeof setInterval> | undefined;
		let dialogActive = true;
		try {
			const generation = await deps.repo.beginOrphanCleanup(
				repoPath,
				pending.map((entry) => entry.path),
			);
			let polling = false;
			poll = setInterval(async () => {
				if (polling) return;
				polling = true;
				try {
					const answer = await deps.repo.pendingOrphanCleanupAnswer(repoPath, generation);
					if (dialogActive && answer !== null) {
						clearInterval(poll);
						deps.dialogs.answerOrphanCleanup?.(repoPath, answer);
					}
				} catch (err) {
					appLogger.warn("git", `Failed to read pending orphan cleanup answer for ${repoPath}`, err);
				} finally {
					polling = false;
				}
			}, 500);
			confirmed =
				(await deps.dialogs.confirmOrphanCleanup?.(
					repoPath,
					pending,
					Math.max(1, repoDefaultsStore.state.orphanCleanupCountdownSeconds),
				)) ?? false;
			dialogActive = false;
			clearInterval(poll);
			// Check for a late agent answer and require settlement of this exact
			// review before any removal. A failed Keep can be retried on refresh.
			if (confirmed) {
				const finalAnswer = await deps.repo.pendingOrphanCleanupAnswer(repoPath, generation);
				confirmed = finalAnswer !== false;
			}
			await deps.repo.clearOrphanCleanup(repoPath, generation, !confirmed);
		} finally {
			dialogActive = false;
			if (poll) clearInterval(poll);
			orphanDialogOpen = false;
		}
		if (!confirmed) return;

		await removeOrphans(repoPath, pending, "Failed to remove orphan worktree", tally);
	};

	return { markRecentlyCreated, refreshAllBranchStats };
}
