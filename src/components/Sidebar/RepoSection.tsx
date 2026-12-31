import { type Component, createEffect, createMemo, createSignal, For, type JSX, onCleanup, Show } from "solid-js";
import { shortenHomePath } from "../../platform";
import { agentsSection } from "../../stores/agentsSection";
import { appLogger } from "../../stores/appLogger";
import { githubStore } from "../../stores/github";
import { globalWorkspaceStore } from "../../stores/globalWorkspace";
import { handTo } from "../../stores/handTo";
import type { RepositoryState, WorkspaceState } from "../../stores/repositories";
import { repositoriesStore } from "../../stores/repositories";
import { type TerminalState, terminalsStore } from "../../stores/terminals";
import { writeClipboard } from "../../utils/clipboard";
import { activePrStatus } from "../../utils/mergedPrGrace";
import { effectiveMergeMethod } from "../../utils/prMerge";
import { revealRepoInSidebar } from "../../utils/revealRepoInSidebar";
import { HandReceiptChip, handToSubmenu } from "../Bots/HandTo";
import { createSessionCopyItems } from "../ContextMenu/sessionCopyItems";
import { Button } from "../ui/Button";
import { removeSelectedWorktrees, SafeWorktreesDialog, type SafeWorktreesReport } from "./SafeWorktreesDialog";
import { WorktreeDiagnosticRow } from "./WorktreeDiagnosticRow";

export { effectiveMergeMethod };

import { t } from "../../i18n";
import { invoke } from "../../invoke";
import { contextMenuActionsStore } from "../../stores/contextMenuActionsStore";
import { keptCheckoutsStore } from "../../stores/keptCheckouts";
import { progressStore } from "../../stores/progress";
import { remoteConnectionsStore } from "../../stores/remoteConnections";
import { repoSettingsStore } from "../../stores/repoSettings";
import { settingsStore } from "../../stores/settings";
import { sidebarPluginStore } from "../../stores/sidebarPluginStore";
import { uiStore } from "../../stores/ui";
import { isTauri } from "../../transport";
import { cx } from "../../utils";
import { onClickKeyDown } from "../../utils/a11y";
import { compareBranches } from "../../utils/branchSort";
import { displayTask } from "../../utils/displayTask";
import { keyFor } from "../../utils/hotkey";
import { navigateToTerminal } from "../../utils/navigateToTerminal";
import { handleOpenUrl } from "../../utils/openUrl";
import { timeSync } from "../../utils/perfTrace";
import { useSidebarDensity } from "../../utils/sidebarDensity";
import {
	agentFacts,
	branchFacts,
	compactAge as compactActivityAge,
	countWorktrees,
	createMinuteClock,
	isQuietBranch,
	repoFacts,
	STALE_AFTER_DAYS,
	SUBAGENT_COLLAPSE_AFTER,
	type SubagentRow,
	splitBranchPath,
	subagentRows,
} from "../../utils/sidebarRich";
import { terminalActivityOf } from "../../utils/terminalActivityOf";
import { isWorkingActivity, terminalVisualState } from "../../utils/terminalVisualState";
import type { ContextMenuItem } from "../ContextMenu";
import { ContextMenu, createContextMenu } from "../ContextMenu";
import {
	AGENT_LAUNCH_LONG_PRESS_MS,
	createAgentLaunchMenu,
	swallowReleaseMouseDown,
} from "../ContextMenu/createAgentLaunchMenu";
import { remoteUrlToGitHub } from "../GitPanel/BranchesTab";
import { PromptDialog } from "../PromptDialog";
import b from "../shared/branch.module.css";
import { AgentIcon } from "../ui/AgentIcon";
import { ChevronIcon } from "../ui/ChevronIcon";
import { SubAgentIcon } from "../ui/SubAgentIcon";
import { BranchItemBadge } from "./BranchItemBadge";
import { DetachedWorktreeRow } from "./DetachedWorktreeRow";
import { hasLiveHarness, isLiveHarness } from "./liveHarness";
import { PR_STATE_LABELS, PrStateBadge, prBadgeKind } from "./PrStateBadge";
import s from "./Sidebar.module.css";
import { SidebarPluginSection } from "./SidebarPluginSection";

const BRANCH_ICON_CLASSES: Record<string, string> = {
	main: s.branchIconMain,
	worktree: s.branchIconWorktree,
	error: s.branchIconError,
	question: s.branchIconQuestion,
	activity: s.branchIconActivity,
	background: s.branchIconBackground,
	unseen: s.branchIconUnseen,
	merged: s.branchIconMerged,
	idle: s.branchIconIdle,
};

/** Branch icon component — icon shape and color driven by terminal state.
 *
 *  Icon shapes:
 *  - Main worktree + main branch → star
 *  - Main worktree + non-main branch (after switch) → branch icon
 *  - Linked worktree → worktree fork icon
 *  - Shell (non-git dir) → terminal icon
 *  - Question (awaiting input) → "?" (overrides all)
 *
 *  Color priority (highest wins):
 *  1. question  → --attention (pulsing)
 *  2. busy      → --activity  (pulsing)
 *  3. unseen    → --unseen    (static purple)
 *  4. idle      → --fg-muted  (no open terminal on this branch)
 *  5. base      → --warning (main) or --success (worktree)
 */
export interface BranchIconProps {
	isMainBranch: boolean;
	isMainWorktree: boolean;
	isShell?: boolean;
	hasError?: boolean;
	hasQuestion?: boolean;
	hasBusy?: boolean;
	hasBackground?: boolean;
	hasUnseen?: boolean;
	branchHasTerminals?: boolean;
	isMerged?: boolean;
}

/** Every shape a sidebar row icon can take. The Help > UI legend must explain each. */
export const BRANCH_ICON_SHAPES = ["error", "question", "shell", "star", "merged", "branch", "worktree"] as const;
type BranchIconShape = (typeof BRANCH_ICON_SHAPES)[number];

export function branchIconShape(props: BranchIconProps): BranchIconShape {
	if (props.hasError) return "error";
	if (props.hasQuestion) return "question";
	if (props.isShell) return "shell";
	if (props.isMainWorktree && props.isMainBranch) return "star";
	if (props.isMerged) return "merged";
	if (props.isMainWorktree) return "branch";
	return "worktree";
}

export const BranchIcon: Component<BranchIconProps> = (props) => {
	const iconShape = () => branchIconShape(props);

	/** Single source of truth for icon color — priority cascade.
	 *  Error > question > busy > background > unseen > idle > base.
	 *  A branch with no open terminal is idle (grey), even when other branches
	 *  in the same repo have tabs open — the base color (yellow for main, green
	 *  for worktree) means "has an open tab here, nothing special happening". */
	const colorClass = () => {
		if (props.hasError) return "error";
		if (props.hasQuestion) return "question";
		if (props.hasBusy) return "activity";
		if (props.hasBackground) return "background";
		if (props.hasUnseen) return "unseen";
		if (props.isMerged && !props.isMainBranch) return "merged";
		if (props.branchHasTerminals === false) return "idle";
		if (props.isMainBranch) return "main";
		return "worktree";
	};

	return (
		<span
			class={cx(s.branchIcon, BRANCH_ICON_CLASSES[colorClass()])}
			title={colorClass() === "background" ? t("tabBar.backgroundWork", "Background work") : undefined}
		>
			{(() => {
				switch (iconShape()) {
					case "error":
						return "!";
					case "question":
						return "?";
					case "shell":
						return (
							<svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor">
								<path d="M1 3l5 5-5 5h2l5-5-5-5H1zm7 9h7v2H8v-2z" />
							</svg>
						);
					case "star":
						return (
							<svg viewBox="0 0 16 16" width="12" height="12" fill="currentColor">
								<path d="M9.2 1.2v4.4L13 3.2a1.3 1.3 0 1 1 1.3 2.3L10.5 8l3.8 2.5a1.3 1.3 0 1 1-1.3 2.3L9.2 10.4v4.4a1.2 1.2 0 0 1-2.4 0v-4.4L3 13a1.3 1.3 0 1 1-1.3-2.3L5.5 8 1.7 5.5A1.3 1.3 0 0 1 3 3.2l3.8 2.4V1.2a1.2 1.2 0 0 1 2.4 0z" />
							</svg>
						);
					case "merged":
						/* Option-key shape: the line that left the trunk has rejoined it. */
						return (
							<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
								<path
									d="M1.5 4.5h3.5l5 7h4.5M9.5 4.5h5"
									fill="none"
									stroke="currentColor"
									stroke-width="1.6"
									stroke-linecap="round"
									stroke-linejoin="round"
								/>
							</svg>
						);
					default:
						/* Alternative-key shape for any branch or worktree: a line forking off the trunk. */
						return (
							<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
								<path
									d="M1.5 11.5h3.5l5-7h4.5M9.5 11.5h5"
									fill="none"
									stroke="currentColor"
									stroke-width="1.6"
									stroke-linecap="round"
									stroke-linejoin="round"
								/>
							</svg>
						);
				}
			})()}
		</span>
	);
};

/** Stats badge component - shows additions/deletions */
function compactStat(value: number): string {
	if (value < 1000) return String(value);
	const compact = (value / 1000).toFixed(value < 10_000 ? 1 : 0);
	return `${compact.replace(/\.0$/, "")}k`;
}

/** Marks a branch that has commits not merged into the default branch. Shared with the
 *  Help > UI legend so the legend renders the marker the sidebar shows. */
export const UnmergedMarker: Component = () => (
	<span
		class={s.branchUnmergedMarker}
		aria-label="Unmerged commits"
		data-tooltip={UNMERGED_TOOLTIP}
		data-tooltip-pos="bottom"
		data-tooltip-align="right"
		tabIndex={0}
	>
		{/* An arrow, not an outlined square: the square read as a glyph that failed to load (Boss, 2026-11-22). */}
		<span aria-hidden="true">↑</span>
	</span>
);

/** A branch name with the path up to its last slash muted; the break opportunity sits after the slash. */
const BranchNameText: Component<{ name: string; wrap: boolean }> = (props) => {
	const parts = () => splitBranchPath(props.name);
	return (
		<>
			<Show when={parts()[0]}>
				<span class={s.branchPrefix}>{parts()[0]}</span>
				{/* Compact keeps one ellipsized line; WebKit still breaks at <wbr> under nowrap. */}
				<Show when={props.wrap}>
					<wbr />
				</Show>
			</Show>
			<span class={s.branchLeaf}>{parts()[1]}</span>
		</>
	);
};

/** The main checkout: `isMain` is name-based, so the worktree path is the reliable signal. */
function isMainCheckoutOf(branch: WorkspaceState, repoPath: string): boolean {
	return branch.isMain || branch.worktreePath?.replace(/\/$/, "") === repoPath.replace(/\/$/, "");
}

export const StatsBadge: Component<{
	additions: number;
	deletions: number;
	/** Files a removal would discard. Carried in the tooltip rather than a chip
	 *  of its own: a second chip on the same row said the same thing twice. */
	dirtyFiles?: number;
	onClick?: (e: MouseEvent | KeyboardEvent) => void;
}> = (props) => (
	<Show when={props.additions > 0 || props.deletions > 0}>
		<div
			class={s.branchStats}
			data-tooltip={`Tracked line changes: +${props.additions} -${props.deletions}${
				props.dirtyFiles ? ` — ${props.dirtyFiles} uncommitted file${props.dirtyFiles === 1 ? "" : "s"}` : ""
			}`}
			data-tooltip-pos="bottom"
			data-tooltip-align="right"
			role={props.onClick ? "button" : undefined}
			tabIndex={props.onClick ? 0 : undefined}
			onClick={props.onClick}
			onKeyDown={props.onClick ? onClickKeyDown((e) => props.onClick!(e)) : undefined}
			style={props.onClick ? { cursor: "pointer" } : undefined}
		>
			<Show when={props.additions > 0}>
				<span class={s.statAdd}>+{compactStat(props.additions)}</span>
			</Show>
			<Show when={props.deletions > 0}>
				<span class={s.statDel}>-{compactStat(props.deletions)}</span>
			</Show>
		</div>
	</Show>
);

