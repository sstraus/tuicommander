import {
	type Accessor,
	batch,
	type Component,
	createEffect,
	createMemo,
	createSignal,
	For,
	onCleanup,
	Show,
} from "solid-js";
import { t } from "../../i18n";
import { togglePanel } from "../../panelRouter";
import { githubStore } from "../../stores/github";
import { remoteConnectionsStore } from "../../stores/remoteConnections";
import type { RepositoryState } from "../../stores/repositories";
import { repositoriesStore } from "../../stores/repositories";
import { settingsStore } from "../../stores/settings";
import { tunnelPanelStore } from "../../stores/tunnelPanel";
import { tunnelsStore } from "../../stores/tunnels";
import { SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, uiStore } from "../../stores/ui";
import { getRepoTextColor } from "../../utils/repoColor";
import { SidebarDensityContext, sidebarDensity } from "../../utils/sidebarDensity";
import { ContextMenu, type ContextMenuItem, createContextMenu } from "../ContextMenu";
import { PrDetailPopover } from "../PrDetailPopover/PrDetailPopover";
import { PromptDialog } from "../PromptDialog";
import { ColorPickerDialog } from "../shared/ColorPickerDialog";
import { Button } from "../ui/Button";
import { CountBadge } from "../ui/CountBadge";
import { AgentsSection } from "./AgentsSection";
import { GlobalWorkspaceEntry } from "./GlobalWorkspaceEntry";
import { GroupSection } from "./GroupSection";
import { NeedsYouBanner } from "./NeedsYouBanner";
import { ParkedReposPopover } from "./ParkedReposPopover";
import { RepoSection } from "./RepoSection";
import { clearRepoFilters, repoIsActive, sidebarRepoFilter } from "./repoFilter";
import s from "./Sidebar.module.css";
import { StaleTempRepairPopover } from "./StaleTempRepairPopover";
import { sidebarTextStep } from "./sidebarTextStep";
import { useSidebarDragDrop } from "./useSidebarDragDrop";

export interface SidebarProps {
	quickSwitcherActive?: boolean;
	creatingWorktreeRepos?: Set<string>;
	removingBranches?: Set<string>;
	onBranchSelect: (repoPath: string, branchName: string) => void;
	onAddTerminal: (repoPath: string, branchName: string) => void;
	onRemoveBranch: (repoPath: string, branchName: string) => void;
	onRenameBranch: (repoPath: string, branchName: string) => void;
	onCreateBranch?: (repoPath: string, fromBranch: string) => void;
	buildAgentMenuItems?: (repoPath: string, branchName: string) => ContextMenuItem[];
	onAddWorktree: (repoPath: string) => void;
	onCreateWorktreeFromBranch?: (repoPath: string, branchName: string) => void;
	onMergeAndArchive?: (repoPath: string, branchName: string) => void;
	onAddRepo: () => void;
	onAddRemoteRepo?: (connectionId: string) => void;
	onRepoSettings: (repoPath: string) => void;
	onRemoveRepo: (repoPath: string) => void;
	onOpenSettings: () => void;
	onOpenRemoteMachines?: () => void;
	onOpenHelp?: () => void;
	onBackgroundGit?: (repoPath: string, op: string, args: string[]) => void;
	runningGitOps?: Set<string>;
	onRefreshBranchStats?: () => Promise<void>;
	onCheckoutRemoteBranch?: (repoPath: string, branchName: string) => void;
	onAutofixIssue?: (repoPath: string, issueNumber: number, prompt: string) => void;
	onConflictAssist?: (repoPath: string, prNumber: number) => void;
	onSwitchBranch?: (repoPath: string, branchName: string) => void;
	switchBranchLists?: Record<string, string[]>;
	currentBranches?: Record<string, string>;
	/** Called when user clicks Review in PrDetailPopover — creates terminal and queues command */
	onReviewPr?: (repoPath: string, branchName: string, command: string) => void;
}

const DRAG_CLASSES: Record<string, string> = {
	top: s.dragOverTop,
	bottom: s.dragOverBottom,
	target: s.dragOverTarget,
};