export { _resetMergedActivityAccum } from "../../stores/mergedPrActivity";

/**
 * Whether a branch shows its nested terminal-tab list. Single source of truth for
 * the feature: gated by the `tabTreeEnabled` setting and available whenever the branch
 * has a terminal. When off, the aria state, row-click toggle and
 * the list itself are all inert.
 */
function getBranchTabsAvailable(branch: WorkspaceState): boolean {
	return settingsStore.state.tabTreeEnabled && branch.terminals.length > 0;
}

type LifecycleStatus = NonNullable<WorkspaceState["lifecycleStatus"]>;

function unknownLifecycleLabel(status: LifecycleStatus | undefined): string {
	return status?.error?.startsWith("Cannot resolve default branch:") ? "No base branch" : "Unknown";
}

const UNMERGED_TOOLTIP = "Branch has commits not merged into the default branch. Merge before deleting the branch.";

/**
 * What removing this workspace would lose, in words. Compact puts the whole
 * sentence on one badge; rich splits it over the dirty chip (`dirty`) and the
 * commit-verdict chip (`commit`) so each chip explains only itself.
 */
function lifecycleTooltip(status: LifecycleStatus, part?: "dirty" | "commit", isMain = false): string {
	if (status.commitStatus === "unknown") {
		const explanation = isMain ? "Status unavailable." : "Status unavailable; removal is blocked.";
		return status.error ? `${explanation} ${status.error}` : explanation;
	}
	const lost = status.dirtyFiles ?? 0;
	if (lost > 0 && part !== "commit") {
		return `${lost} uncommitted file${lost === 1 ? "" : "s"} (staged, unstaged or untracked) would be discarded by removing this workspace.`;
	}
	if (status.commitStatus === "unrelated_history") {
		return "Branch has unrelated history: no common ancestor with the default branch. Keep the branch when removing this workspace; deleting it requires an archive at its current tip.";
	}
	const commitState =
		status.commitStatus === "merged"
			? "HEAD is merged"
			: status.commitStatus === "in_sync"
				? "HEAD is the default branch tip — no commits of its own"
				: status.commitStatus === "pushed_unmerged"
					? "Not merged, but all commits are pushed to the remote branch"
					: "Branch has commits not merged into the default branch";
	const removal =
		status.commitStatus === "unmerged"
			? "merge before deleting the branch"
			: status.removalSafety === "safe"
				? "safe to remove"
				: "destructive confirmation required";
	return `${lost > 0 ? "" : "Clean working tree; "}${commitState}; ${removal}`;
}

const AGENT_STATE_LABEL = {
	working: () => t("sidebar.agentWorking", "Working"),
	stalled: () => t("sidebar.agentStalled", "Stalled"),
	idle: () => t("sidebar.agentIdle", "Idle"),
	input: () => t("sidebar.agentNeedsInput", "Needs input"),
	error: () => t("sidebar.agentError", "Error"),
};

/** The facts a rich agent row prints, read from the live terminal. */
function agentRow(term: TerminalState) {
	const activity = terminalActivityOf(term.id);
	return agentFacts(
		{
			awaitingInput: activity === "error" || activity === "question" ? activity : null,
			busy: isWorkingActivity(activity),
			stalled: activity === "stalled",
			agentIntent: term.agentIntent,
			currentTask: term.currentTask,
			lastPrompt: term.lastPrompt,
		},
		displayTask(term.currentTask, term.agentType),
	);
}

/** Compact has no room for the agent's state word and line; they ride the row's tooltip. */
function agentTooltip(term: TerminalState): string {
	const facts = agentRow(term);
	return facts.line ? `${AGENT_STATE_LABEL[facts.state]()}: ${facts.line}` : AGENT_STATE_LABEL[facts.state]();
}

/** Rich: the live subagents of one agent row; more than a few fold into a count.
 *  Every row and fold renders as a direct child of the guide container. */
/** One in-session subagent: a ring dot for its state, the title with its tool calls, and the age.
 *  The wrapper carries the guide elbow; the row's tooltip would otherwise take its ::after. */
const SubagentItem: Component<{ row: SubagentRow; nested?: boolean }> = (props) => {
	const state = () => (props.row.running ? "running" : props.row.interrupted ? "interrupted" : "returned");
	const label = () =>
		props.row.running
			? t("sidebar.subagentRunning", "Running")
			: props.row.interrupted
				? t("sidebar.subagentInterrupted", "Interrupted")
				: t("sidebar.subagentDone", "Returned");
	return (
		<div class={props.nested ? s.returnedRow : s.guideKid}>
			<div
				class={s.subagentRow}
				data-state={state()}
				data-tooltip={`${label()} · ${props.row.title}`}
				data-tooltip-pos="bottom"
			>
				<span class={cx(s.subagentDot, s[`subagentDot_${state()}`])} role="img" aria-label={label()} />
				<span class={s.subagentTitle}>
					{props.row.title}
					<span class={s.subagentMeta}>
						{" · "}
						{t("sidebar.subagentCalls", "{count} calls", { count: String(props.row.toolCalls) })}
					</span>
				</span>
				<Show when={props.row.interrupted}>
					<span class={s.subagentInterrupted}>{label()}</span>
				</Show>
				<Show when={props.row.age}>
					<span class={s.subagentAge}>{props.row.age}</span>
				</Show>
			</div>
		</div>
	);
};

const SubagentList: Component<{ rows: SubagentRow[] }> = (props) => {
	const [open, setOpen] = createSignal(false);
	const [returnedOpen, setReturnedOpen] = createSignal(false);
	const running = () => props.rows.filter((row) => row.running);
	const interrupted = () => props.rows.filter((row) => row.interrupted);
	const returned = () => props.rows.filter((row) => !row.running && !row.interrupted);
	const folded = () => running().length > SUBAGENT_COLLAPSE_AFTER && !open();
	return (
		<Show when={props.rows.length > 0}>
			<Show
				when={!folded()}
				fallback={
					<div class={s.guideKid}>
						<Button
							size="compact"
							variant="ghost"
							class={s.subagentFold}
							onClick={() => setOpen(true)}
							aria-expanded="false"
						>
							{t("sidebar.subagentCount", "{count} subagents", { count: String(running().length) })}
						</Button>
					</div>
				}
			>
				<For each={[...running(), ...interrupted()]}>{(row) => <SubagentItem row={row} />}</For>
				<Show when={running().length > SUBAGENT_COLLAPSE_AFTER}>
					<div class={s.guideKid}>
						<Button
							size="compact"
							variant="ghost"
							class={s.subagentFold}
							onClick={() => setOpen(false)}
							aria-expanded="true"
						>
							{t("sidebar.subagentCollapse", "Collapse")}
						</Button>
					</div>
				</Show>
			</Show>
			{/* The fold is the header of the finished rows: they open below it. */}
			<Show when={returned().length > 0}>
				<div class={cx(s.guideKid, s.returnedGroup)}>
					<Button
						size="compact"
						variant="ghost"
						class={s.subagentFold}
						data-testid="returned-subagent-fold"
						aria-expanded={returnedOpen()}
						onClick={() => {
							setReturnedOpen((value) => !value);
							setOpen(true);
						}}
					>
						<span class={cx(s.sectionChevron, returnedOpen() && s.expanded)}>
							<ChevronIcon />
						</span>
						{t("sidebar.returnedCount", "{count} done", { count: String(returned().length) })}
					</Button>
					<Show when={returnedOpen()}>
						<div class={s.returnedRows}>
							<For each={returned()}>{(row) => <SubagentItem row={row} nested />}</For>
						</div>
					</Show>
				</div>
			</Show>
		</Show>
	);
};

/** Navigation summaries preserve the workspace placement of children in other repos. */
const CrossRepoChildren: Component<{ parentId: string; repoPath: string }> = (props) => {
	const targets = createMemo(() => {
		const children = new Set(terminalsStore.family().childrenOf(props.parentId));
		if (children.size === 0) return [];
		return Object.values(repositoriesStore.state.repositories)
			.filter((repo) => repo.path !== props.repoPath)
			.map((repo) => ({
				repo,
				ids: [...new Set(Object.values(repo.workspaces).flatMap((workspace) => workspace.terminals))].filter((id) =>
					children.has(id),
				),
			}))
			.filter((target) => target.ids.length > 0);
	});
	const reveal = (repo: RepositoryState, id: string) => {
		revealRepoInSidebar(repo.path);
		const workspace = Object.values(repo.workspaces).find((item) => item.terminals.includes(id));
		if (workspace?.tabsCollapsed) repositoriesStore.toggleWorkspaceTabsCollapsed(repo.path, workspace.workspaceId);
		navigateToTerminal(id);
	};
	return (
		<For each={targets()}>
			{(target) => (
				<div class={s.guideKid}>
					<Button
						size="compact"
						variant="ghost"
						class={s.crossRepoChildren}
						data-testid="cross-repo-child-link"
						data-tooltip={target.repo.displayName}
						data-tooltip-pos="bottom"
						onClick={() => reveal(target.repo, target.ids[0])}
					>
						<span>
							{t(
								target.ids.length === 1 ? "sidebar.agentInRepo" : "sidebar.agentsInRepo",
								target.ids.length === 1 ? "{count} agent in {repo}" : "{count} agents in {repo}",
								{
									count: String(target.ids.length),
									repo: target.repo.displayName,
								},
							)}
						</span>
						<ChevronIcon />
					</Button>
				</div>
			)}
		</For>
	);
};

/** Collapsible activity card for the terminals attached to a branch. */
const BranchTabList: Component<{ terminalIds: string[]; repoPath: string }> = (props) => {
	const sessionMenu = createContextMenu();
	const [menuTerminalId, setMenuTerminalId] = createSignal<string | null>(null);
	const copyItems = createSessionCopyItems(menuTerminalId, sessionMenu.visible);
	const sessionMenuItems = (): ContextMenuItem[] => [
		...copyItems(),
		{ label: "", separator: true, action: () => {} },
		{
			label: globalWorkspaceStore.isPromoted(menuTerminalId() ?? "")
				? t("tabBar.removeFromWorkspace", "Remove from Global Workspace")
				: t("tabBar.promoteToWorkspace", "Add to Global Workspace"),
			action: () => {
				const id = menuTerminalId();
				if (id) globalWorkspaceStore.togglePromote(id);
			},
		},
	];
	const density = useSidebarDensity();
	const rich = () => density() === "rich";
	// Only rich ticks; compact reads the age once per render, as it always did.
	const now = createMinuteClock(rich);
	const clock = () => (rich() ? now() : Date.now());
	const order = createMemo(() => new Map(props.terminalIds.map((id, index) => [id, index])));
	// The shared tree may cross repo/workspace boundaries, but Rich only nests on this branch.
	const topLevel = () => {
		if (!rich()) return props.terminalIds;
		const family = terminalsStore.family();
		return props.terminalIds.filter((id) => !order().has(family.parentOf(id) ?? ""));
	};
	const childrenOf = (id: string) =>
		terminalsStore
			.family()
			.childrenOf(id)
			.filter((child) => order().has(child))
			.sort((a, b) => (order().get(a) ?? 0) - (order().get(b) ?? 0));

	onCleanup(progressStore.holdSidebarFlow(props.repoPath));
	// Subagents come from the project flow: ask for it while rich shows an agent,
	// again on every busy flip and every minute.
	createEffect(() => {
		now();
		if (!rich()) return;
		// Read every terminal: a short-circuiting some() would stop tracking the busy flips of
		// the terminals after the first agent.
		let live = false;
		for (const id of props.terminalIds) {
			terminalsStore.isBusy(id);
			if (terminalsStore.get(id)?.agentType) live = true;
		}
		if (live) void progressStore.refreshSidebarFlow(props.repoPath);
	});
	const subagents = (term: TerminalState) =>
		subagentRows(progressStore.sidebarFlow(props.repoPath), term.sessionId, clock());
	const tLabelBackground = () => t("tabBar.backgroundWork", "Background work");
	const renderTab = (id: string): JSX.Element => {
		const term = () => terminalsStore.get(id);
		const isActive = () => terminalsStore.state.activeId === id;
		// The row shows the tab title, as the tab bar does; what the agent is
		// doing goes in the tooltip.
		const activity = () => term()?.name ?? null;
		const detail = () => {
			const t = term();
			return t ? agentRow(t).line : null;
		};
		const accessibleLabel = () => {
			const t = term();
			if (!t) return undefined;
			const d = detail();
			return d ? `${t.name}: ${d}` : t.name;
		};
		const dotState = () => {
			const t = term();
			if (!t) return "default";
			const activity = terminalActivityOf(id);
			return terminalVisualState({
				error: activity === "error",
				question: activity === "question",
				stalled: activity === "stalled",
				busy: activity === "busy",
				background: activity === "background",
				unseen: t.unseen,
				idle: activity === "idle",
			});
		};
		const dotClass = () => {
			const visualClass = {
				error: s.branchTabDotError,
				question: s.branchTabDotQuestion,
				stalled: s.branchTabDotStalled,
				busy: s.branchTabDotBusy,
				background: s.branchTabDotBackground,
				unseen: s.branchTabDotUnseen,
				idle: s.branchTabDotIdle,
				default: undefined,
			}[dotState()];
			return cx(s.branchTabDot, visualClass);
		};

		return (
			<Show when={term()}>
				{(t) => (
					<div class={s.branchTabNode}>
						<div class={s.branchTabHead}>
							<button
								data-control-layout="row"
								class={cx(s.branchTabItem, isActive() && s.active, rich() && s.branchTabItemRich)}
								onClick={() => navigateToTerminal(id)}
								onContextMenu={(event) => {
									event.stopPropagation();
									setMenuTerminalId(id);
									sessionMenu.open(event);
								}}
								aria-label={accessibleLabel()}
								data-tooltip={[
									dotState() === "background"
										? `${t().name} · ${tLabelBackground()}`
										: rich()
											? accessibleLabel()
											: `${t().name} · ${agentTooltip(t())}`,
									t().agentType === "ego" ? t().agentProvider : null,
								]
									.filter(Boolean)
									.join(" · ")}
								data-tooltip-pos="bottom"
							>
								<span class={dotClass()} aria-hidden="true" />
								<Show
									when={t().agentType}
									fallback={
										<span class={s.branchAgentIcon} aria-hidden="true">
											<svg viewBox="0 0 16 16" width="14" height="14" fill="currentColor">
												<path d="M1 3l5 5-5 5h2l5-5-5-5H1zm7 9h7v2H8v-2z" />
											</svg>
										</span>
									}
								>
									{(agent) => (
										<span class={s.branchAgentIcon} aria-hidden="true">
											<AgentIcon agent={agent()} provider={t().agentProvider} size={14} />
										</span>
									)}
								</Show>
								<Show when={activity()}>{(label) => <span class={s.branchAgentActivity}>{label()}</span>}</Show>
								{/* Rich: working, awaiting-input and error rows say their state in a pill. */}
								<Show when={rich() && agentRow(t()).state !== "idle" ? agentRow(t()).state : null}>
									{(state) => (
										<span class={cx(s.agentStatePill, s[`agentStatePill_${state()}`])}>
											{AGENT_STATE_LABEL[state()]()}
										</span>
									)}
								</Show>
								<Show when={terminalsStore.getSubAgentTag(id)}>
									{(parent) => (
										<SubAgentIcon parent={parent()} class={s.branchSubAgentTag} iconClass={s.branchSubAgentIcon} />
									)}
								</Show>
								<Show when={t().abandonedSinceMs}>
									<span class={s.branchAgentActivity}>Abandoned</span>
								</Show>
								<span class={s.branchAgentTime}>
									{compactActivityAge(t().abandonedSinceMs ?? t().lastActivityAt, clock())}
								</span>
								{/* Rich: what the agent is doing, in words, under the tab title. */}
								<Show when={rich() && agentRow(t()).state === "working" ? agentRow(t()).line : null}>
									{(line) => (
										<span class={s.branchTabDetail}>
											<span class={cx(s.branchTabLine, t().agentType && s.branchTabIntent)}>{line()}</span>
										</span>
									)}
								</Show>
							</button>
						</div>
						{/* One guide runs from the parent dot through every child below it:
						    cross-repo links, subagents and nested sessions are all its kids. */}
						<Show when={rich()}>
							<div class={s.branchTabChildren}>
								<CrossRepoChildren parentId={id} repoPath={props.repoPath} />
								<SubagentList rows={subagents(t())} />
								<For each={childrenOf(id)}>{(child) => renderTab(child)}</For>
							</div>
						</Show>
					</div>
				)}
			</Show>
		);
	};
	return (
		<div class={s.branchTabList} role="group" aria-label="Terminal tabs">
			<ContextMenu
				items={sessionMenuItems()}
				x={sessionMenu.position().x}
				y={sessionMenu.position().y}
				visible={sessionMenu.visible()}
				onClose={sessionMenu.close}
			/>
			<For each={topLevel()}>{(id) => renderTab(id)}</For>
		</div>
	);
};

/** Marks a merged worktree that cleanup must keep; the tooltip gives the reason. */
const MergedLock = () => (
	<svg class={s.mergedLock} viewBox="0 0 16 16" fill="currentColor" role="img" aria-label="Kept">
		<path d="M5 7V5a3 3 0 0 1 6 0v2h.5A1.5 1.5 0 0 1 13 8.5v5a1.5 1.5 0 0 1-1.5 1.5h-7A1.5 1.5 0 0 1 3 13.5v-5A1.5 1.5 0 0 1 4.5 7H5Zm1.5 0h3V5a1.5 1.5 0 0 0-3 0v2Z" />
	</svg>
);