export const Sidebar: Component<SidebarProps> = (props) => {
	const groupedLayout = createMemo(() => repositoriesStore.getGroupedLayout());
	// Empty state must account for grouped repos too — a repo moved into a group
	// leaves state.repoOrder, so checking ungrouped alone would falsely report
	// "No repositories" when every repo is grouped. (#64)
	const hasVisibleRepos = createMemo(() => {
		const layout = groupedLayout();
		return layout.ungrouped.length > 0 || layout.groups.some((g) => g.repos.length > 0);
	});

	// Drop empty groups when filtering so no orphaned header is left behind.
	const filteredLayout = createMemo(() => {
		const layout = groupedLayout();
		const keep = sidebarRepoFilter();
		if (!keep) return layout;
		// Re-spreading unconditionally would throw away the wrapper identity
		// getGroupedLayout works to preserve, rebuilding every row the filter
		// did not actually touch.
		const groups = layout.groups
			.map((entry) => {
				const repos = entry.repos.filter(keep);
				return repos.length === entry.repos.length ? entry : { ...entry, repos };
			})
			.filter((entry) => entry.repos.length > 0);
		const ungrouped = layout.ungrouped.filter(keep);
		return { groups, ungrouped };
	});

	// True when the filtered layout has at least one visible repo. Distinguishes
	// "no repos at all" from "filter hides everything" for the empty state.
	const hasFilteredRepos = createMemo(() => {
		const layout = filteredLayout();
		return layout.ungrouped.length > 0 || layout.groups.some((g) => g.repos.length > 0);
	});

	const countRepos = (layout: { groups: Array<{ repos: unknown[] }>; ungrouped: unknown[] }) =>
		layout.ungrouped.length + layout.groups.reduce((n, g) => n + g.repos.length, 0);
	const totalRepoCount = createMemo(() => countRepos(groupedLayout()));
	const shownRepoCount = createMemo(() => countRepos(filteredLayout()));

	const density = () => sidebarDensity(uiStore.state.sidebarDensityMode);

	const drag = useSidebarDragDrop();

	// Add-repo context menu for local vs remote
	const addRepoMenu = createContextMenu();

	const connectedRemotes = createMemo(() => {
		const all = remoteConnectionsStore.getConnections();
		return Object.values(all).filter((c) => c.status === "connected");
	});

	const handleAddRepoClick = (e: MouseEvent) => {
		const remotes = connectedRemotes();
		if (remotes.length === 0 || !props.onAddRemoteRepo) {
			props.onAddRepo();
			return;
		}
		addRepoMenu.open(e);
	};

	const addRepoMenuItems = createMemo((): ContextMenuItem[] => {
		const items: ContextMenuItem[] = [
			{ label: t("sidebar.localRepository", "Local Repository"), action: () => props.onAddRepo() },
		];
		for (const conn of connectedRemotes()) {
			const id = conn.connection.id;
			items.push({
				label: conn.connection.name,
				action: () => props.onAddRemoteRepo?.(id),
			});
		}
		return items;
	});

	// PR detail popover state
	const [prDetailTarget, setPrDetailTarget] = createSignal<{ repoPath: string; branch: string } | null>(null);
	// Tracks whether the popover was opened by a manual badge click (vs auto-show)
	const [prDetailIsManual, setPrDetailIsManual] = createSignal(false);
	const [openSwipeRow, setOpenSwipeRow] = createSignal<string | null>(null);
	const closeSwipeOutside = (e: PointerEvent) => {
		const row = (e.target as Element).closest?.("[data-swipe-row]");
		if (row?.getAttribute("data-swipe-row") !== openSwipeRow()) setOpenSwipeRow(null);
	};
	document.addEventListener("pointerdown", closeSwipeOutside, true);
	onCleanup(() => document.removeEventListener("pointerdown", closeSwipeOutside, true));

	// Parked repos popover state
	const [parkedPopoverVisible, setParkedPopoverVisible] = createSignal(false);
	const [staleTempPopoverVisible, setStaleTempPopoverVisible] = createSignal(false);
	const parkedCount = createMemo(() => repositoriesStore.getParkedRepos().length);

	const activePrWorkspaceKey = createMemo(() => {
		const active = repositoriesStore.getActive();
		return active?.activeWorkspaceId ? JSON.stringify([active.path, active.activeWorkspaceId]) : null;
	});
	// A new visit starts only when the selected repo or workspace changes.
	const activePrVisit = createMemo(() => ({ workspace: activePrWorkspaceKey() }));
	const [dismissedPrVisit, setDismissedPrVisit] = createSignal<ReturnType<typeof activePrVisit>>();

	const dismissPrDetail = () => {
		batch(() => {
			setDismissedPrVisit(activePrVisit());
			setPrDetailTarget(null);
			setPrDetailIsManual(false);
		});
	};

	// Auto-show PR popover when active branch has PR data.
	// The decision logic reads reactive signals synchronously (for SolidJS tracking),
	// but the actual setPrDetailTarget is deferred via queueMicrotask so popover
	// mounting doesn't happen during the branch-switch reactive flush.
	createEffect(() => {
		if (!settingsStore.state.autoShowPrPopover) return;
		// Don't override manually-triggered popovers (e.g. badge click on non-active repo)
		if (prDetailIsManual() || dismissedPrVisit() === activePrVisit()) return;
		let cancelled = false;
		onCleanup(() => {
			cancelled = true;
		});
		const showLater = (target: ReturnType<typeof prDetailTarget>) => {
			queueMicrotask(() => {
				if (!cancelled) setPrDetailTarget(target);
			});
		};
		const active = repositoriesStore.getActive();
		if (!active?.activeWorkspaceId) {
			showLater(null);
			return;
		}
		const prStatus = githubStore.getPrStatus(active.path, active.activeWorkspaceId);
		const prState = prStatus?.state?.toUpperCase();
		// `!prStatus.is_draft` treats undefined as "not draft", matching the GraphQL
		// path which always sets the field. If the REST fallback ever ships with
		// is_draft missing, a draft would auto-open the detail panel — upgrade to
		// `prStatus.is_draft === false` then.
		if (prStatus && prState !== "CLOSED" && prState !== "MERGED" && !prStatus.is_draft) {
			const target = { repoPath: active.path, branch: active.activeWorkspaceId };
			showLater(target);
		} else {
			const current = prDetailTarget();
			if (!current) return; // nothing to close
			// Only auto-close if user switched to a different branch. When still on
			// the same branch (PR just merged/closed), keep the popover alive — user
			// may be mid-merge or interacting with the cleanup dialog. Destroying the
			// popover kills cleanupCtx and aborts post-merge operations.
			if (current.branch !== active.activeWorkspaceId) {
				showLater(null);
			}
		}
	});

	// Sync CSS variable so toolbar-left matches sidebar width
	createEffect(() => {
		document.documentElement.style.setProperty("--sidebar-width", `${uiStore.state.sidebarWidth}px`);
	});

	const handleResizeStart = (e: MouseEvent) => {
		e.preventDefault();
		const startX = e.clientX;
		const startWidth = uiStore.state.sidebarWidth;

		const sidebar = document.querySelector<HTMLElement>(`[data-testid="sidebar"]`);
		if (sidebar) sidebar.style.transition = "none";

		let lastWidth = startWidth;

		const onMove = (ev: MouseEvent) => {
			const raw = startWidth + (ev.clientX - startX);
			const clamped = Math.min(SIDEBAR_MAX_WIDTH, Math.max(SIDEBAR_MIN_WIDTH, raw));
			lastWidth = clamped;
			// Update CSS immediately for smooth visual feedback (no IPC)
			document.documentElement.style.setProperty("--sidebar-width", `${clamped}px`);
			if (sidebar) sidebar.dataset.textStep = String(sidebarTextStep(clamped));
		};

		const cleanup = () => {
			document.removeEventListener("mousemove", onMove);
			document.removeEventListener("mouseup", cleanup);
			window.removeEventListener("blur", cleanup);
			document.body.style.cursor = "";
			document.body.style.userSelect = "";
			if (sidebar) sidebar.style.transition = "";
			// Persist final width via store (single IPC call)
			uiStore.setSidebarWidth(lastWidth);
		};

		document.addEventListener("mousemove", onMove);
		document.addEventListener("mouseup", cleanup);
		// Safety valve: if mouse released outside window, blur fires
		window.addEventListener("blur", cleanup);
		document.body.style.cursor = "col-resize";
		document.body.style.userSelect = "none";
	};

	// Compute the starting shortcut index for each repo (1-based, cumulative across all groups then ungrouped).
	// Only counts visible repos (expanded, not collapsed, in non-collapsed groups).
	const repoShortcutStarts = createMemo(() => {
		const starts: Record<string, number> = {};
		let counter = 1;
		const layout = filteredLayout();
		// Groups first — skip collapsed groups and collapsed/non-expanded repos
		for (const entry of layout.groups) {
			if (entry.group.collapsed) continue;
			for (const repo of entry.repos) {
				if (!repo.expanded || repo.collapsed) continue;
				starts[repo.path] = counter;
				counter += Object.keys(repo.workspaces).length;
			}
		}
		// Then ungrouped — skip collapsed/non-expanded repos
		for (const repo of layout.ungrouped) {
			if (!repo.expanded || repo.collapsed) continue;
			starts[repo.path] = counter;
			counter += Object.keys(repo.workspaces).length;
		}
		return starts;
	});

	// Group rename and color change via PromptDialog
	const [renameGroupTarget, setRenameGroupTarget] = createSignal<string | null>(null);
	const [colorGroupTarget, setColorGroupTarget] = createSignal<string | null>(null);

	const handleGroupRename = (groupId: string) => {
		setRenameGroupTarget(groupId);
	};

	const handleGroupColorChange = (groupId: string) => {
		setColorGroupTarget(groupId);
	};

	/** Render a single RepoSection with all its props */
	const renderRepoSection = (repo: RepositoryState, idleSummary = false) => {
		// Color inheritance: repo color > group color > undefined
		const nameColor = () => getRepoTextColor(repo.path);

		return (
			<RepoSection
				idleSummary={idleSummary}
				openSwipeRow={openSwipeRow()}
				onSwipeRowChange={setOpenSwipeRow}
				repo={repo}
				nameColor={nameColor()}
				isDragging={drag.draggedRepoPath() === repo.path}
				isCreatingWorktree={props.creatingWorktreeRepos?.has(repo.path)}
				removingBranches={props.removingBranches}
				dragOverClass={
					drag.dragOverRepoPath() === repo.path && drag.draggedRepoPath() !== repo.path
						? (DRAG_CLASSES[drag.dragOverSide() ?? ""] ?? undefined)
						: undefined
				}
				quickSwitcherActive={props.quickSwitcherActive}
				branchShortcutStart={repoShortcutStarts()[repo.path]}
				onBranchSelect={(branch) => props.onBranchSelect(repo.path, branch)}
				onAddTerminal={(branch) => props.onAddTerminal(repo.path, branch)}
				onRemoveBranch={(branch) => props.onRemoveBranch(repo.path, branch)}
				onRenameBranch={(branch) => props.onRenameBranch(repo.path, branch)}
				onCreateBranch={props.onCreateBranch ? (branch) => props.onCreateBranch!(repo.path, branch) : undefined}
				onShowPrDetail={(branch) => {
					setPrDetailIsManual(true);
					setPrDetailTarget({ repoPath: repo.path, branch });
				}}
				onShowChanges={() => (uiStore.isDetached("git") ? togglePanel("git") : uiStore.openGitPanelOnTab("changes"))}
				buildAgentMenuItems={
					props.buildAgentMenuItems ? (branch) => props.buildAgentMenuItems!(repo.path, branch) : undefined
				}
				onAddWorktree={() => props.onAddWorktree(repo.path)}
				onCreateWorktreeFromBranch={
					props.onCreateWorktreeFromBranch
						? (branch) => props.onCreateWorktreeFromBranch!(repo.path, branch)
						: undefined
				}
				onMergeAndArchive={
					props.onMergeAndArchive ? (branch) => props.onMergeAndArchive!(repo.path, branch) : undefined
				}
				onCheckoutRemoteBranch={
					props.onCheckoutRemoteBranch ? (branch) => props.onCheckoutRemoteBranch!(repo.path, branch) : undefined
				}
				onAutofixIssue={
					props.onAutofixIssue
						? (issueNumber, prompt) => props.onAutofixIssue!(repo.path, issueNumber, prompt)
						: undefined
				}
				onConflictAssist={
					props.onConflictAssist ? (prNumber) => props.onConflictAssist!(repo.path, prNumber) : undefined
				}
				onPushBranch={
					props.onBackgroundGit ? (worktreePath) => props.onBackgroundGit!(worktreePath, "push", ["push"]) : undefined
				}
				onSettings={() => props.onRepoSettings(repo.path)}
				onOpenRemoteMachines={props.onOpenRemoteMachines}
				onRemove={() => props.onRemoveRepo(repo.path)}
				onToggle={() => repositoriesStore.toggleExpanded(repo.path)}
				onToggleCollapsed={() => repositoriesStore.toggleCollapsed(repo.path)}
				onSwitchBranch={(branch) => props.onSwitchBranch?.(repo.path, branch)}
				switchBranchList={() => props.switchBranchLists?.[repo.path] ?? []}
				currentBranch={() => props.currentBranches?.[repo.path] ?? ""}
				onMouseDrag={(e) => drag.handleRepoMouseDrag(e, repo.path)}
			/>
		);
	};

	const renderRepoList = (repos: Accessor<RepositoryState[]>) => (
		<Show when={density() === "rich"} fallback={<For each={repos()}>{(repo) => renderRepoSection(repo)}</For>}>
			<For each={repos().filter(repoIsActive)}>{(repo) => renderRepoSection(repo)}</For>
			<Show when={repos().some((repo) => !repoIsActive(repo))}>
				<div class={s.sectionHeader} data-testid="idle-repos-heading">
					<span class={s.groupName}>{t("sidebar.idleRepos", "Idle")}</span>
					<span class={s.groupRule} aria-hidden="true" />
					<span class={s.groupCount}>{repos().filter((repo) => !repoIsActive(repo)).length}</span>
				</div>
				<For each={repos().filter((repo) => !repoIsActive(repo))}>{(repo) => renderRepoSection(repo, true)}</For>
			</Show>
		</Show>
	);

	let contentRef: HTMLDivElement | undefined;
	return (
		<SidebarDensityContext.Provider value={density}>
			<aside
				id="sidebar"
				class={s.sidebar}
				data-testid="sidebar"
				data-density={density()}
				data-text-step={sidebarTextStep(uiStore.state.sidebarWidth)}
			>
				<AgentsSection
					onShowPrDetail={(repoPath, branch) => {
						setPrDetailIsManual(true);
						setPrDetailTarget({ repoPath, branch });
					}}
				/>
				<NeedsYouBanner scroller={() => contentRef} />
				{/* Content */}
				<div class={s.content} ref={contentRef}>
					{/* Repo filter status — only rendered while the "active only" filter is
				    engaged (toggled from the toolbar icon). Keeps it unmistakable that
				    repos are hidden, so nobody panics, while taking zero space at rest. */}
					<Show when={hasVisibleRepos() && (uiStore.state.repoFilterActiveOnly || uiStore.state.repoFilterHarnessOnly)}>
						<Button
							size="compact"
							variant="ghost"
							class={s.filterStatus}
							data-testid="sidebar-filter-status"
							onClick={clearRepoFilters}
							data-tooltip={t("sidebar.filterShowAll", "Show all")}
							data-tooltip-pos="bottom"
						>
							<svg width="11" height="11" viewBox="0 0 16 16" fill="none" aria-hidden="true">
								<path
									d="M1.5 2.5h13l-5 6v5l-3 1.5v-6.5l-5-6Z"
									stroke="currentColor"
									stroke-width="1.3"
									stroke-linejoin="round"
								/>
							</svg>
							<span>
								{uiStore.state.repoFilterHarnessOnly
									? t("sidebar.filterHarnessOnly", "H · live harness")
									: t("sidebar.filterActiveOnly", "Active only")}{" "}
								· {shownRepoCount()}/{totalRepoCount()}
							</span>
							<span class={s.filterStatusClear}>{t("sidebar.filterShowAll", "Show all")}</span>
						</Button>
					</Show>

					{/* Repository Section */}
					<div>
						<div class={s.repoList} data-sidebar-list>
							{/* Grouped repos */}
							<For each={filteredLayout().groups}>
								{(entry) => (
									<GroupSection
										group={entry.group}
										repos={entry.repos}
										onRename={handleGroupRename}
										onColorChange={handleGroupColorChange}
										onMouseDrag={(e) => drag.handleGroupMouseDrag(e, entry.group.id)}
										dragOverClass={
											drag.dragOverGroupId() === entry.group.id && drag.dragPayload()?.type !== "repo"
												? (DRAG_CLASSES[drag.dragOverGroupSide() ?? ""] ?? undefined)
												: drag.dragOverGroupId() === entry.group.id && drag.dragPayload()?.type === "repo"
													? DRAG_CLASSES["target"]
													: undefined
										}
									>
										{renderRepoList(() => entry.repos)}
									</GroupSection>
								)}
							</For>
							{/* Ungrouped repos */}
							{renderRepoList(() => filteredLayout().ungrouped)}
							<Show when={!hasVisibleRepos()}>
								<div class={s.empty}>
									<p>{t("sidebar.noRepositories", "No repositories")}</p>
									<Button size="compact" variant="ghost" onClick={handleAddRepoClick}>
										{t("sidebar.addRepository", "Add Repository")}
									</Button>
								</div>
							</Show>
							{/* Filter hides every repo — offer a way back to "all" */}
							<Show when={hasVisibleRepos() && !hasFilteredRepos()}>
								<div class={s.empty}>
									<p>
										{uiStore.state.repoFilterHarnessOnly
											? t("sidebar.noHarnessRepos", "No live harness sessions")
											: t("sidebar.noActiveRepos", "No repositories with open terminals")}
									</p>
									<Button size="compact" variant="ghost" onClick={clearRepoFilters}>
										{t("sidebar.filterShowAll", "Show all")}
									</Button>
								</div>
							</Show>
						</div>
					</div>
				</div>

				<GlobalWorkspaceEntry />

				{/* Git Quick Actions (Story 050) */}
				<Show when={repositoriesStore.getActive()}>
					<div class={s.gitQuickActions}>
						<svg
							class={s.gitQuickLabel}
							width="10"
							height="28"
							viewBox="0 0 10 28"
							aria-hidden="true"
							onClick={() => uiStore.toggleGitPanelOnTab("branches")}
							style={{ cursor: "pointer" }}
						>
							<text
								x="5"
								y="14"
								transform="rotate(-90 5 14)"
								text-anchor="middle"
								dominant-baseline="central"
								fill="currentColor"
								font-size="8.5"
								font-weight="700"
								letter-spacing="0.12em"
								font-family="system-ui,-apple-system,sans-serif"
							>
								GIT
							</text>
						</svg>
						<div class={s.gitQuickBtns}>
							<Button
								size="compact"
								variant="ghost"
								class={s.gitQuickBtn}
								classList={{ [s.loading]: props.runningGitOps?.has("pull") }}
								disabled={props.runningGitOps?.has("pull")}
								onClick={() => {
									const repo = repositoriesStore.getActive();
									if (repo) props.onBackgroundGit?.(repo.path, "pull", ["pull"]);
								}}
								data-tooltip={t("sidebar.gitPull", "Pull latest changes")}
							>
								<span class={s.gitQuickIcon}>
									{/* arrow-down-to-line */}
									<svg width="13" height="13" viewBox="0 0 16 16" fill="none">
										<path
											d="M8 2v9M4 8l4 4 4-4M2 14h12"
											stroke="currentColor"
											stroke-width="1.4"
											stroke-linecap="round"
											stroke-linejoin="round"
										/>
									</svg>
								</span>
								{t("sidebar.gitPullLabel", "Pull")}
							</Button>
							<Button
								size="compact"
								variant="ghost"
								class={s.gitQuickBtn}
								classList={{ [s.loading]: props.runningGitOps?.has("push") }}
								disabled={props.runningGitOps?.has("push")}
								onClick={() => {
									const repo = repositoriesStore.getActive();
									if (repo) props.onBackgroundGit?.(repo.path, "push", ["push"]);
								}}
								data-tooltip={t("sidebar.gitPush", "Push commits")}
							>
								<span class={s.gitQuickIcon}>
									{/* arrow-up-from-line */}
									<svg width="13" height="13" viewBox="0 0 16 16" fill="none">
										<path
											d="M8 14V5M4 8l4-4 4 4M2 2h12"
											stroke="currentColor"
											stroke-width="1.4"
											stroke-linecap="round"
											stroke-linejoin="round"
										/>
									</svg>
								</span>
								{t("sidebar.gitPushLabel", "Push")}
							</Button>
							<Button
								size="compact"
								variant="ghost"
								class={s.gitQuickBtn}
								classList={{ [s.loading]: props.runningGitOps?.has("fetch") }}
								disabled={props.runningGitOps?.has("fetch")}
								onClick={() => {
									const repo = repositoriesStore.getActive();
									if (repo) props.onBackgroundGit?.(repo.path, "fetch", ["fetch", "--all"]);
								}}
								data-tooltip={t("sidebar.gitFetch", "Fetch from all remotes")}
							>
								<span class={s.gitQuickIcon}>
									{/* refresh-cw */}
									<svg width="13" height="13" viewBox="0 0 16 16" fill="none">
										<path
											d="M1 4s.5-1 3-2.5A7 7 0 0 1 15 8"
											stroke="currentColor"
											stroke-width="1.4"
											stroke-linecap="round"
										/>
										<path
											d="M15 12s-.5 1-3 2.5A7 7 0 0 1 1 8"
											stroke="currentColor"
											stroke-width="1.4"
											stroke-linecap="round"
										/>
										<path
											d="M1 1v3h3M15 15v-3h-3"
											stroke="currentColor"
											stroke-width="1.4"
											stroke-linecap="round"
											stroke-linejoin="round"
										/>
									</svg>
								</span>
								{t("sidebar.gitFetchLabel", "Fetch")}
							</Button>
							<Button
								size="compact"
								variant="ghost"
								class={s.gitQuickBtn}
								classList={{ [s.loading]: props.runningGitOps?.has("stash") }}
								disabled={props.runningGitOps?.has("stash")}
								onClick={() => {
									const repo = repositoriesStore.getActive();
									if (repo) props.onBackgroundGit?.(repo.path, "stash", ["stash"]);
								}}
								data-tooltip={t("sidebar.gitStash", "Stash changes")}
							>
								<span class={s.gitQuickIcon}>
									{/* layers/stash */}
									<svg width="13" height="13" viewBox="0 0 16 16" fill="none">
										<path
											d="M1.5 6 8 9.5 14.5 6M1.5 10 8 13.5 14.5 10M8 2.5 14.5 6 8 9.5 1.5 6 8 2.5Z"
											stroke="currentColor"
											stroke-width="1.3"
											stroke-linejoin="round"
										/>
									</svg>
								</span>
								{t("sidebar.gitStashLabel", "Stash")}
							</Button>
						</div>
					</div>
				</Show>

				{/* Footer */}
				<div class={s.footer}>
					<Button
						size="compact"
						variant="ghost"
						class={s.addRepo}
						onClick={handleAddRepoClick}
						data-tooltip={t("sidebar.addRepository", "Add Repository")}
						data-tooltip-align="left"
					>
						<svg class={s.addRepoIcon} width="14" height="14" viewBox="0 0 16 16" fill="none">
							<path
								d="M1.5 2A1.5 1.5 0 0 1 3 .5h3.379a1.5 1.5 0 0 1 1.06.44l1.122 1.12H13A1.5 1.5 0 0 1 14.5 3.5v9a1.5 1.5 0 0 1-1.5 1.5H3A1.5 1.5 0 0 1 1.5 12.5V2Z"
								stroke="currentColor"
								stroke-width="1.2"
							/>
						</svg>
						{t("sidebar.addRepository", "Add Repository")}
					</Button>
					<div class={s.footerIcons}>
						<Show when={parkedCount() > 0}>
							<Button
								size="compact"
								variant="ghost"
								class={s.footerAction}
								onClick={() => setParkedPopoverVisible((v) => !v)}
								aria-label={t("sidebar.parkedRepos", "Parked repositories")}
								data-tooltip={t("sidebar.parkedRepos", "Parked repositories")}
								style={{ position: "relative" }}
							>
								<svg width="15" height="15" viewBox="0 0 16 16" fill="none">
									<path d="M2 3h12v2H2zM3 5v8h10V5" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" />
									<path d="M5 8h6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
								</svg>
								<CountBadge count={parkedCount()} />
							</Button>
						</Show>
						<Show when={repositoriesStore.state.staleTempCandidates.length > 0}>
							<Button
								size="compact"
								variant="ghost"
								class={s.footerAction}
								onClick={() => setStaleTempPopoverVisible((v) => !v)}
								aria-label={t("sidebar.staleTempRepos", "Stale repositories awaiting repair")}
								data-tooltip={t("sidebar.staleTempRepos", "Stale repositories awaiting repair")}
								style={{ position: "relative", color: "var(--error)" }}
							>
								<svg width="15" height="15" viewBox="0 0 16 16" fill="none">
									<path
										d="M8 1.5l6.5 11.5H1.5L8 1.5z"
										stroke="currentColor"
										stroke-width="1.2"
										stroke-linejoin="round"
									/>
									<path d="M8 6v3.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
									<circle cx="8" cy="11.2" r="0.7" fill="currentColor" />
								</svg>
								<CountBadge count={repositoriesStore.state.staleTempCandidates.length} tone="error" />
							</Button>
						</Show>
						<Show when={tunnelsStore.state.profiles.length > 0}>
							{(() => {
								const connectedCount = () =>
									Object.values(tunnelsStore.state.activeTunnels).filter((t) => t.status.type === "connected").length;
								return (
									<Button
										size="compact"
										variant="ghost"
										class={s.footerAction}
										onClick={() => tunnelPanelStore.toggle()}
										aria-label={`SSH Tunnels (${connectedCount()} connected)`}
										data-tooltip={`SSH Tunnels (${connectedCount()} connected)`}
										style={{ position: "relative", color: connectedCount() > 0 ? undefined : "var(--fg-muted)" }}
									>
										<svg viewBox="0 0 24 24" width="15" height="15" fill="currentColor">
											<path d="M12 1L3 5v6c0 5.55 3.84 10.74 9 12 5.16-1.26 9-6.45 9-12V5l-9-4zm0 10.99h7c-.53 4.12-3.28 7.79-7 8.94V12H5V6.3l7-3.11v8.8z" />
										</svg>
										<CountBadge count={connectedCount()} tone="success" />
									</Button>
								);
							})()}
						</Show>
						<Button
							size="compact"
							variant="ghost"
							class={s.footerAction}
							onClick={props.onOpenHelp}
							aria-label={t("sidebar.help", "Help")}
							data-tooltip={t("sidebar.help", "Help")}
							data-tooltip-align="right"
						>
							<svg width="15" height="15" viewBox="0 0 16 16" fill="none">
								<circle cx="8" cy="8" r="6.5" stroke="currentColor" stroke-width="1.2" />
								<path
									d="M6 6.2a2 2 0 0 1 3.9.6c0 1.2-1.9 1.2-1.9 2.2"
									stroke="currentColor"
									stroke-width="1.2"
									stroke-linecap="round"
								/>
								<circle cx="8" cy="11.5" r="0.7" fill="currentColor" />
							</svg>
						</Button>
						<Button
							size="compact"
							variant="ghost"
							class={s.footerAction}
							onClick={props.onOpenSettings}
							aria-label={t("sidebar.settings", "Settings")}
							data-tooltip={t("sidebar.settings", "Settings")}
							data-tooltip-align="right"
						>
							<svg width="15" height="15" viewBox="0 0 16 16" fill="none">
								<path
									d="M6.5 1.5h3l.4 1.8a5 5 0 011.2.7l1.7-.6 1.5 2.6-1.3 1.2a5 5 0 010 1.4l1.3 1.2-1.5 2.6-1.7-.6a5 5 0 01-1.2.7l-.4 1.8h-3l-.4-1.8a5 5 0 01-1.2-.7l-1.7.6-1.5-2.6 1.3-1.2a5 5 0 010-1.4L1.7 5.7l1.5-2.6 1.7.6a5 5 0 011.2-.7z"
									stroke="currentColor"
									stroke-width="1.2"
									stroke-linejoin="round"
								/>
								<circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.2" />
							</svg>
						</Button>
					</div>
				</div>

				{/* Parked repos popover */}
				<Show when={parkedPopoverVisible()}>
					<ParkedReposPopover
						onClose={() => setParkedPopoverVisible(false)}
						onRemove={(repoPath) => props.onRemoveRepo(repoPath)}
						onUnpark={(repoPath) => {
							repositoriesStore.setPark(repoPath, false);
							setParkedPopoverVisible(false);
							repositoriesStore.setActive(repoPath);
							const repo = repositoriesStore.get(repoPath);
							const branch = repo?.activeWorkspaceId || Object.keys(repo?.workspaces ?? {})[0];
							if (branch) props.onBranchSelect(repoPath, branch);
						}}
					/>
				</Show>

				{/* Stale-temp repair popover (#763-d219) */}
				<Show when={staleTempPopoverVisible()}>
					<StaleTempRepairPopover onClose={() => setStaleTempPopoverVisible(false)} />
				</Show>

				{/* PR detail popover (triggered from PrStateBadge click) */}
				<Show when={prDetailTarget()}>
					{(target) => (
						<PrDetailPopover
							repoPath={target().repoPath}
							branch={target().branch}
							onClose={dismissPrDetail}
							onReview={props.onReviewPr}
						/>
					)}
				</Show>

				{/* Group rename dialog */}
				<PromptDialog
					visible={renameGroupTarget() !== null}
					title="Rename Group"
					placeholder="New group name"
					confirmLabel="Rename"
					onClose={() => setRenameGroupTarget(null)}
					onConfirm={(name) => {
						const groupId = renameGroupTarget();
						if (groupId) repositoriesStore.renameGroup(groupId, name);
						setRenameGroupTarget(null);
					}}
				/>

				{/* Group color dialog */}
				<ColorPickerDialog
					visible={colorGroupTarget() !== null}
					title="Group Color"
					currentColor={colorGroupTarget() ? (repositoriesStore.state.groups[colorGroupTarget()!]?.color ?? "") : ""}
					onClose={() => setColorGroupTarget(null)}
					onConfirm={(color) => {
						const groupId = colorGroupTarget();
						if (groupId) repositoriesStore.setGroupColor(groupId, color);
						setColorGroupTarget(null);
					}}
				/>

				{/* Drag handle for resizing */}
				<div class={s.resizeHandle} onMouseDown={handleResizeStart} />

				{/* Add repo context menu (local vs remote) */}
				<ContextMenu
					items={addRepoMenuItems()}
					x={addRepoMenu.position().x}
					y={addRepoMenu.position().y}
					visible={addRepoMenu.visible()}
					onClose={addRepoMenu.close}
				/>
			</aside>
		</SidebarDensityContext.Provider>
	);
};

export default Sidebar;