/** Branch item component */
export const BranchItem: Component<{
	branch: WorkspaceState;
	repoPath: string;
	isActive: boolean;
	canRemove: boolean;
	shortcutIndex?: number;
	agentMenuItems?: () => ContextMenuItem[];
	onSelect: () => void;
	onAddTerminal: () => void;
	isRemoving?: boolean;
	onRemove: () => void;
	onRename: () => void;
	onCreateBranch?: () => void;
	onShowPrDetail: () => void;
	onShowChanges?: () => void;
	onCreateWorktreeFromBranch?: () => void;
	onMergeAndArchive?: () => void;
	onSwitchBranch?: (branchName: string) => void;
	switchBranchList?: () => string[];
	currentBranch?: () => string;
	githubBaseUrl?: string | null;
	onSetLabel?: (currentLabel: string | undefined) => void;
	/** Set only when another row of this repo is on the same branch, in which case
	 *  the branch name alone does not identify the row. Holds the workspace's
	 *  directory leaf — the one thing that differs. */
}> = (props) => {
	const ctxMenu = createContextMenu();
	// Long press only. The agent list on right click waits for Boss's approval of a
	// change to a sidebar click (AGENTS.md "Sidebar clicks"), so right click keeps
	// opening the row menu. Agent launches also work in non-git shell folders.
	const agentLaunchMenu = createAgentLaunchMenu(() => props.agentMenuItems?.() ?? [], {
		rightClick: false,
	});

	const branchLabel = createMemo(
		() => repoSettingsStore.getEffectiveField(props.repoPath, "branchLabels")?.[props.branch.branchName],
	);

	/** Hover text: enough to tell two same-branch rows apart without widening the row. */
	const rowTitle = createMemo(() => {
		const parts = [branchLabel(), props.branch.branchName].filter(Boolean);
		return parts.join(" — ");
	});

	const pr = createMemo(() => activePrStatus(props.repoPath, props.branch.branchName));
	const checks = createMemo(() => githubStore.getCheckSummary(props.repoPath, props.branch.branchName));
	const hasDiff = () => props.branch.additions > 0 || props.branch.deletions > 0;
	const density = useSidebarDensity();
	const rich = () => density() === "rich";
	const now = createMinuteClock(rich);
	// Ahead/behind is against the upstream: the stores hold nothing against the base branch.
	const remote = createMemo(() => {
		const status = githubStore.getRemoteStatus(props.branch.worktreePath ?? props.repoPath);
		return status?.has_remote && status.current_branch === props.branch.branchName ? status : null;
	});
	const isMainCheckout = () => isMainCheckoutOf(props.branch, props.repoPath);
	const facts = createMemo(() =>
		branchFacts(
			{
				lastCommitTs: props.branch.lastCommitTs,
				ahead: remote()?.ahead,
				behind: remote()?.behind,
				additions: props.branch.additions,
				deletions: props.branch.deletions,
				dirtyFiles: props.branch.lifecycleStatus?.dirtyFiles,
				isMerged: props.branch.isMerged,
				commitStatus: props.branch.lifecycleStatus?.commitStatus,
				isMain: isMainCheckout(),
			},
			// Compact prints no age, so its tooltip reads the clock once instead of subscribing.
			rich() ? now() : Date.now(),
		),
	);
	// The state word the compact badge keeps in its tooltip, which touch cannot read.
	const prStateLabel = (p: NonNullable<ReturnType<typeof pr>>) =>
		PR_STATE_LABELS[
			prBadgeKind({
				state: p.state,
				isDraft: p.is_draft,
				mergeable: p.mergeable,
				conflictState: p.conflict_state,
				reviewDecision: p.review_decision,
				ciFailed: checks()?.failed,
				ciPending: checks()?.pending,
				unresolvedThreads: p.unresolved_threads,
				unresolvedThreadsTruncated: p.unresolved_threads_truncated,
			})
		];
	const lifecycle = () => props.branch.lifecycleStatus;
	/** Why a merged worktree must stay: the backend sweep's safety verdict. */
	const mergedHold = () => {
		const status = lifecycle();
		if (status?.commitStatus !== "merged") return null;
		const decision = status.cleanupDecision;
		return decision?.reason === "safety-blocked" || decision?.reason === "archive-refused" ? decision.detail : null;
	};
	const mergedTip = () =>
		[mergedHold() && `${t("sidebar.keptReason", "Kept")}: ${mergedHold()}`, tipFor("commit")]
			.filter(Boolean)
			.join(" · ");
	const mergedSummary = () =>
		rich() &&
		!props.branch.isMain &&
		!!props.branch.worktreePath &&
		props.branch.worktreePath.replace(/\/$/, "") !== props.repoPath.replace(/\/$/, "") &&
		props.branch.terminals.length === 0 &&
		lifecycle()?.commitStatus === "merged" &&
		lifecycle()?.dirtyFiles != null;

	const tipFor = (part: "dirty" | "commit") => {
		const status = lifecycle();
		if (!status || (isMainCheckout() && status.commitStatus !== "unknown")) return undefined;
		return lifecycleTooltip(status, part, isMainCheckout());
	};
	const staleTooltip = () =>
		t("sidebar.staleHint", "Stale: no commit for more than {days} days and not merged", {
			days: String(STALE_AFTER_DAYS),
		});
	// Compact has no room for these facts; they ride the branch name's tooltip (see nameTooltip).
	const factsTooltip = () =>
		[
			facts().commitAge && `${t("sidebar.lastCommit", "Last commit")}: ${facts().commitAge}`,
			facts().sync && `${t("sidebar.aheadBehind", "Ahead / behind upstream")}: ${facts().sync}`,
			facts().state === "stale" && staleTooltip(),
		]
			.filter(Boolean)
			.join(" · ");
	// The one overlay of the name: the full name, plus (compact only) the facts the row has no room for.
	const nameTooltip = () =>
		[...new Set([rowTitle(), factsTooltip(), pr()?.title, tipFor("dirty"), tipFor("commit")])]
			.filter(Boolean)
			.join(" · ");
	// Select this branch/worktree first so the Git panel targets it (it follows
	// activeWorktreePath), then open the changes tab — otherwise a chip would
	// show the active branch's diff instead of this row's.
	const showChanges = (e: MouseEvent | KeyboardEvent) => {
		e.stopPropagation();
		props.onSelect();
		props.onShowChanges?.();
	};

	const mergedLocked = () => !!mergedHold() || keptCheckoutsStore.isKept(props.repoPath, props.branch.branchName);
	const canRemoveWorktree = () =>
		!props.branch.isMain &&
		!!props.branch.worktreePath &&
		props.branch.worktreePath !== props.repoPath &&
		props.canRemove &&
		!(facts().state === "merged" && mergedLocked());
	const MergedPill = () => (
		<span
			class={cx(s.richPill, s.richPillMerged)}
			data-testid="merged-badge"
			data-tooltip={mergedTip()}
			data-tooltip-pos="bottom"
			data-tooltip-align="right"
		>
			<Show when={mergedLocked()}>
				<MergedLock />
			</Show>
			{t("sidebar.merged", "Merged")}
		</span>
	);

	const shortcutHint = () => (props.shortcutIndex !== undefined ? keyFor(`switch-branch-${props.shortcutIndex}`) : "");
	const prBadge = () => (
		<Show when={pr()}>
			<span
				class={(() => {
					const st = pr()?.state?.toLowerCase();
					return st === "closed" || st === "merged" ? s.prBadgeDimmed : undefined;
				})()}
				onClick={(e) => {
					e.stopPropagation();
					props.onShowPrDetail();
				}}
			>
				<PrStateBadge
					onContextMenu={(event) =>
						handTo.showMenu(
							{
								path: props.branch.worktreePath ?? props.repoPath,
								branch: props.branch.branchName,
								work_item: { source: "pr", id: String(pr()!.number) },
							},
							event,
						)
					}
					compact
					prNumber={pr()!.number}
					state={pr()!.state}
					isDraft={pr()!.is_draft}
					mergeable={pr()!.mergeable}
					conflictState={pr()!.conflict_state}
					reviewDecision={pr()!.review_decision}
					ciPassed={checks()?.passed}
					ciFailed={checks()?.failed}
					ciPending={checks()?.pending}
					unresolvedThreads={pr()!.unresolved_threads}
					unresolvedThreadsTruncated={pr()!.unresolved_threads_truncated}
					dirtyFiles={props.branch.lifecycleStatus?.dirtyFiles ?? undefined}
				/>
			</span>
		</Show>
	);
	// Rich: uncommitted files as a yellow badge; it opens Changes like the diff chip.
	const dirtyBadge = () => (
		<Show when={facts().dirtyFiles > 0}>
			<span
				class={s.dirtyBadge}
				data-testid="dirty-badge"
				data-tooltip={tipFor("dirty")}
				data-tooltip-pos="bottom"
				role={props.onShowChanges ? "button" : undefined}
				tabIndex={props.onShowChanges ? 0 : undefined}
				onClick={props.onShowChanges ? showChanges : undefined}
				onKeyDown={props.onShowChanges ? onClickKeyDown(showChanges) : undefined}
				style={props.onShowChanges ? { cursor: "pointer" } : undefined}
			>
				<span class={s.dirtyDot} aria-hidden="true" />
				<span class={s.dirtyCount}>{facts().dirtyFiles}</span>
			</span>
		</Show>
	);

	const hasError = () => props.branch.terminals.some((id) => terminalsStore.get(id)?.sessionActivity === "error");

	const hasQuestion = () => props.branch.terminals.some((id) => terminalsStore.get(id)?.sessionActivity === "question");

	// The shared terminal projection, as the rows and the dots read it.
	const hasBusy = () => props.branch.terminals.some((id) => terminalActivityOf(id) === "busy");
	const hasBackground = () => props.branch.terminals.some((id) => terminalActivityOf(id) === "background");

	const hasUnseen = () => props.branch.terminals.some((id) => terminalsStore.get(id)?.unseen);

	const handleDoubleClick = (e: MouseEvent) => {
		e.stopPropagation();
		if (props.branch.isMain || props.branch.isShell) {
			if (props.branch.savedTerminals?.length) return;
			props.onAddTerminal();
		} else {
			props.onRename();
		}
	};

	// A row click opens the branch and nothing else (AGENTS.md "Sidebar clicks").
	// Only the separate chevron expands or collapses the agents, and it stops
	// propagation so the toggle never also opens the branch.
	const toggleAgents = (e: MouseEvent | KeyboardEvent) => {
		e.stopPropagation();
		repositoriesStore.toggleWorkspaceTabsCollapsed(props.repoPath, props.branch.workspaceId);
	};

	const handleCopyPath = async () => {
		const path = props.branch.worktreePath;
		if (path) {
			try {
				await writeClipboard(shortenHomePath(path));
			} catch (err) {
				appLogger.warn("app", "Failed to copy path to clipboard", err);
			}
		}
	};

	const contextMenuItems = (): ContextMenuItem[] => {
		const isShell = props.branch.isShell;
		const hasBranch = !isShell && !!props.branch.branchName;
		const isLinkedWorktree = !!props.branch.worktreePath && props.branch.worktreePath !== props.repoPath;
		const isMainWorktree = props.branch.worktreePath === props.repoPath;

		// Group 1 — quick actions, ordered by real usage frequency (Copy Path and the
		// GitHub links are the most-used, so they lead).
		const quick: ContextMenuItem[] = [
			{
				label: "Copy Path",
				title: props.branch.worktreePath ? shortenHomePath(props.branch.worktreePath) : undefined,
				action: handleCopyPath,
				disabled: !props.branch.worktreePath,
			},
		];
		if (hasBranch && props.githubBaseUrl) {
			const ghBase = props.githubBaseUrl;
			const branchUrl = `${ghBase}/tree/${encodeURIComponent(props.branch.branchName)}`;
			// A branch with a PR opens the PR; otherwise the branch tree.
			const prUrl = githubStore.getPrStatus(props.repoPath, props.branch.branchName)?.url;
			quick.push({ label: "Open in GitHub", action: () => handleOpenUrl(prUrl || branchUrl) });
		}
		quick.push({ label: "Add Terminal", action: props.onAddTerminal });
		const agentItems = props.agentMenuItems?.();
		if (agentItems && agentItems.length > 0) quick.push(...agentItems);
		// "Switch Branch" submenu — only on the main worktree row.
		if (hasBranch && isMainWorktree && props.onSwitchBranch && props.switchBranchList && props.currentBranch) {
			const switchBranch = props.onSwitchBranch;
			const current = props.currentBranch();
			const branchList = props.switchBranchList();
			if (branchList.length > 0) {
				const branchChildren: ContextMenuItem[] = branchList.map((name) => ({
					label: name === current ? `${name}  \u2713` : name,
					action: () => {
						if (name !== current) switchBranch(name);
					},
					disabled: name === current,
				}));
				quick.push({
					label: t("sidebar.switchBranch", "Switch Branch"),
					action: () => {},
					children: branchChildren,
				});
			}
		}

		// Group 2 — git branch lifecycle ("Branch ›" submenu).
		const git: ContextMenuItem[] = [];
		if (!isShell) {
			const branchOps: ContextMenuItem[] = [];
			if (props.onCreateBranch) {
				branchOps.push({ label: "Create Branch…", action: props.onCreateBranch });
			}
			branchOps.push({
				label: "Rename Branch",
				action: props.onRename,
				disabled: props.branch.isMain,
			});
			if (!props.branch.isMain && !props.branch.worktreePath && props.onCreateWorktreeFromBranch) {
				branchOps.push({ label: "Create Worktree", action: props.onCreateWorktreeFromBranch });
			}
			if (!props.branch.isMain && isLinkedWorktree && props.onMergeAndArchive) {
				branchOps.push({ label: "Merge & Archive", action: props.onMergeAndArchive });
			}
			if (!props.branch.isMain && isLinkedWorktree && props.canRemove) {
				branchOps.push({
					label: props.isRemoving ? "Removing…" : "Delete Worktree",
					action: props.onRemove,
					disabled: props.isRemoving,
				});
			}
			if (branchOps.length > 0) {
				git.push({ label: "Branch", action: () => {}, children: branchOps });
			}
		}

		// Group 3 — PR / workflow actions (plugin + built-in smart prompts).
		const workflow: ContextMenuItem[] = hasBranch
			? [handToSubmenu({ path: props.branch.worktreePath ?? props.repoPath, branch: props.branch.branchName })]
			: [];
		const branchActions = isShell ? [] : contextMenuActionsStore.getContextActions("branch");
		if (branchActions.length > 0) {
			const ctx = { target: "branch" as const, repoPath: props.repoPath, branchName: props.branch.branchName };
			for (const a of branchActions) {
				workflow.push({ label: a.label, action: () => a.action(ctx), disabled: a.disabled?.(ctx) });
			}
		}

		// Group 4 — metadata (least frequent).
		const meta: ContextMenuItem[] = [];
		if (hasBranch) {
			meta.push({ label: "Set Label", action: () => props.onSetLabel?.(branchLabel()) });
			if (branchLabel()) {
				meta.push({
					label: "Clear Label",
					action: () => repoSettingsStore.setLabel(props.repoPath, props.branch.branchName, null),
				});
			}
		}

		// Flatten, inserting a separator before each non-empty group after the first.
		const out: ContextMenuItem[] = [];
		for (const group of [quick, git, workflow, meta]) {
			if (group.length === 0) continue;
			if (out.length > 0) group[0] = { ...group[0], separator: true };
			out.push(...group);
		}
		return out;
	};

	const branchIcon = () => (
		<BranchIcon
			isMainBranch={props.branch.isMain}
			isMainWorktree={props.branch.worktreePath === props.repoPath}
			isShell={props.branch.isShell}
			hasError={hasError()}
			hasQuestion={hasQuestion()}
			hasBusy={hasBusy()}
			hasBackground={hasBackground()}
			hasUnseen={hasUnseen()}
			branchHasTerminals={props.branch.terminals.length > 0}
			isMerged={props.branch.isMerged}
		/>
	);

	const isPendingOp = () => props.branch.isRemoving;
	const pendingLabel = () => "Removing…";
	// Touch and pen: a long press on the row opens the row menu (Add Terminal, the
	// agents, Branch › Delete Worktree). Movement beyond the slop is a scroll and
	// cancels it; a short tap still selects the row.
	const PRESS_SLOP_PX = 10;
	let press: { id: number; x: number; y: number; timer: ReturnType<typeof setTimeout> } | undefined;
	let pressOpened = false;
	let swallowPressClick = false;
	const [touchRow, setTouchRow] = createSignal(false);
	const cancelPress = () => {
		if (press) clearTimeout(press.timer);
		press = undefined;
	};
	const openPressMenu = () => {
		const at = press;
		cancelPress();
		if (!at) return;
		pressOpened = true;
		swallowPressClick = true;
		void handTo.load(props.branch.worktreePath ?? props.repoPath);
		ctxMenu.openAt(at.x, at.y);
	};
	onCleanup(cancelPress);
	const startPress = (e: PointerEvent) => {
		cancelPress();
		pressOpened = false;
		swallowPressClick = false;
		setTouchRow(e.pointerType === "touch");
		if (e.pointerType !== "touch" && e.pointerType !== "pen") return;
		if (e.button !== 0 || (e.target as Element).closest("button, [role='button']")) return;
		press = {
			id: e.pointerId,
			x: e.clientX,
			y: e.clientY,
			timer: setTimeout(openPressMenu, AGENT_LAUNCH_LONG_PRESS_MS),
		};
	};
	const movePress = (e: PointerEvent) => {
		if (!press || press.id !== e.pointerId) return;
		if (Math.hypot(e.clientX - press.x, e.clientY - press.y) > PRESS_SLOP_PX) cancelPress();
	};
	const endPress = (e: PointerEvent) => {
		cancelPress();
		if (pressOpened && (e.pointerType === "touch" || e.pointerType === "pen")) swallowReleaseMouseDown();
	};
	const onRowContextMenu = (e: MouseEvent) => {
		// A touch long press may also fire the native contextmenu: before the timer
		// it opens the menu at the press point; after it, the open menu stays as is.
		if (press) {
			e.preventDefault();
			openPressMenu();
		} else if (pressOpened && ctxMenu.visible()) {
			e.preventDefault();
		} else {
			void handTo.load(props.branch.worktreePath ?? props.repoPath);
			ctxMenu.open(e);
		}
	};
	const renderActions = () => (
		<div
			class={cx(s.branchActions, rich() && facts().state === "merged" && s.branchActionsMerged)}
			style={{ display: props.shortcutIndex !== undefined ? "none" : undefined }}
		>
			<Show when={rich() && facts().state === "merged"}>
				<MergedPill />
			</Show>
			<div class={s.branchActionControls}>
				<Button
					size="compact"
					variant="ghost"
					class={s.branchMoreBtn}
					onClick={(e) => {
						e.stopPropagation();
						void handTo.load(props.branch.worktreePath ?? props.repoPath);
						const rect = e.currentTarget.getBoundingClientRect();
						ctxMenu.openAt(rect.right - 160, rect.bottom + 4);
					}}
					aria-label={t("sidebar.branchOptions", "Branch options")}
					data-tooltip={t("sidebar.branchOptions", "Branch options")}
					data-tooltip-pos="bottom"
					data-tooltip-align="right"
				>
					⋯
				</Button>
				<Button
					size="compact"
					variant="primary"
					class={s.branchAddBtn}
					onClick={(e) => {
						e.stopPropagation();
						if (agentLaunchMenu.consumeClick()) return;
						props.onAddTerminal();
					}}
					{...agentLaunchMenu.buttonHandlers}
					aria-label={t("sidebar.addTerminal", "Add terminal")}
					data-tooltip={t("sidebar.addTerminal", "Add terminal")}
					data-tooltip-pos="bottom"
					data-tooltip-align="right"
				>
					+
				</Button>
				{/* Only linked worktrees can be removed — never the main checkout, whose
					    worktreePath IS the repo root. `isMain` is name-based (main/master/
					    develop) so it misses a main checkout sitting on a differently-named
					    branch; the worktreePath !== repoPath test is the reliable signal and
					    mirrors the context-menu `isLinkedWorktree` predicate. */}
				<Show when={canRemoveWorktree()}>
					<Button
						size="compact"
						variant="danger"
						class={cx(s.branchRemoveBtn, facts().state === "merged" && s.branchCleanBtn)}
						data-testid={facts().state === "merged" ? "merged-clean" : undefined}
						disabled={props.isRemoving}
						onClick={(e) => {
							e.stopPropagation();
							props.onRemove();
						}}
						aria-label={
							props.isRemoving
								? t("sidebar.removingWorktree", "Removing…")
								: facts().state === "merged"
									? t("sidebar.clean", "Clean")
									: t("sidebar.removeWorktree", "Remove worktree")
						}
						data-tooltip={
							props.isRemoving
								? t("sidebar.removingWorktree", "Removing…")
								: facts().state === "merged"
									? t("sidebar.clean", "Clean")
									: t("sidebar.removeWorktree", "Remove worktree")
						}
						data-tooltip-pos="bottom"
						data-tooltip-align="right"
					>
						{props.isRemoving ? "…" : facts().state === "merged" ? t("sidebar.clean", "Clean") : "×"}
					</Button>
				</Show>
			</div>
		</div>
	);

	return (
		<Show
			when={!isPendingOp()}
			fallback={
				<div
					class={cx(s.branchItem, s.branchPreparing)}
					aria-busy="true"
					aria-label={`${pendingLabel()} ${props.branch.branchName}`}
				>
					<BranchIcon
						isMainBranch={false}
						isMainWorktree={false}
						isShell={false}
						hasError={false}
						hasQuestion={false}
						hasBusy={true}
						hasUnseen={false}
						branchHasTerminals={true}
					/>
					<div class={s.branchContent}>
						<span class={s.branchName} style={{ opacity: "0.5" }}>
							{props.branch.branchName}
						</span>
						<span class={b.subLabel}>{pendingLabel()}</span>
					</div>
				</div>
			}
		>
			<div
				class={s.branchRow}
				data-touch={touchRow() ? "true" : undefined}
				onPointerDown={startPress}
				onPointerMove={movePress}
				onPointerUp={endPress}
				onPointerCancel={cancelPress}
				on:click={{
					capture: true,
					handleEvent: (e) => {
						// The release of a long press must not also select the row.
						if (!swallowPressClick) return;
						swallowPressClick = false;
						e.stopPropagation();
						e.preventDefault();
					},
				}}
			>
				<div
					class={cx(s.branchItem, props.isActive && s.active)}
					data-sidebar-branch={props.branch.branchName}
					data-testid={mergedSummary() ? "merged-worktree-summary" : undefined}
					onClick={() => props.onSelect()}
					onContextMenu={onRowContextMenu}
				>
					{/* Compact lays these out inline (display: contents); rich makes them the
					    name line, which keeps the whole name and wraps it only when it is
					    longer than the row. */}
					<div class={cx(s.branchIdentity, mergedSummary() && s.branchIdentityMerged)}>
						{/* With agents, the branch icon itself is the disclosure: no separate chevron. */}
						<Show when={getBranchTabsAvailable(props.branch)} fallback={branchIcon()}>
							<Button
								size="compact"
								variant="ghost"
								type="button"
								class={cx(s.branchIconToggle, !props.branch.tabsCollapsed && s.expanded)}
								aria-expanded={!props.branch.tabsCollapsed}
								aria-label={`${t("sidebar.toggleAgents", "Show or hide agents")} (${props.branch.terminals.length})`}
								data-tooltip={t("sidebar.toggleAgents", "Show or hide agents")}
								data-tooltip-pos="bottom"
								onClick={toggleAgents}
								onKeyDown={onClickKeyDown(toggleAgents)}
							>
								{branchIcon()}
								<Show when={props.branch.tabsCollapsed}>
									<span class={s.branchAgentCount} aria-hidden="true">
										{props.branch.terminals.length}
									</span>
								</Show>
							</Button>
						</Show>
						<div class={s.branchContent}>
							<span
								class={s.branchName}
								onDblClick={handleDoubleClick}
								data-tooltip={nameTooltip()}
								data-tooltip-pos="bottom"
							>
								<Show when={branchLabel()} fallback={<BranchNameText name={props.branch.branchName} wrap={rich()} />}>
									{branchLabel()}
								</Show>
							</span>
							{/* When a custom label replaces the main line, retain the branch
						    underneath it so Git-facing identity remains visible. */}
							<Show when={branchLabel() && !mergedSummary()}>
								<span class={b.subLabel} data-tooltip={rowTitle()} data-tooltip-pos="bottom">
									<BranchNameText name={props.branch.branchName} wrap={rich()} />
								</span>
							</Show>
						</div>
						<Show when={rich() && !props.branch.isShell && !mergedSummary()}>
							<Show when={!props.branch.isMain && lifecycle()?.commitStatus === "unmerged"}>
								<UnmergedMarker />
							</Show>
							<Show when={facts().commitAge}>
								{(age) => (
									<span
										class={cx(s.richChip, s.branchAge)}
										data-tooltip={t("sidebar.lastCommit", "Last commit")}
										data-tooltip-pos="bottom"
									>
										{age()}
									</span>
								)}
							</Show>
						</Show>
					</div>
					<Show when={rich()}>
						<HandReceiptChip path={props.branch.worktreePath ?? props.repoPath} branch={props.branch.branchName} />
					</Show>
					<Show when={!rich()}>
						<BranchItemBadge repoPath={props.repoPath} branch={props.branch.branchName} />
						<HandReceiptChip path={props.branch.worktreePath ?? props.repoPath} branch={props.branch.branchName} />
					</Show>
					{/* The badge answers one question — what would removing this workspace
				    lose? A main checkout is never removed here, so it gets no badge at
				    all: "Dirty" on every main row was noise about a risk that does not
				    exist. */}
					<Show when={!rich() && !isMainCheckout() && props.branch.lifecycleStatus}>
						{(status) => {
							const lostFiles = () => status().dirtyFiles ?? 0;
							const label = () => {
								if (status().commitStatus === "unknown") return unknownLifecycleLabel(status());
								if (status().commitStatus === "unrelated_history") {
									const otherChip = props.branch.additions + props.branch.deletions > 0 || !!pr();
									const verdict = t("sidebar.unrelatedHistory", "Unrelated history");
									return lostFiles() > 0 && !otherChip ? `${lostFiles()} dirty · ${verdict}` : verdict;
								}
								// Uncommitted files outrank the commit verdict, which reads commits
								// only: "Merged" over them claims nothing would be lost while removal
								// discards every one. The count earns a chip only when the stats chip
								// is absent — with both, one row carried the same warning twice — and
								// otherwise rides that chip's tooltip.
								if (lostFiles() > 0) {
									// One chip per row. Where the stats chip or the PR badge already
									// holds it, the count rides their tooltip instead of stacking a
									// second chip next to them.
									const otherChip = props.branch.additions + props.branch.deletions > 0 || !!pr();
									return otherChip ? null : `${lostFiles()} dirty`;
								}
								if (status().commitStatus === "merged") return "Merged";
								return null;
							};
							// Only the dirty count points at a diff; commit verdicts have none to show.
							const opensChanges = () =>
								!!props.onShowChanges && status().commitStatus !== "unknown" && lostFiles() > 0;
							const tooltip = () =>
								status().commitStatus === "merged" && lostFiles() === 0 ? mergedTip() : lifecycleTooltip(status());
							return (
								<Show when={label()}>
									<span
										class={`${s.lifecycleBadge} ${
											status().removalSafety !== "safe" ? s.lifecycleRisk : s.lifecycleMerged
										}`}
										data-tooltip={tooltip()}
										data-tooltip-pos="bottom"
										data-tooltip-align="right"
										tabIndex={0}
										role={opensChanges() ? "button" : undefined}
										onClick={opensChanges() ? showChanges : undefined}
										onKeyDown={opensChanges() ? onClickKeyDown(showChanges) : undefined}
										style={opensChanges() ? { cursor: "pointer" } : undefined}
									>
										{label()}
									</span>
								</Show>
							);
						}}
					</Show>
					<Show when={!rich() && (props.branch.lifecycleStatus?.commitStatus === "unmerged" || pr() || hasDiff())}>
						<div class={s.branchBadgeStack}>
							<Show when={!rich() && props.branch.lifecycleStatus?.commitStatus === "unmerged"}>
								<UnmergedMarker />
							</Show>
							{prBadge()}
							<StatsBadge
								additions={props.branch.additions}
								deletions={props.branch.deletions}
								dirtyFiles={props.branch.lifecycleStatus?.dirtyFiles ?? undefined}
								onClick={props.onShowChanges ? showChanges : undefined}
							/>
						</div>
					</Show>
					<span
						class={s.branchShortcut}
						style={{ display: props.shortcutIndex !== undefined ? undefined : "none" }}
						data-hint={shortcutHint() ? "" : undefined}
					>
						{shortcutHint()}
					</span>
					<Show when={mergedSummary()}>{dirtyBadge()}</Show>
					{renderActions()}

					{/* Rich facts sit right of the name and drop to their own right-aligned
					    line when both do not fit; the PR line spans the row below. */}
					<Show when={rich() && !props.branch.isShell && !mergedSummary()}>
						<span class={s.branchRichMeta}>
							<Show when={facts().sync}>
								{(sync) => (
									<span
										class={s.richChip}
										data-tooltip={t("sidebar.aheadBehind", "Ahead / behind upstream")}
										data-tooltip-pos="bottom"
									>
										{sync()}
									</span>
								)}
							</Show>
							<StatsBadge
								additions={props.branch.additions}
								deletions={props.branch.deletions}
								dirtyFiles={props.branch.lifecycleStatus?.dirtyFiles ?? undefined}
								onClick={props.onShowChanges ? showChanges : undefined}
							/>
							{dirtyBadge()}
							<Show when={facts().state}>
								{(state) => (
									<Show when={state() !== "merged"}>
										<span
											class={cx(s.richPill, s.richPillState)}
											data-tooltip={state() === "stale" ? staleTooltip() : mergedTip()}
											data-tooltip-pos="bottom"
										>
											{state() === "unknown"
												? unknownLifecycleLabel(lifecycle())
												: state() === "unrelated_history"
													? t("sidebar.unrelatedHistory", "Unrelated history")
													: t("sidebar.stale", "Stale")}
										</span>
									</Show>
								)}
							</Show>
							<BranchItemBadge repoPath={props.repoPath} branch={props.branch.branchName} />
							{prBadge()}
						</span>
						<Show when={pr()}>
							{(p) => (
								<span class={s.branchRichLine} data-tooltip={p().title} data-tooltip-pos="bottom">
									<Show when={prStateLabel(p())}>{(label) => <span class={s.branchRichPrState}>{label()} </span>}</Show>
									{p().title}
								</span>
							)}
						</Show>
					</Show>
					<Show when={keptCheckoutsStore.isKept(props.repoPath, props.branch.branchName)}>
						<Button
							size="compact"
							variant="ghost"
							class={s.mergedCleanup}
							data-testid="reset-keep"
							aria-label={t("sidebar.resetKeep", "Reset Keep")}
							data-tooltip={t("sidebar.resetKeep", "Reset Keep")}
							data-tooltip-pos="bottom"
							onClick={(e) => {
								e.stopPropagation();
								keptCheckoutsStore.reset(props.repoPath, props.branch.branchName);
							}}
						>
							<Show
								when={rich()}
								fallback={
									<svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="currentColor">
										<path d="M12 4a8 8 0 1 1-7.75 10h2.1A6 6 0 1 0 7.1 8H10v2H4V4h2v2.3A7.97 7.97 0 0 1 12 4Z" />
									</svg>
								}
							>
								{t("sidebar.resetKeep", "Reset Keep")}
							</Show>
						</Button>
					</Show>
				</div>
				<ContextMenu
					items={contextMenuItems()}
					x={ctxMenu.position().x}
					y={ctxMenu.position().y}
					visible={ctxMenu.visible()}
					onClose={ctxMenu.close}
				/>
				<ContextMenu
					items={agentLaunchMenu.items()}
					x={agentLaunchMenu.position().x}
					y={agentLaunchMenu.position().y}
					visible={agentLaunchMenu.visible()}
					onClose={agentLaunchMenu.close}
				/>
			</div>
		</Show>
	);
};

export { PrStateBadge } from "./PrStateBadge";
export { canMergePr } from "./prMergeEligibility";

import { githubPanelOpeners } from "../../stores/githubPanelOpeners";
import { GitHubPanel } from "./GitHubPanel";

/** Repository section component */
export const RepoSection: Component<{
	repo: RepositoryState;
	idleSummary?: boolean;
	nameColor?: string;
	isDragging?: boolean;
	dragOverClass?: string;
	isCreatingWorktree?: boolean;
	removingBranches?: Set<string>;
	quickSwitcherActive?: boolean;
	branchShortcutStart: number;
	onBranchSelect: (branchName: string) => void;
	onAddTerminal: (branchName: string) => void;
	onRemoveBranch: (branchName: string) => void;
	onRenameBranch: (branchName: string) => void;
	onCreateBranch?: (fromBranch: string) => void;
	onShowPrDetail: (branchName: string) => void;
	onShowChanges?: () => void;
	buildAgentMenuItems?: (branchName: string) => ContextMenuItem[];
	onAddWorktree: () => void;
	onCreateWorktreeFromBranch?: (branchName: string) => void;
	onMergeAndArchive?: (branchName: string) => void;
	onSettings: () => void;
	onOpenRemoteMachines?: () => void;
	onRemove: () => void;
	onToggle: () => void;
	onToggleCollapsed: () => void;
	onCheckoutRemoteBranch?: (branchName: string) => void;
	onAutofixIssue?: (issueNumber: number, prompt: string) => void;
	onConflictAssist?: (prNumber: number) => void;
	onPushBranch?: (worktreePath: string) => void;
	onSwitchBranch: (branchName: string) => void;
	switchBranchList: () => string[];
	currentBranch: () => string;
	onMouseDrag: (e: PointerEvent) => void;
}> = (props) => {
	const [idleOpen, setIdleOpen] = createSignal(false);
	const expanded = () => (props.idleSummary ? idleOpen() : props.repo.expanded);
	const needsYouCount = () => agentsSection.needsYouCountForRepo(props.repo.path);
	const toggleExpanded = () => (props.idleSummary ? setIdleOpen((value) => !value) : props.onToggle());
	const workingCount = createMemo(() => {
		const ids = new Set(Object.values(props.repo.workspaces).flatMap((workspace) => workspace.terminals));
		return [...ids].filter((id) => {
			const term = terminalsStore.get(id);
			return term?.agentType && isWorkingActivity(terminalActivityOf(id));
		}).length;
	});

	const repoMenu = createContextMenu();
	const canRemoveSafe = () => isTauri() && !props.repo.connectionId && props.repo.isGitRepo !== false;
	const [safePreview, setSafePreview] = createSignal<SafeWorktreesReport>();
	const [safeConfirmation, setSafeConfirmation] = createSignal<SafeWorktreesReport>();
	let previewGeneration = 0;
	const openRepoMenu = (event: MouseEvent) => {
		repoMenu.open(event);
		if (!canRemoveSafe()) return;
		setSafePreview(undefined);
		const generation = ++previewGeneration;
		void invoke<SafeWorktreesReport>("safe_worktrees", { repoPath: props.repo.path }, props.repo.connectionId)
			.then((preview) => {
				if (generation === previewGeneration) setSafePreview(preview);
			})
			.catch((error: unknown) => appLogger.warn("git", "Could not inspect safe worktrees", error));
	};
	const [labelDialogBranch, setLabelDialogBranch] = createSignal<{ name: string; current: string | undefined } | null>(
		null,
	);
	const [groupPromptVisible, setGroupPromptVisible] = createSignal(false);
	const [remoteOnlyPopoverVisible, setRemoteOnlyPopoverVisible] = createSignal(false);
	const [remoteCleanupActive, setRemoteCleanupActive] = createSignal(false);
	const [githubBaseUrl, setGithubBaseUrl] = createSignal<string | null>(null);

	// Fetch GitHub URL for "Open in GitHub" context menu actions
	if (props.repo.isGitRepo !== false) {
		invoke<string | null>("get_remote_url", { path: props.repo.path })
			.then((url) => {
				if (url) setGithubBaseUrl(remoteUrlToGitHub(url));
			})
			.catch(() => {});
	}

	const branches = createMemo(() => Object.values(props.repo.workspaces));
	const density = useSidebarDensity();
	const now = createMinuteClock(() => density() === "rich");
	// Header facts for the rich layout. "Synced" is the last GitHub/remote poll:
	// the stores keep no timestamp for a plain `git fetch`.
	const richRepoFacts = createMemo(() =>
		repoFacts(
			{
				currentBranch: props.repo.activeWorkspaceId
					? (props.repo.workspaces[props.repo.activeWorkspaceId]?.branchName ?? null)
					: null,
				openPrs: githubStore.getAllOpenPrs(props.repo.path).length,
				worktrees: countWorktrees(props.repo.path, [
					...branches().map((w) => w.worktreePath),
					...(props.repo.detachedWorktrees ?? []).map((w) => w.path),
				]),
				polledAt: githubStore.getLastPolled(props.repo.path),
			},
			now(),
		),
	);
	// Pre-compute PR statuses once per poll cycle; avoids calling getPrStatus inside sort comparator
	const prStatuses = createMemo(() => {
		const map = new Map<string, ReturnType<typeof githubStore.getPrStatus>>();
		for (const b of branches()) {
			map.set(b.branchName, githubStore.getPrStatus(props.repo.path, b.branchName));
		}
		return map;
	});
	const sortedBranches = createMemo(() =>
		// Freeze-investigation: this re-sort + the <For> reconcile below is the
		// leading suspect for the git.refreshBatch flush cost — setWorkspace creates a
		// new branch object ref on every repo-changed, waking this memo even when
		// nothing structural changed. timeSync is dormant unless perfDebug is on.
		timeSync(`sidebar.sortedBranches:${props.repo.path}`, () => {
			const statuses = prStatuses();
			return branches().toSorted((a, b) =>
				compareBranches(a, b, statuses.get(a.branchName), statuses.get(b.branchName)),
			);
		}),
	);
	const canRemoveAny = createMemo(() => sortedBranches().length > 1);
	// H view: keep only branches with a live harness, and on them only the live
	// harness rows. Applied after the sort so order stays the unfiltered order.
	const harnessOnly = () => uiStore.state.repoFilterHarnessOnly;
	const shownBranches = createMemo(() =>
		harnessOnly() ? sortedBranches().filter((b) => hasLiveHarness(b.terminals)) : sortedBranches(),
	);
	// R and C fold the branches with nothing to say into a Quiet section, closed by
	// default; H already shows only live branches and has none.
	const [quietOpen, setQuietOpen] = createSignal(false);
	// Compact keeps no minute clock running, so it reads the time once per render.
	const quietClock = () => (density() === "rich" ? now() : Date.now());
	const isQuiet = (branch: WorkspaceState) =>
		isQuietBranch({
			isMainCheckout: isMainCheckoutOf(branch, props.repo.path),
			isSelected: props.repo.activeWorkspaceId === branch.workspaceId,
			isShell: branch.isShell,
			sessions: branch.terminals.length + (branch.savedTerminals?.length ?? 0),
			additions: branch.additions,
			deletions: branch.deletions,
			dirtyFiles: branch.lifecycleStatus?.dirtyFiles,
			hasPr: !!activePrStatus(props.repo.path, branch.branchName),
			lifecycleChip: branchFacts(
				{
					lastCommitTs: branch.lastCommitTs,
					additions: branch.additions,
					deletions: branch.deletions,
					dirtyFiles: branch.lifecycleStatus?.dirtyFiles,
					isMerged: branch.isMerged,
					commitStatus: branch.lifecycleStatus?.commitStatus,
					isMain: isMainCheckoutOf(branch, props.repo.path),
				},
				quietClock(),
			).state,
			kept: keptCheckoutsStore.isKept(props.repo.path, branch.branchName),
		});
	const quietBranches = createMemo(() => (harnessOnly() ? [] : shownBranches().filter(isQuiet)));
	const loudBranches = createMemo(() => {
		const quiet = new Set(quietBranches());
		return shownBranches().filter((branch) => !quiet.has(branch));
	});
	const quietSummary = () => {
		const count = quietBranches().length;
		const oldest = Math.min(...quietBranches().map((branch) => branch.lastCommitTs || Number.POSITIVE_INFINITY));
		const branchesText = t(
			count === 1 ? "sidebar.branchOne" : "sidebar.branchCount",
			count === 1 ? "{count} branch" : "{count} branches",
			{
				count: String(count),
			},
		);
		return Number.isFinite(oldest)
			? `${branchesText} · ${t("sidebar.oldest", "oldest")} ${compactActivityAge(oldest, quietClock())}`
			: branchesText;
	};
	// Shortcut numbers keep the sorted order, so a folded branch keeps its number.
	const shortcutOffset = (branch: WorkspaceState) => shownBranches().indexOf(branch);
	const shownTerminalIds = (branch: WorkspaceState) =>
		harnessOnly() ? branch.terminals.filter(isLiveHarness) : branch.terminals;

	const renderBranch = (branch: WorkspaceState) => (
		<div class={cx(s.branchGroup, !branch.tabsCollapsed && getBranchTabsAvailable(branch) && s.branchGroupExpanded)}>
			<BranchItem
				branch={branch}
				repoPath={props.repo.path}
				isActive={
					repositoriesStore.state.activeRepoPath === props.repo.path &&
					props.repo.activeWorkspaceId === branch.workspaceId
				}
				canRemove={canRemoveAny()}
				shortcutIndex={props.quickSwitcherActive ? props.branchShortcutStart + shortcutOffset(branch) : undefined}
				// Selecting, adding a terminal to, or removing a row all address
				// the WORKSPACE — the row is what the user clicked, and two rows
				// may share a branch. Everything below that names a git ref
				// (rename, create-from, switch, PR) still passes `branchName`.
				agentMenuItems={props.buildAgentMenuItems ? () => props.buildAgentMenuItems!(branch.workspaceId) : undefined}
				onSelect={() => props.onBranchSelect(branch.workspaceId)}
				onAddTerminal={() => props.onAddTerminal(branch.workspaceId)}
				isRemoving={props.removingBranches?.has(`${props.repo.path}::${branch.workspaceId}`)}
				onRemove={() => props.onRemoveBranch(branch.workspaceId)}
				onRename={() => props.onRenameBranch(branch.branchName)}
				onCreateBranch={props.onCreateBranch ? () => props.onCreateBranch!(branch.branchName) : undefined}
				onSetLabel={(current) => setLabelDialogBranch({ name: branch.branchName, current })}
				onShowPrDetail={() => props.onShowPrDetail(branch.branchName)}
				onShowChanges={props.onShowChanges}
				onCreateWorktreeFromBranch={
					props.onCreateWorktreeFromBranch ? () => props.onCreateWorktreeFromBranch!(branch.branchName) : undefined
				}
				onMergeAndArchive={props.onMergeAndArchive ? () => props.onMergeAndArchive!(branch.workspaceId) : undefined}
				onSwitchBranch={branch.worktreePath === props.repo.path ? (name) => props.onSwitchBranch(name) : undefined}
				switchBranchList={branch.worktreePath === props.repo.path ? props.switchBranchList : undefined}
				currentBranch={branch.worktreePath === props.repo.path ? props.currentBranch : undefined}
				githubBaseUrl={githubBaseUrl()}
			/>
			<Show when={!branch.tabsCollapsed && getBranchTabsAvailable(branch)}>
				<BranchTabList terminalIds={shownTerminalIds(branch)} repoPath={props.repo.path} />
			</Show>
		</div>
	);

	const localBranchNames = createMemo(() => new Set(Object.keys(props.repo.workspaces)));
	const remoteOnlyPrs = createMemo(() => githubStore.getRemoteOnlyPrs(props.repo.path, localBranchNames()));
	const allOpenPrs = createMemo(() => githubStore.getAllOpenPrs(props.repo.path));
	const repoIssues = createMemo(() => githubStore.getRepoIssues(props.repo.path));
	const viewerLogin = () => githubStore.state.viewerLogin;
	const myPrsCount = createMemo(() => {
		const login = viewerLogin();
		if (!login) return 0;
		return allOpenPrs().filter((pr) => pr.author === login).length;
	});
	const otherCount = createMemo(() => {
		const login = viewerLogin();
		const otherPrs = login ? remoteOnlyPrs().filter((pr) => pr.author !== login).length : remoteOnlyPrs().length;
		return otherPrs + repoIssues().length;
	});
	const ghBadgeCount = createMemo(() => myPrsCount() + otherCount());

	// A PR opened from outside the tree (Agents section) shows expanded in this repo's panel.
	const [ghFocus, setGhFocus] = createSignal<{ branch: string } | null>(null);
	onCleanup(
		githubPanelOpeners.register(props.repo.path, (branch) => {
			const login = viewerLogin();
			const listed =
				remoteOnlyPrs().some((pr) => pr.branch === branch) ||
				(!!login && allOpenPrs().some((pr) => pr.branch === branch && pr.author === login));
			if (!listed) return false;
			setGhFocus({ branch });
			setRemoteOnlyPopoverVisible(true);
			return true;
		}),
	);

	/**
	 * The badge on a remote repo reports its machine's live state, not just the
	 * fact that it is remote. An unreachable machine makes every operation on
	 * this repo fail, and that cause has to be visible where the repo is — not
	 * only in Settings, which is where it used to be the only place to find it.
	 */
	const remoteConnState = createMemo(() =>
		props.repo.connectionId ? remoteConnectionsStore.getConnectionState(props.repo.connectionId) : undefined,
	);
	const remoteBadgeLabel = createMemo(() => {
		const status = remoteConnState()?.status;
		if (status === "connected") return "remote";
		if (status === "connecting") return "connecting…";
		return "offline";
	});
	const remoteBadgeStatusClass = createMemo(() => {
		const status = remoteConnState()?.status;
		if (status === "connected") return undefined;
		if (status === "connecting") return s.remoteBadgeConnecting;
		return s.remoteBadgeError;
	});
	const remoteBadgeTitle = createMemo(() => {
		const state = remoteConnState();
		if (!state) return "This repository lives on a remote machine.";
		if (state.status === "connected") return `On ${state.connection.name}.`;
		const reason =
			state.status === "unauthenticated"
				? "rejected these credentials"
				: state.status === "connecting"
					? "is still connecting"
					: state.status === "error"
						? "is not answering"
						: "is not connected";
		return `${state.connection.name} ${reason}. Reconnect in Settings → Remote Machines.`;
	});

	const repoMenuItems = (): ContextMenuItem[] => {
		const items: ContextMenuItem[] = [{ label: "Repo Settings", action: () => props.onSettings() }];

		if (props.repo.isGitRepo !== false) {
			items.push({ label: "Create Worktree", action: () => props.onAddWorktree() });
		}
		if (canRemoveSafe()) {
			const preview = safePreview();
			items.push({
				label: `Remove merged worktrees… (${preview?.candidates.length ?? 0})`,
				disabled: !preview?.candidates.length,
				action: () => setSafeConfirmation(preview),
			});
		}

		// "Move to Group" submenu — always available (includes "New Group...")
		const layout = repositoriesStore.getGroupedLayout();
		const currentGroup = repositoriesStore.getGroupForRepo(props.repo.path);
		const children: ContextMenuItem[] = layout.groups
			.filter((entry) => entry.group.id !== currentGroup?.id)
			.map((entry) => ({
				label: entry.group.name,
				action: () => repositoriesStore.addRepoToGroup(props.repo.path, entry.group.id),
			}));
		if (currentGroup) {
			children.push({
				label: "Ungrouped",
				action: () => repositoriesStore.removeRepoFromGroup(props.repo.path),
			});
		}
		children.push({
			separator: children.length > 0,
			label: "New Group\u2026",
			action: () => setGroupPromptVisible(true),
		});
		items.push({ label: "Move to Group", action: () => {}, children });

		// GitHub link
		const ghUrl = githubBaseUrl();
		if (ghUrl) {
			items.push({ label: "Open in GitHub", action: () => handleOpenUrl(ghUrl), separator: true });
		}
		items.push({
			label: "Park Repository",
			action: () => repositoriesStore.setPark(props.repo.path, true),
			separator: !ghUrl,
		});
		items.push({ label: "Remove Repository", action: () => props.onRemove() });
		// Plugin-registered repo actions
		const repoActions = contextMenuActionsStore.getContextActions("repo");
		if (repoActions.length > 0) {
			const ctx = { target: "repo" as const, repoPath: props.repo.path };
			for (const a of repoActions) {
				items.push({
					label: a.label,
					action: () => a.action(ctx),
					disabled: a.disabled?.(ctx),
					separator: repoActions.indexOf(a) === 0,
				});
			}
		}
		return items;
	};

	const handleMenuToggle = (e: MouseEvent) => {
		e.stopPropagation();
		if (repoMenu.visible()) {
			repoMenu.close();
		} else {
			// Position below the button
			const btn = e.currentTarget as HTMLElement;
			const rect = btn.getBoundingClientRect();
			openRepoMenu({ preventDefault: () => {}, clientX: rect.right - 160, clientY: rect.bottom + 4 } as MouseEvent);
		}
	};

	return (
		<div
			class={cx(
				s.repoSection,
				props.repo.collapsed && s.collapsed,
				props.isDragging && s.dragging,
				props.dragOverClass,
			)}
			data-sidebar-repo={props.repo.path}
			onPointerDown={(e) => props.onMouseDrag(e)}
		>
			{/* Repo header */}
			<div
				class={s.repoHeader}
				role="button"
				tabIndex={0}
				onClick={toggleExpanded}
				onKeyDown={onClickKeyDown(toggleExpanded)}
				onContextMenu={openRepoMenu}
			>
				<Show when={props.repo.collapsed}>
					<span
						class={cx(s.repoInitials, needsYouCount() > 0 && s.repoInitialsNeedsYou)}
						onClick={(e) => {
							e.stopPropagation();
							props.onToggleCollapsed();
						}}
						data-tooltip={t("sidebar.clickToExpand", "Click to expand")}
						data-tooltip-pos="bottom"
					>
						{props.repo.initials}
					</span>
				</Show>
				<Show when={!props.repo.collapsed}>
					<span class={s.repoName} style={props.nameColor ? { color: props.nameColor } : undefined}>
						{props.repo.displayName}
					</span>
					<Show when={!expanded() && needsYouCount() > 0}>
						<span class={cx(s.richChip, s.repoChip, s.needsYouChip)} data-testid="repo-needs-you-count">
							{t("needsYou.title", "{count} need you", { count: String(needsYouCount()) })}
						</span>
					</Show>
					<Show when={props.repo.detachedWorktrees?.length}>
						<span class={cx(s.richChip, s.repoChip)} data-testid="detached-worktree-count">
							{props.repo.detachedWorktrees?.length} {t("sidebar.detached", "detached")}
						</span>
					</Show>
					<Show when={props.repo.worktreeDiagnostics?.length}>
						<span class={cx(s.richChip, s.repoChip)} data-testid="worktree-diagnostic-count">
							{props.repo.worktreeDiagnostics?.length} {t("sidebar.worktreeDiagnostics", "diagnostics")}
						</span>
					</Show>
					<Show when={props.repo.connectionId}>
						<span
							class={cx(s.remoteBadge, remoteBadgeStatusClass())}
							data-tooltip={remoteBadgeTitle()}
							data-tooltip-pos="bottom"
							onClick={(e) => {
								// Touch has no tooltip, so the badge itself is the way to the fix.
								if (!window.matchMedia?.("(hover: none)").matches) return;
								e.stopPropagation();
								props.onOpenRemoteMachines?.();
							}}
						>
							{remoteBadgeLabel()}
						</span>
					</Show>
					<Show when={density() === "rich" && workingCount() > 0}>
						<span class={cx(s.richChip, s.repoChip)} data-testid="working-agent-count">
							{t("sidebar.workingCount", "{count} working", { count: String(workingCount()) })}
						</span>
					</Show>

					<div class={cx(s.repoActions, ghBadgeCount() > 0 && s.repoActionsWithBadge)}>
						<Button
							size="compact"
							variant="ghost"
							class={s.repoActionBtn}
							onClick={handleMenuToggle}
							aria-label={t("sidebar.repoOptions", "Repository options")}
							data-tooltip={t("sidebar.repoOptions", "Repository options")}
							data-tooltip-pos="bottom"
							data-tooltip-align="right"
						>
							⋯
						</Button>
						{/* Non-git repos have no worktrees, so the add button is absent. The
						    fallback keeps its slot occupied — without it the whole trailing
						    cluster (⋯ + chevron) would shift right and stop lining up with
						    the git-repo headers above and below it. */}
						<Show
							when={props.repo.isGitRepo !== false}
							fallback={
								<Button
									size="compact"
									variant="ghost"
									class={cx(s.repoActionBtn, s.addBtn, s.repoActionSlot)}
									disabled
									tabIndex={-1}
									aria-hidden="true"
								>
									+
								</Button>
							}
						>
							<Button
								size="compact"
								variant="ghost"
								class={cx(s.repoActionBtn, s.addBtn)}
								disabled={props.isCreatingWorktree}
								onClick={(e) => {
									e.stopPropagation();
									props.onAddWorktree();
								}}
								aria-label={
									props.isCreatingWorktree
										? t("sidebar.creatingWorktree", "Creating worktree…")
										: t("sidebar.addWorktree", "Add worktree")
								}
								data-tooltip={
									props.isCreatingWorktree
										? t("sidebar.creatingWorktree", "Creating worktree…")
										: t("sidebar.addWorktree", "Add worktree")
								}
								data-tooltip-pos="bottom"
								data-tooltip-align="right"
							>
								{props.isCreatingWorktree ? "…" : "+"}
							</Button>
						</Show>
						{/* Last in the cluster, next to the chevron: the hover-only ⋯ and + keep
						    their boxes while invisible, so a badge ahead of them floated in a gap. */}
						<Show when={ghBadgeCount() > 0}>
							<Button
								size="compact"
								variant="ghost"
								class={cx(s.repoActionBtn, s.ghBadgeBtn)}
								data-gh-panel-trigger
								onClick={(e) => {
									e.stopPropagation();
									setGhFocus(null);
									setRemoteOnlyPopoverVisible((v) => !v);
								}}
								aria-label={t("sidebar.githubPanelTitle", "GitHub: PRs & Issues")}
								data-tooltip={t("sidebar.githubPanelTitle", "GitHub: PRs & Issues")}
								data-tooltip-pos="bottom"
								data-tooltip-align="right"
							>
								<svg width="10" height="10" viewBox="0 0 16 16" fill="currentColor">
									<path
										fill-rule="evenodd"
										d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0-4.42-3.58-8-8-8z"
									/>
								</svg>
								<Show when={myPrsCount() > 0 && otherCount() > 0}>
									{myPrsCount()}
									<span class={s.ghBadgeSep}>◈</span>
									{otherCount()}
								</Show>
								<Show when={myPrsCount() > 0 && otherCount() === 0}>{myPrsCount()}</Show>
								<Show when={myPrsCount() === 0}>{otherCount()}</Show>
							</Button>
						</Show>
					</div>
					<span class={cx(s.repoChevron, expanded() && s.expanded)}>
						<ChevronIcon />
					</span>
				</Show>
			</div>

			<Show
				when={
					density() === "rich" &&
					(!props.idleSummary || idleOpen()) &&
					props.repo.isGitRepo !== false &&
					!props.repo.collapsed &&
					(richRepoFacts().openPrs > 0 || richRepoFacts().worktrees > 0)
				}
			>
				<div class={s.repoRichMeta} data-testid="repo-rich-meta">
					<Show when={richRepoFacts().currentBranch}>
						{(name) => (
							<span class={s.richChip} data-tooltip={name()}>
								⎇ {name()}
							</span>
						)}
					</Show>
					<Show when={richRepoFacts().openPrs > 0}>
						<span class={s.richChip}>
							{richRepoFacts().openPrs}{" "}
							{richRepoFacts().openPrs === 1 ? t("sidebar.openPrOne", "open PR") : t("sidebar.openPrs", "open PRs")}
						</span>
					</Show>
					<Show when={richRepoFacts().worktrees > 0}>
						<span class={s.richChip}>
							{richRepoFacts().worktrees}{" "}
							{richRepoFacts().worktrees === 1
								? t("sidebar.worktreeOne", "worktree")
								: t("sidebar.worktrees", "worktrees")}
						</span>
					</Show>
					<Show when={richRepoFacts().syncedAge}>
						{(age) => (
							<span
								class={s.richChip}
								data-tooltip={t("sidebar.lastPoll", "Last remote poll")}
								data-tooltip-pos="bottom"
							>
								{t("sidebar.synced", "synced")} {age()}
							</span>
						)}
					</Show>
				</div>
			</Show>

			{/* Branches */}
			<Show when={expanded() && !props.repo.collapsed}>
				<div class={s.repoBranches}>
					<For each={loudBranches()}>{(branch) => renderBranch(branch)}</For>
					<Show when={quietBranches().length > 0}>
						<div class={s.quietFold} data-testid="quiet-branches">
							<Button
								size="compact"
								variant="ghost"
								class={s.subagentFold}
								aria-expanded={quietOpen()}
								onClick={() => setQuietOpen((open) => !open)}
							>
								<span class={cx(s.sectionChevron, quietOpen() && s.expanded)}>
									<ChevronIcon />
								</span>
								{t("sidebar.quiet", "Quiet")} · {quietSummary()}
							</Button>
						</div>
						<Show when={quietOpen()}>
							<For each={quietBranches()}>{(branch) => renderBranch(branch)}</For>
						</Show>
					</Show>
					<For each={harnessOnly() ? [] : (props.repo.detachedWorktrees ?? [])}>
						{(checkout) => <DetachedWorktreeRow repoPath={props.repo.path} checkout={checkout} />}
					</For>
					<For each={harnessOnly() ? [] : (props.repo.worktreeDiagnostics ?? [])}>
						{(checkout) => <WorktreeDiagnosticRow repoPath={props.repo.path} diagnostic={checkout} />}
					</For>
					<Show
						when={
							!harnessOnly() &&
							sortedBranches().length === 0 &&
							!props.repo.detachedWorktrees?.length &&
							!props.repo.worktreeDiagnostics?.length
						}
					>
						<div class={s.repoEmpty}>{t("sidebar.noBranches", "No branches loaded")}</div>
					</Show>
				</div>
			</Show>
			<Show when={expanded() && !props.repo.collapsed}>
				<For each={sidebarPluginStore.getPanels().filter((p) => p.items.length > 0)}>
					{(panel) => <SidebarPluginSection panel={panel} />}
				</For>
			</Show>
			<ContextMenu
				items={repoMenuItems()}
				x={repoMenu.position().x}
				y={repoMenu.position().y}
				visible={repoMenu.visible()}
				onClose={repoMenu.close}
			/>
			<Show when={safeConfirmation()} keyed>
				{(preview) => (
					<SafeWorktreesDialog
						preview={preview}
						onClose={() => setSafeConfirmation(undefined)}
						onRemove={(selected) => {
							setSafeConfirmation(undefined);
							setSafePreview(undefined);
							void removeSelectedWorktrees(props.repo.path, selected);
						}}
					/>
				)}
			</Show>
			<PromptDialog
				visible={!!labelDialogBranch()}
				title="Set Label"
				placeholder="Human-readable name…"
				confirmLabel="Save"
				maxLength={60}
				defaultValue={labelDialogBranch()?.current ?? ""}
				subtitle={labelDialogBranch()?.name}
				onClose={() => setLabelDialogBranch(null)}
				onConfirm={(label) => {
					const br = labelDialogBranch();
					if (br) repoSettingsStore.setLabel(props.repo.path, br.name, label || null);
					setLabelDialogBranch(null);
				}}
			/>
			<PromptDialog
				visible={groupPromptVisible()}
				title="New Group"
				placeholder="Group name"
				confirmLabel="Create"
				onClose={() => setGroupPromptVisible(false)}
				onConfirm={(name) => {
					const groupId = repositoriesStore.createGroup(name);
					if (groupId) {
						repositoriesStore.addRepoToGroup(props.repo.path, groupId);
					}
				}}
			/>
			<Show when={remoteOnlyPopoverVisible() && (ghBadgeCount() > 0 || remoteCleanupActive())}>
				<GitHubPanel
					prs={remoteOnlyPrs()}
					allPrs={allOpenPrs()}
					repoPath={props.repo.path}
					focus={ghFocus()}
					onClose={() => {
						setRemoteOnlyPopoverVisible(false);
						setGhFocus(null);
					}}
					onCheckout={(branch) => {
						setRemoteOnlyPopoverVisible(false);
						props.onCheckoutRemoteBranch?.(branch);
					}}
					onCreateWorktree={props.onCreateWorktreeFromBranch}
					onConflictAssist={props.onConflictAssist}
					onPushBranch={props.onPushBranch}
					onAutofix={props.onAutofixIssue}
					onCleanupActive={setRemoteCleanupActive}
				/>
			</Show>
		</div>
	);
};
